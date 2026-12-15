//! Lossless surgical mutation engine (span-based) for Kanban Markdown boards.
//!
//! Operates on exact line ranges (`LineSpan`) to add, move, reorder, update,
//! or remove cards while preserving byte-for-byte YAML frontmatter, HTML comments,
//! `%% kanban:settings %%` blocks, and line-ending styles (`CRLF` / `LF`).

use crate::models::CardStatus;
use crate::parser::{ParseError, parse_kanban};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Half-open line range `[start, end)` (0-based) within the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSpan {
    pub start: usize,
    pub end: usize,
}

/// Target position for reordering a card within its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReorderPosition {
    Up,
    Down,
    Top,
    Bottom,
    Index(usize),
}

/// Target position for reordering a column on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnReorderPosition {
    Left,
    Right,
    First,
    Last,
    Index(usize),
}

/// Possible errors during board inspection or surgical mutation.
#[derive(Debug)]
pub enum MutateError {
    Parse(ParseError),
    ColumnNotFound(String),
    CardNotFound(String),
    AmbiguousCard(String),
    InvalidArgument(String),
    Io(std::io::Error),
}

impl fmt::Display for MutateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "Kanban syntax error: {err}"),
            Self::ColumnNotFound(col) => write!(f, "Column '{col}' not found"),
            Self::CardNotFound(card) => write!(f, "Card '{card}' not found"),
            Self::AmbiguousCard(card) => {
                write!(f, "Multiple cards match '{card}'; specify its ID")
            }
            Self::InvalidArgument(msg) => write!(f, "Invalid argument: {msg}"),
            Self::Io(err) => write!(f, "I/O error persisting changes: {err}"),
        }
    }
}

impl std::error::Error for MutateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<ParseError> for MutateError {
    fn from(err: ParseError) -> Self {
        Self::Parse(err)
    }
}

impl From<std::io::Error> for MutateError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Debug, Clone)]
struct CardSpan {
    id: Option<String>,
    title: String,
    span: LineSpan,
}

#[derive(Debug, Clone)]
struct ColumnSpan {
    name: String,
    header_line: usize,
    insert_line: usize,
    cards: Vec<CardSpan>,
}

#[derive(Debug, Clone)]
struct SpanDocument {
    lines: Vec<String>,
    eol: &'static str,
    trailing_newline: bool,
    columns: Vec<ColumnSpan>,
}

impl SpanDocument {
    /// Parses raw text preserving line endings and computing exact spans.
    fn parse(content: &str) -> Result<Self, MutateError> {
        // Validate first with the official parser to guarantee board invariants.
        parse_kanban(content)?;

        let eol = if content.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let trailing_newline = content.ends_with('\n');

        let mut lines: Vec<String> = content
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
            .collect();
        if trailing_newline {
            lines.pop();
        }

        let columns = scan_column_spans(&lines);

        Ok(Self {
            lines,
            eol,
            trailing_newline,
            columns,
        })
    }

    /// Reconstructs the full document preserving original `eol` and `trailing_newline`.
    fn render(&self) -> String {
        let mut out = self.lines.join(self.eol);
        if self.trailing_newline {
            out.push_str(self.eol);
        }
        out
    }

    fn find_column(&self, name: &str) -> Result<usize, MutateError> {
        let target = name.trim();
        if target.is_empty() {
            return Err(MutateError::InvalidArgument(
                "Column name cannot be empty".to_string(),
            ));
        }

        if let Some(idx) = self.columns.iter().position(|c| c.name == target) {
            return Ok(idx);
        }

        let lower = target.to_lowercase();
        let matches: Vec<usize> = self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name.to_lowercase() == lower)
            .map(|(i, _)| i)
            .collect();

        match matches.as_slice() {
            [idx] => Ok(*idx),
            _ => Err(MutateError::ColumnNotFound(target.to_string())),
        }
    }

    fn find_card(&self, selector: &str) -> Result<(usize, usize), MutateError> {
        let target = selector.trim();
        if target.is_empty() {
            return Err(MutateError::InvalidArgument(
                "Card selector cannot be empty".to_string(),
            ));
        }

        // 1. Exact match by ID (`<!-- id: VALUE -->`)
        let id_matches: Vec<(usize, usize)> = self
            .columns
            .iter()
            .enumerate()
            .flat_map(|(ci, col)| {
                col.cards.iter().enumerate().filter_map(move |(ki, card)| {
                    if card.id.as_deref() == Some(target) {
                        Some((ci, ki))
                    } else {
                        None
                    }
                })
            })
            .collect();

        if id_matches.len() == 1 {
            return Ok(id_matches[0]);
        }
        if id_matches.len() > 1 {
            return Err(MutateError::AmbiguousCard(target.to_string()));
        }

        // 2. Exact match by title
        let title_matches: Vec<(usize, usize)> = self
            .columns
            .iter()
            .enumerate()
            .flat_map(|(ci, col)| {
                col.cards.iter().enumerate().filter_map(move |(ki, card)| {
                    if card.title == target {
                        Some((ci, ki))
                    } else {
                        None
                    }
                })
            })
            .collect();

        if title_matches.len() == 1 {
            return Ok(title_matches[0]);
        }
        if title_matches.len() > 1 {
            return Err(MutateError::AmbiguousCard(target.to_string()));
        }

        Err(MutateError::CardNotFound(target.to_string()))
    }
}

