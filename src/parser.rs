//! Deterministic parser for Kanban Markdown files (Obsidian / Unified Kanban format).

use crate::models::{Board, Card, CardStatus, Column};

/// Possible errors encountered while parsing a Kanban file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    NoColumnsFound,
    EmptyContent,
    NotAKanbanBoard,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoColumnsFound => write!(f, "No columns found in the Markdown file"),
            Self::EmptyContent => write!(f, "The provided file is empty"),
            Self::NotAKanbanBoard => write!(
                f,
                "The Markdown file contains neither tasks nor Kanban board metadata"
            ),
        }
    }
}

impl std::error::Error for ParseError {}

/// Extracts an optional card ID formatted as `<!-- id: VALUE -->`.
/// Returns `(Option<Id>, CleanTitle)`.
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

/// Extracts key-value metadata formatted as `- **Key:** Value` if the line matches.
fn extract_metadata(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    // Must start with bullet `- **`
    let without_bullet = trimmed.strip_prefix('-')?.trim_start();
    let without_start_bold = without_bullet.strip_prefix("**")?;

    // Find closing `:**`
    let (key, rest) = without_start_bold.split_once(":**")?;
    let value = rest.trim();

    Some((key.trim().to_string(), value.to_string()))
}

/// Parses a Kanban Markdown string into a `Board` domain model.
pub fn parse_kanban(content: &str) -> Result<Board, ParseError> {
    if content.trim().is_empty() {
        return Err(ParseError::EmptyContent);
    }

    let mut board_title = String::from("Kanban Board");
    let mut has_parsed_title = false;
    let mut has_kanban_signature = false;
    let mut columns: Vec<Column> = Vec::new();
    let mut current_column: Option<Column> = None;
    let mut current_card: Option<Card> = None;
    let mut in_frontmatter = false;
    let mut frontmatter_count = 0;

    for line in content.lines() {
        let trimmed = line.trim();

        // 1. Handle trailing settings block
        if trimmed.starts_with("%% kanban:settings") {
            has_kanban_signature = true;
            break;
        }

        // 2. Handle YAML frontmatter (delimited by `---`)
        if trimmed == "---" {
            frontmatter_count += 1;
            in_frontmatter = frontmatter_count < 2;
            continue;
        }
        if in_frontmatter {
            if trimmed.contains("kanban-plugin:") {
                has_kanban_signature = true;
            }
            continue;
        }

        // 3. Global board title (`# Title`) - capture only the first H1 heading
        if trimmed.starts_with("# ") && !trimmed.starts_with("## ") {
            if !has_parsed_title {
                board_title = trimmed
                    .strip_prefix("# ")
                    .unwrap_or(board_title.as_str())
                    .trim()
                    .to_string();
                has_parsed_title = true;
            }
            continue;
        }

        // 4. Column heading (`## Column Name`)
        if let Some(col_name) = trimmed.strip_prefix("## ") {
            if let (Some(card), Some(col)) = (current_card.take(), current_column.as_mut()) {
                col.add_card(card);
            }

            if let Some(col) = current_column.take() {
                columns.push(col);
            }

            current_column = Some(Column::new(col_name.trim()));
            continue;
        }

        // Ignore other lines before the first column
        if current_column.is_none() {
            continue;
        }

        // 5. Card detection (`- [ ]`, `- [/]`, `- [x]`, `- [X]`)
        let card_status = if let Some(rest) = trimmed.strip_prefix("- [ ]") {
            Some((CardStatus::Todo, rest))
        } else if let Some(rest) = trimmed.strip_prefix("- [/]") {
            Some((CardStatus::InProgress, rest))
        } else if let Some(rest) = trimmed.strip_prefix("- [x]") {
            Some((CardStatus::Done, rest))
        } else {
            trimmed
                .strip_prefix("- [X]")
                .map(|rest| (CardStatus::Done, rest))
        };

        if let Some((status, raw_text)) = card_status {
            has_kanban_signature = true;

            if let (Some(prev_card), Some(col)) = (current_card.take(), current_column.as_mut()) {
                col.add_card(prev_card);
            }

            let text_trimmed = raw_text.trim();
            // Skip empty placeholder tasks like `<!-- No tasks -->`
            if text_trimmed.starts_with("<!--")
                && text_trimmed.ends_with("-->")
                && !text_trimmed.contains("id:")
            {
                continue;
            }

            let (id, title) = extract_card_id(text_trimmed);
            current_card = Some(Card::new(id, title, status));
            continue;
        }

        // 6. Indented metadata for the active card
        if (line.starts_with("  ") || line.starts_with('\t'))
            && let (Some(card), Some((key, value))) =
                (current_card.as_mut(), extract_metadata(line))
        {
            card.add_metadata(key, value);
        }
    }

    // Flush trailing card and column at EOF
    if let (Some(card), Some(col)) = (current_card.take(), current_column.as_mut()) {
        col.add_card(card);
    }
    if let Some(col) = current_column.take() {
        columns.push(col);
    }

    if columns.is_empty() {
        return Err(ParseError::NoColumnsFound);
    }

    let total_cards: usize = columns.iter().map(|c| c.cards.len()).sum();
    if total_cards == 0 && !has_kanban_signature {
        return Err(ParseError::NotAKanbanBoard);
    }

    Ok(Board {
        title: board_title,
        columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_empty_content_returns_error() {
        let result = parse_kanban("   ");
        assert_eq!(result, Err(ParseError::EmptyContent));
    }

    #[test]
    fn test_parse_no_columns_returns_error() {
        let result = parse_kanban("# Just a title without columns");
        assert_eq!(result, Err(ParseError::NoColumnsFound));
    }

    #[test]
    fn test_parse_generic_markdown_returns_not_a_kanban_board() {
        let generic_doc = r#"# General Document
# Ignored second heading

## Section 1
Normal text with bullets:
- Simple list item
- Another item

## Section 2
More text without tasks.
"#;
        let result = parse_kanban(generic_doc);
        assert_eq!(result, Err(ParseError::NotAKanbanBoard));
    }

    #[test]
    fn test_parse_valid_board_with_tasks_and_metadata() {
        let markdown = r#"---
kanban-plugin: basic
---

# My Project Board

## Backlog
- [ ] Pending task <!-- id: TSK-001 -->
  - **Type:** Feature
  - **Priority:** High

## In Progress
- [/] Task in progress
  - **Assignee:** Ivan

## Done
- [x] Completed task <!-- id: TSK-000 -->
"#;

        let board = parse_kanban(markdown).expect("Parsing should succeed");
        assert_eq!(board.title, "My Project Board");
        assert_eq!(board.columns.len(), 3);
        assert_eq!(board.total_cards(), 3);

        let backlog = &board.columns[0];
        assert_eq!(backlog.name, "Backlog");
        assert_eq!(backlog.cards.len(), 1);

        let card1 = &backlog.cards[0];
        assert_eq!(card1.id, Some(String::from("TSK-001")));
        assert_eq!(card1.title, "Pending task");
        assert_eq!(card1.status, CardStatus::Todo);
        assert_eq!(card1.metadata.len(), 2);
        assert_eq!(card1.metadata[0].key, "Type");
        assert_eq!(card1.metadata[0].value, "Feature");
    }

    #[test]
    fn test_parse_empty_board_with_kanban_frontmatter() {
        let markdown = r#"---
kanban-plugin: basic
---

# Initial Board

## Backlog

## Done
"#;
        let board = parse_kanban(markdown)
            .expect("Board with kanban-plugin frontmatter should be valid even with no cards");
        assert_eq!(board.title, "Initial Board");
        assert_eq!(board.columns.len(), 2);
        assert_eq!(board.total_cards(), 0);
    }
}