/// Scans document lines to locate exact spans for columns and cards.
fn scan_column_spans(lines: &[String]) -> Vec<ColumnSpan> {
    let mut columns: Vec<ColumnSpan> = Vec::new();
    let mut in_frontmatter = false;
    let mut frontmatter_count = 0;

    let mut current_col_name: Option<String> = None;
    let mut current_header_line: usize = 0;
    let mut current_cards: Vec<CardSpan> = Vec::new();

    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();

        if trimmed.starts_with("%% kanban:settings") {
            break;
        }

        if trimmed == "---" {
            frontmatter_count += 1;
            in_frontmatter = frontmatter_count < 2;
            i += 1;
            continue;
        }
        if in_frontmatter {
            i += 1;
            continue;
        }

        if let Some(col_name) = trimmed.strip_prefix("## ") {
            if let Some(name) = current_col_name.take() {
                let insert_line = current_cards
                    .last()
                    .map(|c| c.span.end)
                    .unwrap_or(current_header_line + 1);
                columns.push(ColumnSpan {
                    name,
                    header_line: current_header_line,
                    insert_line,
                    cards: std::mem::take(&mut current_cards),
                });
            }
            current_col_name = Some(col_name.trim().to_string());
            current_header_line = i;
            i += 1;
            continue;
        }

        if current_col_name.is_some()
            && let Some(raw_text) = strip_card_prefix(trimmed)
        {
            let text_trimmed = raw_text.trim();
            // Ignore placeholders such as `- [ ] <!-- No tasks -->`
            if text_trimmed.starts_with("<!--")
                && text_trimmed.ends_with("-->")
                && !text_trimmed.contains("id:")
            {
                i += 1;
                continue;
            }

            let (id, title) = extract_card_id(text_trimmed);
            let start = i;
            let mut end = i + 1;

            // Consume only immediate indented lines belonging to the card.
            while end < lines.len() {
                let next_line = &lines[end];
                let next_trimmed = next_line.trim();
                if next_trimmed.is_empty()
                    || next_trimmed.starts_with("%% kanban:settings")
                    || next_trimmed.starts_with("## ")
                    || strip_card_prefix(next_trimmed).is_some()
                {
                    break;
                }
                if next_line.starts_with("  ") || next_line.starts_with('\t') {
                    end += 1;
                } else {
                    break;
                }
            }

            current_cards.push(CardSpan {
                id,
                title,
                span: LineSpan { start, end },
            });
            i = end;
            continue;
        }

        i += 1;
    }

    if let Some(name) = current_col_name.take() {
        let insert_line = current_cards
            .last()
            .map(|c| c.span.end)
            .unwrap_or(current_header_line + 1);
        columns.push(ColumnSpan {
            name,
            header_line: current_header_line,
            insert_line,
            cards: current_cards,
        });
    }

    columns
}

fn strip_card_prefix(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- [ ]")
        .or_else(|| trimmed.strip_prefix("- [/]"))
        .or_else(|| trimmed.strip_prefix("- [x]"))
        .or_else(|| trimmed.strip_prefix("- [X]"))
}

fn extract_card_id(raw_title: &str) -> (Option<String>, String) {
    if let Some(start_idx) = raw_title.find("<!--") {
        let after_start = &raw_title[start_idx..];
        if let Some(end_idx) = after_start.find("-->") {
            let full_end = start_idx + end_idx + 3;
            let comment = &raw_title[start_idx..full_end];
            let inner = comment
                .trim_start_matches("<!--")
                .trim_end_matches("-->")
                .trim();
            let id = inner
                .strip_prefix("id:")
                .map(|stripped| stripped.trim().to_string());
            let clean_title = format!(
                "{}{}",
                raw_title[..start_idx].trim_end(),
                raw_title[full_end..].trim_start()
            )
            .trim()
            .to_string();
            return (id, clean_title);
        }
    }
    (None, raw_title.trim().to_string())
}

fn status_marker_for_column(column_name: &str) -> Option<char> {
    let lower = column_name.trim().to_lowercase();
    if lower == "done" || lower.contains("hecho") || lower.contains("completad") {
        Some('x')
    } else if lower == "backlog"
        || lower == "todo"
        || lower == "to do"
        || lower.contains("por hacer")
        || lower.contains("sprint")
        || lower.contains("in progress")
        || lower.contains("en progreso")
        || lower == "doing"
    {
        // Unified Kanban / Obsidian Kanban only recognize `[ ]` and `[x]`;
        // using `[/]` hides the card in those extensions.
        Some(' ')
    } else {
        None
    }
}

fn rewrite_checkbox(line: &str, marker: char) -> String {
    for prefix in ["- [ ]", "- [/]", "- [x]", "- [X]"] {
        if let Some(idx) = line.find(prefix) {
            let mut updated = String::with_capacity(line.len());
            updated.push_str(&line[..idx]);
            updated.push_str("- [");
            updated.push(marker);
            updated.push(']');
            updated.push_str(&line[idx + prefix.len()..]);
            return updated;
        }
    }
    line.to_string()
}

fn extract_metadata_key(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    let without_bullet = trimmed.strip_prefix('-')?.trim_start();
    let without_bold = without_bullet.strip_prefix("**")?;
    let (key, _) = without_bold.split_once(":**")?;
    let indent_len = line.len() - line.trim_start().len();
    Some((&line[..indent_len], key.trim()))
}

fn validate_single_line(field_name: &str, value: &str) -> Result<(), MutateError> {
    if value.contains('\n') || value.contains('\r') {
        return Err(MutateError::InvalidArgument(format!(
            "{field_name} cannot contain line breaks"
        )));
    }
    if value.contains("<!--") || value.contains("-->") || value.contains("%%") {
        return Err(MutateError::InvalidArgument(format!(
            "{field_name} cannot contain reserved delimiters ('<!--', '-->', or '%%')"
        )));
    }
    Ok(())
}

fn validate_and_format_card_lines<'a>(
    title: &str,
    id: Option<&str>,
    marker: char,
    props: &[(&str, &str)],
    existing_ids: impl Iterator<Item = &'a str>,
) -> Result<Vec<String>, MutateError> {
    validate_single_line("Title", title)?;
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Card title cannot be empty".to_string(),
        ));
    }

    let clean_id = match id {
        Some(card_id) => {
            validate_single_line("ID", card_id)?;
            let trimmed_id = card_id.trim();
            if trimmed_id.is_empty() {
                return Err(MutateError::InvalidArgument(
                    "Card ID cannot be empty".to_string(),
                ));
            }
            if existing_ids
                .into_iter()
                .any(|existing| existing == trimmed_id)
            {
                return Err(MutateError::InvalidArgument(format!(
                    "A card with ID '{trimmed_id}' already exists"
                )));
            }
            Some(trimmed_id)
        }
        None => None,
    };

    let header_line = match clean_id {
        Some(card_id) => format!("- [{marker}] {clean_title} <!-- id: {card_id} -->"),
        None => format!("- [{marker}] {clean_title}"),
    };

    let mut new_lines = Vec::with_capacity(1 + props.len());
    new_lines.push(header_line);
    for (k, v) in props {
        validate_single_line("Property key", k)?;
        validate_single_line("Property value", v)?;
        if k.contains(":**") {
            return Err(MutateError::InvalidArgument(
                "Property key cannot contain ':**'".to_string(),
            ));
        }
        let k_trim = k.trim();
        let v_trim = v.trim();
        if k_trim.is_empty() {
            return Err(MutateError::InvalidArgument(
                "Property key cannot be empty".to_string(),
            ));
        }
        new_lines.push(format!("  - **{k_trim}:** {v_trim}"));
    }

    Ok(new_lines)
}

/// Appends a new card to `column_name` without altering the rest of the document.
pub fn add_card(
    content: &str,
    column_name: &str,
    title: &str,
    id: Option<&str>,
    props: &[(&str, &str)],
) -> Result<String, MutateError> {
    add_card_with_status(content, column_name, title, id, None, props)
}

/// Adds a new card with an optional explicit `CardStatus` at the end of `column_name`.
pub fn add_card_with_status(
    content: &str,
    column_name: &str,
    title: &str,
    id: Option<&str>,
    status: Option<CardStatus>,
    props: &[(&str, &str)],
) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let col_idx = doc.find_column(column_name)?;
    let col = &doc.columns[col_idx];
    let marker = status
        .as_ref()
        .map(status_to_marker)
        .unwrap_or_else(|| status_marker_for_column(&col.name).unwrap_or(' '));

    let existing_ids = doc
        .columns
        .iter()
        .flat_map(|c| c.cards.iter())
        .filter_map(|c| c.id.as_deref());
    let new_lines = validate_and_format_card_lines(title, id, marker, props, existing_ids)?;

    let insert_at = col.insert_line;
    doc.lines.splice(insert_at..insert_at, new_lines);
    Ok(doc.render())
}

/// Updates an existing card's title, optional ID, status, properties, and destination column.
pub fn update_card(
    content: &str,
    target: &str,
    dest_column: &str,
    title: &str,
    id: Option<&str>,
    status: CardStatus,
    props: &[(&str, &str)],
) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let (src_col_idx, card_idx) = doc.find_card(target)?;
    let dest_col_idx = doc.find_column(dest_column)?;
    let span = doc.columns[src_col_idx].cards[card_idx].span;

    let existing_ids = doc.columns.iter().enumerate().flat_map(|(ci, col)| {
        col.cards.iter().enumerate().filter_map(move |(ki, card)| {
            if ci == src_col_idx && ki == card_idx {
                None
            } else {
                card.id.as_deref()
            }
        })
    });

    let mut new_lines =
        validate_and_format_card_lines(title, id, status_to_marker(&status), props, existing_ids)?;

    // Preserve any non-metadata indented lines that belonged to the card block.
    for line in &doc.lines[(span.start + 1)..span.end] {
        if extract_metadata_key(line).is_none() {
            new_lines.push(line.clone());
        }
    }

    if src_col_idx == dest_col_idx {
        doc.lines.splice(span.start..span.end, new_lines);
    } else {
        let mut dest_insert = doc.columns[dest_col_idx].insert_line;
        let removed_len = span.end - span.start;
        doc.lines.drain(span.start..span.end);
        if span.start < dest_insert {
            dest_insert -= removed_len;
        }
        doc.lines.splice(dest_insert..dest_insert, new_lines);
    }

    Ok(doc.render())
}

/// Moves a card from its current column to the end of `dest_column`.
pub fn move_card(content: &str, target: &str, dest_column: &str) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let (src_col_idx, card_idx) = doc.find_card(target)?;
    let dest_col_idx = doc.find_column(dest_column)?;

    if src_col_idx == dest_col_idx {
        return Ok(doc.render());
    }

    let span = doc.columns[src_col_idx].cards[card_idx].span;
    let dest_name = doc.columns[dest_col_idx].name.clone();
    let mut dest_insert = doc.columns[dest_col_idx].insert_line;

    let mut block: Vec<String> = doc.lines.drain(span.start..span.end).collect();
    if let Some(marker) = status_marker_for_column(&dest_name)
        && let Some(first) = block.first_mut()
    {
        *first = rewrite_checkbox(first, marker);
    }

    let moved_len = block.len();
    if span.start < dest_insert {
        dest_insert -= moved_len;
    }

    doc.lines.splice(dest_insert..dest_insert, block);
    Ok(doc.render())
}

/// Reorders a card within its own column.
pub fn reorder_card(
    content: &str,
    target: &str,
    position: ReorderPosition,
) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let (col_idx, card_idx) = doc.find_card(target)?;
    let card_count = doc.columns[col_idx].cards.len();

    let new_idx = match position {
        ReorderPosition::Up => card_idx.saturating_sub(1),
        ReorderPosition::Down => (card_idx + 1).min(card_count.saturating_sub(1)),
        ReorderPosition::Top => 0,
        ReorderPosition::Bottom => card_count.saturating_sub(1),
        ReorderPosition::Index(idx) => {
            if idx >= card_count {
                return Err(MutateError::InvalidArgument(format!(
                    "Index {idx} out of range (0..{card_count})"
                )));
            }
            idx
        }
    };

    if new_idx == card_idx {
        return Ok(doc.render());
    }

    let span = doc.columns[col_idx].cards[card_idx].span;
    let insert_at = if new_idx < card_idx {
        doc.columns[col_idx].cards[new_idx].span.start
    } else {
        doc.columns[col_idx].cards[new_idx].span.end - (span.end - span.start)
    };

    let block: Vec<String> = doc.lines.drain(span.start..span.end).collect();
    doc.lines.splice(insert_at..insert_at, block);
    Ok(doc.render())
}

/// Creates or updates a `- **Key:** Value` property on the selected card.
pub fn set_card_property(
    content: &str,
    target: &str,
    key: &str,
    value: &str,
) -> Result<String, MutateError> {
    validate_single_line("Property key", key)?;
    validate_single_line("Property value", value)?;
    if key.contains(":**") {
        return Err(MutateError::InvalidArgument(
            "Property key cannot contain ':**'".to_string(),
        ));
    }
    let clean_key = key.trim();
    let clean_val = value.trim();
    if clean_key.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Property key cannot be empty".to_string(),
        ));
    }

    let mut doc = SpanDocument::parse(content)?;
    let (col_idx, card_idx) = doc.find_card(target)?;
    let span = doc.columns[col_idx].cards[card_idx].span;

    for line_idx in (span.start + 1)..span.end {
        if let Some((indent, found_key)) = extract_metadata_key(&doc.lines[line_idx])
            && found_key == clean_key
        {
            doc.lines[line_idx] = format!("{indent}- **{clean_key}:** {clean_val}");
            return Ok(doc.render());
        }
    }

    doc.lines
        .insert(span.end, format!("  - **{clean_key}:** {clean_val}"));
    Ok(doc.render())
}

/// Removes a card and its associated properties from the board.
pub fn remove_card(content: &str, target: &str) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let (col_idx, card_idx) = doc.find_card(target)?;
    let span = doc.columns[col_idx].cards[card_idx].span;
    doc.lines.drain(span.start..span.end);
    Ok(doc.render())
}

/// Locates `(body_start_line, board_title_line, settings_line)` outside YAML frontmatter.
fn find_structure_bounds(lines: &[String]) -> (usize, Option<usize>, Option<usize>) {
    let mut in_frontmatter = false;
    let mut frontmatter_count = 0;
    let mut body_start = 0;
    let mut board_title_line = None;
    let mut seen_first_col = false;
    let mut settings_line = None;

    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed == "---" && i == 0 || (in_frontmatter && trimmed == "---") {
            frontmatter_count += 1;
            in_frontmatter = frontmatter_count < 2;
            if !in_frontmatter {
                body_start = i + 1;
            }
            continue;
        }
        if in_frontmatter {
            continue;
        }
        if trimmed.starts_with("%% kanban:settings") {
            settings_line = Some(i);
            break;
        }
        if trimmed.starts_with("## ") {
            seen_first_col = true;
            continue;
        }
        if !seen_first_col && board_title_line.is_none() && trimmed.starts_with("# ") {
            board_title_line = Some(i);
        }
    }

    (body_start, board_title_line, settings_line)
}

/// Renames (or inserts) the H1 board title (`# Title`) preserving frontmatter, comments, and settings.
pub fn rename_board(content: &str, new_title: &str) -> Result<String, MutateError> {
    validate_single_line("Board title", new_title)?;
    let clean = new_title.trim();
    if clean.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Board title cannot be empty".to_string(),
        ));
    }

    let mut doc = SpanDocument::parse(content)?;
    let (body_start, title_line, _) = find_structure_bounds(&doc.lines);
    let formatted = format!("# {clean}");

    if let Some(idx) = title_line {
        doc.lines[idx] = formatted;
    } else {
        let mut insert_at = body_start;
        if insert_at > 0
            && doc
                .lines
                .get(insert_at - 1)
                .is_some_and(|l| !l.trim().is_empty())
        {
            doc.lines.insert(insert_at, String::new());
            insert_at += 1;
        }
        doc.lines.insert(insert_at, formatted);
        if doc
            .lines
            .get(insert_at + 1)
            .is_some_and(|l| !l.trim().is_empty())
        {
            doc.lines.insert(insert_at + 1, String::new());
        }
    }

    let rendered = doc.render();
    parse_kanban(&rendered)?;
    Ok(rendered)
}

/// Appends a new empty column (`## Name`) to the board before `%% kanban:settings %%` if present.
pub fn add_column(content: &str, name: &str) -> Result<String, MutateError> {
    validate_single_line("Column name", name)?;
    let clean = name.trim();
    if clean.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Column name cannot be empty".to_string(),
        ));
    }

    let mut doc = SpanDocument::parse(content)?;
    let lower = clean.to_lowercase();
    if doc.columns.iter().any(|c| c.name.to_lowercase() == lower) {
        return Err(MutateError::InvalidArgument(format!(
            "Column '{clean}' already exists"
        )));
    }

    let (_, _, settings_line) = find_structure_bounds(&doc.lines);
    let header = format!("## {clean}");

    if let Some(settings_idx) = settings_line {
        let mut insert_at = settings_idx;
        if insert_at > 0 && !doc.lines[insert_at - 1].trim().is_empty() {
            doc.lines.insert(insert_at, String::new());
            insert_at += 1;
        }
        doc.lines.insert(insert_at, header);
        doc.lines.insert(insert_at + 1, String::new());
    } else {
        if doc.lines.last().is_some_and(|l| !l.trim().is_empty()) {
            doc.lines.push(String::new());
        }
        doc.lines.push(header);
    }

    let rendered = doc.render();
    parse_kanban(&rendered)?;
    Ok(rendered)
}

/// Renames an existing column header (`## Current` -> `## New`) preserving all cards and comments.
pub fn rename_column(
    content: &str,
    current_name: &str,
    new_name: &str,
) -> Result<String, MutateError> {
    validate_single_line("Column name", new_name)?;
    let clean = new_name.trim();
    if clean.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Column name cannot be empty".to_string(),
        ));
    }

    let mut doc = SpanDocument::parse(content)?;
    let col_idx = doc.find_column(current_name)?;
    let lower = clean.to_lowercase();
    if doc
        .columns
        .iter()
        .enumerate()
        .any(|(i, c)| i != col_idx && c.name.to_lowercase() == lower)
    {
        return Err(MutateError::InvalidArgument(format!(
            "Column '{clean}' already exists"
        )));
    }

    let header_line = doc.columns[col_idx].header_line;
    doc.lines[header_line] = format!("## {clean}");

    let rendered = doc.render();
    parse_kanban(&rendered)?;
    Ok(rendered)
}

/// Removes a column only if it has zero cards and is not the last remaining column on the board.
pub fn remove_empty_column(content: &str, name: &str) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let col_idx = doc.find_column(name)?;

    if doc.columns.len() <= 1 {
        return Err(MutateError::InvalidArgument(
            "Cannot remove the last remaining column".to_string(),
        ));
    }
    if !doc.columns[col_idx].cards.is_empty() {
        return Err(MutateError::InvalidArgument(format!(
            "Column '{}' is not empty",
            doc.columns[col_idx].name
        )));
    }

    let (_, _, settings_line) = find_structure_bounds(&doc.lines);
    let start = doc.columns[col_idx].header_line;
    let mut end = if col_idx + 1 < doc.columns.len() {
        doc.columns[col_idx + 1].header_line
    } else if let Some(settings_idx) = settings_line {
        if settings_idx > start + 1
            && doc.lines[settings_idx - 1].trim().is_empty()
            && start > 0
            && !doc.lines[start - 1].trim().is_empty()
        {
            settings_idx - 1
        } else {
            settings_idx
        }
    } else {
        doc.lines.len()
    };

    if end > start {
        doc.lines.drain(start..end);
    }

    if settings_line.is_none() && col_idx + 1 == doc.columns.len() {
        while doc.lines.last().is_some_and(|l| l.trim().is_empty()) {
            doc.lines.pop();
        }
    }
    let _ = &mut end;

    let rendered = doc.render();
    parse_kanban(&rendered)?;
    Ok(rendered)
}

/// Reorders a column (with all its cards, metadata, and internal comments) to a new board position.
pub fn reorder_column(
    content: &str,
    name: &str,
    pos: ColumnReorderPosition,
) -> Result<String, MutateError> {
    let mut doc = SpanDocument::parse(content)?;
    let col_idx = doc.find_column(name)?;
    let col_count = doc.columns.len();

    let target_idx = match pos {
        ColumnReorderPosition::Left => col_idx.saturating_sub(1),
        ColumnReorderPosition::Right => (col_idx + 1).min(col_count.saturating_sub(1)),
        ColumnReorderPosition::First => 0,
        ColumnReorderPosition::Last => col_count.saturating_sub(1),
        ColumnReorderPosition::Index(idx) => {
            if idx >= col_count {
                return Err(MutateError::InvalidArgument(format!(
                    "Column index {idx} out of bounds (0..{col_count})"
                )));
            }
            idx
        }
    };

    if target_idx == col_idx {
        return Ok(content.to_string());
    }

    let (_, _, settings_line) = find_structure_bounds(&doc.lines);
    let region_start = doc.columns[0].header_line;
    let region_end = settings_line.unwrap_or(doc.lines.len());

    let mut trailing_before_settings = 0usize;
    let mut bodies: Vec<Vec<String>> = Vec::with_capacity(col_count);

    for i in 0..col_count {
        let start = doc.columns[i].header_line;
        let end = if i + 1 < col_count {
            doc.columns[i + 1].header_line
        } else {
            region_end
        };
        let slice = &doc.lines[start..end];
        let trimmed_len = slice
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .map_or(0, |last_non_empty| last_non_empty + 1);
        if i + 1 == col_count {
            trailing_before_settings = slice.len().saturating_sub(trimmed_len);
        }
        bodies.push(slice[..trimmed_len].to_vec());
    }

    let moved = bodies.remove(col_idx);
    bodies.insert(target_idx, moved);

    let mut new_region = Vec::new();
    for (idx, body) in bodies.into_iter().enumerate() {
        new_region.extend(body);
        if idx + 1 < col_count {
            new_region.push(String::new());
        } else {
            for _ in 0..trailing_before_settings {
                new_region.push(String::new());
            }
        }
    }

    doc.lines.splice(region_start..region_end, new_region);

    let rendered = doc.render();
    parse_kanban(&rendered)?;
    Ok(rendered)
}

/// Converts a `CardStatus` to its corresponding checkbox marker.
pub fn status_to_marker(status: &CardStatus) -> char {
    match status {
        CardStatus::Todo => ' ',
        CardStatus::InProgress => '/',
        CardStatus::Done => 'x',
    }
}

/// Atomically writes `content` to `path` using a temporary file in the same directory.
pub fn write_atomic(path: &Path, content: &str) -> Result<(), MutateError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    if !parent.exists() {
        return Err(MutateError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Target directory '{}' does not exist", parent.display()),
        )));
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| MutateError::InvalidArgument("Invalid file path".to_string()))?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(MutateError::Io(err));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(MutateError::Io(err));
    }

    Ok(())
}

/// Reads a Kanban file, applies the pure mutation `op`, and atomically persists only if changed.
pub fn mutate_file<F>(path: &Path, op: F) -> Result<(), MutateError>
where
    F: FnOnce(&str) -> Result<String, MutateError>,
{
    let original = fs::read_to_string(path)?;
    let updated = op(&original)?;
    if updated != original {
        write_atomic(path, &updated)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validator::{DiagnosticSeverity, validate_kanban};
    use proptest::prelude::*;
    use tempfile::tempdir;

    const SAMPLE_BOARD: &str = "---\nkanban-plugin: basic\n---\n\n# Proyecto Demo\n<!-- Comentario global -->\n\n## Backlog\n- [ ] Primera tarea <!-- id: TSK-001 -->\n  - **Tipo:** Feature\n- [ ] Segunda tarea <!-- id: TSK-002 -->\n\n## In Progress\n- [/] En curso <!-- id: TSK-003 -->\n\n## Done\n\n%% kanban:settings\n```json\n{\"kanban-plugin\": \"basic\"}\n```\n%%\n";

    #[test]
    fn test_add_move_set_prop_reorder_rm_preserves_metadata_and_settings() {
        let added = add_card(
            SAMPLE_BOARD,
            "Backlog",
            "Nueva tarea",
            Some("TSK-004"),
            &[("Prioridad", "Alta")],
        )
        .unwrap();
        assert!(added.contains("- [ ] Nueva tarea <!-- id: TSK-004 -->\n  - **Prioridad:** Alta"));
        assert!(added.contains("<!-- Comentario global -->"));
        assert!(added.contains("%% kanban:settings"));

        let moved = move_card(&added, "TSK-004", "Done").unwrap();
        assert!(moved.contains("## Done\n- [x] Nueva tarea <!-- id: TSK-004 -->"));

        let propped = set_card_property(&moved, "TSK-004", "Prioridad", "Crítica").unwrap();
        assert!(propped.contains("  - **Prioridad:** Crítica"));
        assert!(!propped.contains("  - **Prioridad:** Alta"));

        let reordered = reorder_card(&propped, "TSK-002", ReorderPosition::Top).unwrap();
        let idx_002 = reordered.find("TSK-002").unwrap();
        let idx_001 = reordered.find("TSK-001").unwrap();
        assert!(idx_002 < idx_001);

        let removed = remove_card(&reordered, "TSK-004").unwrap();
        assert!(!removed.contains("TSK-004"));
        assert!(removed.contains("%% kanban:settings"));
    }

    #[test]
    fn test_preserves_crlf_line_endings() {
        let crlf_board = SAMPLE_BOARD.replace('\n', "\r\n");
        let mutated = move_card(&crlf_board, "TSK-001", "In Progress").unwrap();
        assert!(mutated.contains("\r\n"));
        assert!(!mutated.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn test_error_on_missing_or_ambiguous_card_and_missing_column() {
        assert!(matches!(
            move_card(SAMPLE_BOARD, "NO-EXISTE", "Done"),
            Err(MutateError::CardNotFound(_))
        ));

        assert!(matches!(
            move_card(SAMPLE_BOARD, "TSK-001", "Columna Inexistente"),
            Err(MutateError::ColumnNotFound(_))
        ));

        assert!(matches!(
            add_card(SAMPLE_BOARD, "Backlogg", "Titulo", None, &[]),
            Err(MutateError::ColumnNotFound(_))
        ));

        let dup_board = "## Backlog\n- [ ] Repetida\n- [ ] Repetida\n";
        assert!(matches!(
            remove_card(dup_board, "Repetida"),
            Err(MutateError::AmbiguousCard(_))
        ));
    }

    #[test]
    fn test_rejects_malformed_boards_and_invalid_arguments() {
        // Malformed or non-Kanban boards
        assert!(matches!(
            add_card("   ", "Backlog", "Tarea", None, &[]),
            Err(MutateError::Parse(ParseError::EmptyContent))
        ));
        assert!(matches!(
            move_card("# Sin columnas", "TSK-1", "Done"),
            Err(MutateError::Parse(ParseError::NoColumnsFound))
        ));
        assert!(matches!(
            remove_card("# Doc\n## Seccion\n- item simple", "item simple"),
            Err(MutateError::Parse(ParseError::NotAKanbanBoard))
        ));

        // Empty, duplicate, out-of-bounds, or line-break-injection arguments
        assert!(matches!(
            add_card(SAMPLE_BOARD, "Backlog", "   ", None, &[]),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            add_card(SAMPLE_BOARD, "Backlog", "Titulo", Some("TSK-001"), &[]),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            add_card(SAMPLE_BOARD, "Backlog", "Linea1\n## Columna", None, &[]),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            set_card_property(SAMPLE_BOARD, "TSK-001", "", "Valor"),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            set_card_property(SAMPLE_BOARD, "TSK-001", "Tipo", "A\nB"),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            reorder_card(SAMPLE_BOARD, "TSK-001", ReorderPosition::Index(99)),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            remove_card(SAMPLE_BOARD, "   "),
            Err(MutateError::InvalidArgument(_))
        ));

        // Tokens reservados de Kanban / comentarios HTML / delimitador de propiedades
        assert!(matches!(
            add_card(
                SAMPLE_BOARD,
                "Backlog",
                "%% kanban:settings```json{\"kanban-plugin\":\"basic\"}```",
                None,
                &[]
            ),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            add_card(
                SAMPLE_BOARD,
                "Backlog",
                "Titulo <!-- id: TSK-999 -->",
                None,
                &[]
            ),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            set_card_property(SAMPLE_BOARD, "TSK-001", "Clave:**Hack", "Valor"),
            Err(MutateError::InvalidArgument(_))
        ));
    }

    #[test]
    fn test_atomic_write_induced_failure_leaves_original_intact() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("BACKLOG.md");
        fs::write(&file_path, SAMPLE_BOARD).unwrap();

        // Fallo inducido 1: ruta en directorio inexistente no afecta nada
        let missing_dir = dir.path().join("no_existe").join("BACKLOG.md");
        assert!(matches!(
            write_atomic(&missing_dir, "corrupto"),
            Err(MutateError::Io(_))
        ));

        // Induced failure 2: invalid mutation must leave the file on disk untouched
        let err = mutate_file(&file_path, |c| move_card(c, "INEXISTENTE", "Done"));
        assert!(err.is_err());
        let after = fs::read_to_string(&file_path).unwrap();
        assert_eq!(after, SAMPLE_BOARD);
    }

    fn arb_safe_text() -> impl Strategy<Value = String> {
        "[A-Za-z0-9 ]{3,20}"
            .prop_map(|s| s.trim().to_string())
            .prop_filter("non-empty", |s| !s.is_empty())
    }

    fn arb_board() -> impl Strategy<Value = String> {
        (
            prop::collection::vec(arb_safe_text(), 1..4),
            prop::collection::vec(arb_safe_text(), 0..4),
            prop::bool::ANY,
        )
            .prop_map(|(backlog_titles, progress_titles, use_crlf)| {
                let mut out = String::from(
                    "---\nkanban-plugin: basic\n---\n\n# Board\n<!-- keep me -->\n\n## Backlog\n",
                );
                for (i, title) in backlog_titles.iter().enumerate() {
                    out.push_str(&format!("- [ ] {title} <!-- id: TSK-{i:03} -->\n"));
                }
                out.push_str("\n## In Progress\n");
                for (i, title) in progress_titles.iter().enumerate() {
                    out.push_str(&format!("- [/] {title} <!-- id: PRG-{i:03} -->\n"));
                }
                out.push_str("\n## Done\n\n%% kanban:settings\n```\n{}\n```\n%%\n");
                if use_crlf {
                    out.replace('\n', "\r\n")
                } else {
                    out
                }
            })
    }

    proptest! {
        #[test]
        fn prop_mutations_preserve_frontmatter_comments_settings_and_validity(
            board in arb_board(),
            new_title in arb_safe_text(),
            prop_val in arb_safe_text(),
        ) {
            let added = add_card(&board, "Backlog", &new_title, Some("TSK-999"), &[("Tipo", &prop_val)]).unwrap();
            prop_assert!(added.contains("<!-- keep me -->"));
            prop_assert!(added.contains("%% kanban:settings"));
            prop_assert!(parse_kanban(&added).is_ok());

            let report = validate_kanban(&added);
            prop_assert!(!report.diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error));

            let moved = move_card(&added, "TSK-999", "Done").unwrap();
            prop_assert!(moved.contains("<!-- keep me -->"));
            prop_assert!(moved.contains("%% kanban:settings"));
            prop_assert!(parse_kanban(&moved).is_ok());

            let removed = remove_card(&moved, "TSK-999").unwrap();
            prop_assert_eq!(removed, board);
        }
    }

    #[test]
    fn add_card_with_status_writes_explicit_checkbox() {
        let board = "# Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n";
        let updated = add_card_with_status(
            board,
            "Backlog",
            "Started from modal",
            Some("TSK-002"),
            Some(CardStatus::InProgress),
            &[("Priority", "High")],
        )
        .unwrap();

        assert!(updated.contains("- [/] Started from modal <!-- id: TSK-002 -->"));
        assert!(updated.contains("  - **Priority:** High"));
    }

    #[test]
    fn update_card_edits_fields_properties_and_preserves_neighbors() {
        let board = "---\nkanban-plugin: basic\n---\n\n# Board\n<!-- comment -->\n\n## Backlog\n- [ ] First <!-- id: TSK-001 -->\n  - **Priority:** Low\n  - free note\n- [ ] Second <!-- id: TSK-002 -->\n\n## Done\n";
        let updated = update_card(
            board,
            "TSK-001",
            "Done",
            "First Updated",
            Some("TSK-001"),
            CardStatus::Done,
            &[("Priority", "High"), ("Owner", "Ivan")],
        )
        .unwrap();

        assert!(updated.contains("<!-- comment -->"));
        assert!(updated.contains("- [ ] Second <!-- id: TSK-002 -->"));
        assert!(updated.contains("## Done\n- [x] First Updated <!-- id: TSK-001 -->\n  - **Priority:** High\n  - **Owner:** Ivan\n  - free note"));
    }

    #[test]
    fn update_card_rejects_duplicate_id_and_empty_title() {
        let board = "# Board\n\n## Backlog\n- [ ] One <!-- id: TSK-001 -->\n- [ ] Two <!-- id: TSK-002 -->\n";
        let dup = update_card(
            board,
            "TSK-001",
            "Backlog",
            "One",
            Some("TSK-002"),
            CardStatus::Todo,
            &[],
        );
        assert!(matches!(dup, Err(MutateError::InvalidArgument(_))));

        let empty = update_card(
            board,
            "TSK-001",
            "Backlog",
            "   ",
            Some("TSK-001"),
            CardStatus::Todo,
            &[],
        );
        assert!(matches!(empty, Err(MutateError::InvalidArgument(_))));
    }

    #[test]
    fn rename_board_updates_existing_or_inserts_h1_losslessly() {
        let board = "---\nkanban-plugin: basic\n---\n\n# Old Title\n<!-- note -->\n\n## Todo\n- [ ] Task\n\n%% kanban:settings\n```\n{}\n```\n";
        let renamed = rename_board(board, "Project Alpha").unwrap();
        assert!(renamed.contains("# Project Alpha\n<!-- note -->"));
        assert!(renamed.contains("%% kanban:settings"));

        let no_h1 = "---\nkanban-plugin: basic\n---\n\n## Todo\n- [ ] Task\n";
        let inserted = rename_board(no_h1, "New Title").unwrap();
        let parsed = parse_kanban(&inserted).unwrap();
        assert_eq!(parsed.title, "New Title");
        assert_eq!(parsed.columns.len(), 1);
    }

    #[test]
    fn add_rename_and_remove_empty_column_preserve_cards_and_settings() {
        let board = "# Board\r\n\r\n## Todo\r\n- [ ] Task 1\r\n\r\n%% kanban:settings\r\n```\r\n{}\r\n```\r\n";
        let added = add_column(board, "Review").unwrap();
        assert!(added.contains("\r\n## Review\r\n\r\n%% kanban:settings\r\n"));

        let renamed = rename_column(&added, "Review", "QA").unwrap();
        assert!(renamed.contains("\r\n## QA\r\n"));
        assert!(!renamed.contains("## Review"));

        let removed = remove_empty_column(&renamed, "QA").unwrap();
        assert!(!removed.contains("## QA"));
        assert!(removed.contains("## Todo\r\n- [ ] Task 1"));
        assert!(removed.contains("%% kanban:settings"));
    }

    #[test]
    fn structure_mutations_reject_invalid_names_duplicates_and_non_empty_remove() {
        let board = "# Board\n\n## Todo\n- [ ] Task 1\n\n## Done\n";
        assert!(matches!(
            rename_board(board, "  "),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            add_column(board, "todo"),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            rename_column(board, "Done", "TODO"),
            Err(MutateError::InvalidArgument(_))
        ));
        assert!(matches!(
            remove_empty_column(board, "Todo"),
            Err(MutateError::InvalidArgument(_))
        ));

        let single_col = "---\nkanban-plugin: basic\n---\n\n# Board\n\n## Only\n";
        assert!(matches!(
            remove_empty_column(single_col, "Only"),
            Err(MutateError::InvalidArgument(_))
        ));
    }

    #[test]
    fn reorder_column_moves_left_right_first_last_index_losslessly() {
        let board = "---\r\nkanban-plugin: basic\r\n---\r\n\r\n# Roadmap\r\n<!-- keep -->\r\n\r\n## Todo\r\n- [ ] Task A <!-- id: TSK-1 -->\r\n  - **Priority:** High\r\n\r\n## Doing\r\n\r\n## Done\r\n- [x] Task B <!-- id: TSK-2 -->\r\n\r\n%% kanban:settings\r\n```\r\n{}\r\n```\r\n%%\r\n";

        let moved_left = reorder_column(board, "Done", ColumnReorderPosition::Left).unwrap();
        let parsed = parse_kanban(&moved_left).unwrap();
        let names: Vec<&str> = parsed.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Todo", "Done", "Doing"]);
        assert!(moved_left.contains("\r\n"));
        assert!(moved_left.contains("<!-- keep -->"));
        assert!(moved_left.contains("%% kanban:settings"));
        assert_eq!(parsed.columns[1].cards[0].id.as_deref(), Some("TSK-2"));

        let moved_first =
            reorder_column(&moved_left, "Done", ColumnReorderPosition::First).unwrap();
        let parsed_first = parse_kanban(&moved_first).unwrap();
        let names_first: Vec<&str> = parsed_first
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names_first, vec!["Done", "Todo", "Doing"]);

        let moved_last = reorder_column(&moved_first, "Done", ColumnReorderPosition::Last).unwrap();
        let parsed_last = parse_kanban(&moved_last).unwrap();
        let names_last: Vec<&str> = parsed_last
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names_last, vec!["Todo", "Doing", "Done"]);

        let moved_idx =
            reorder_column(&moved_last, "Doing", ColumnReorderPosition::Index(0)).unwrap();
        let parsed_idx = parse_kanban(&moved_idx).unwrap();
        let names_idx: Vec<&str> = parsed_idx.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names_idx, vec!["Doing", "Todo", "Done"]);

        // Boundary no-op preserves exact content
        assert_eq!(
            reorder_column(board, "Todo", ColumnReorderPosition::Left).unwrap(),
            board
        );
        assert_eq!(
            reorder_column(board, "Done", ColumnReorderPosition::Right).unwrap(),
            board
        );
    }

    #[test]
    fn reorder_column_rejects_missing_column_and_out_of_bounds_index() {
        let board = "# Board\n\n## Todo\n- [ ] Task 1\n\n## Done\n";
        assert!(matches!(
            reorder_column(board, "Missing", ColumnReorderPosition::Left),
            Err(MutateError::ColumnNotFound(_))
        ));
        assert!(matches!(
            reorder_column(board, "Todo", ColumnReorderPosition::Index(2)),
            Err(MutateError::InvalidArgument(_))
        ));
    }

    proptest! {
        #[test]
        fn prop_reorder_column_preserves_cards_metadata_comments_and_validity(
            board in arb_board(),
            target_pos in 0usize..3usize,
            use_left in proptest::bool::ANY,
        ) {
            let with_mid = add_column(&board, "In Review").unwrap();
            let before = parse_kanban(&with_mid).unwrap();

            let pos = if use_left && target_pos == 0 {
                ColumnReorderPosition::First
            } else {
                ColumnReorderPosition::Index(target_pos)
            };
            let reordered = reorder_column(&with_mid, "In Review", pos).unwrap();
            let after = parse_kanban(&reordered).unwrap();

            prop_assert!(reordered.contains("<!-- keep me -->"));
            prop_assert!(reordered.contains("%% kanban:settings"));
            prop_assert_eq!(before.columns.len(), after.columns.len());
            prop_assert_eq!(before.total_cards(), after.total_cards());

            let report = validate_kanban(&reordered);
            prop_assert!(!report.diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error));
        }
    }
}
