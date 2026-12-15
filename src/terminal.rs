//! Terminal rendering module for Kanban boards.
//!
//! Generates structured ASCII/Unicode tabular representations from `Board`
//! domain models, suitable for headless environments (CLI/SSH).

use comfy_table::presets::UTF8_FULL;
use comfy_table::{Cell, Color, ContentArrangement, Table};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::i18n::{Language, t, t_args};
use crate::models::Board;
use crate::validator::ValidationReport;

/// Pure ASCII readable mapping for common emojis that rely on the Unicode
/// VS16 selector (`\u{FE0F}`), whose visual width varies across terminals and fonts.
const VS16_ASCII_MAPPINGS: &[(&str, &str)] = &[
    ("⚠️", "[!]"),
    ("✔️", "[x]"),
    ("✖️", "[X]"),
    ("ℹ️", "[i]"),
    ("✏️", "[edit]"),
    ("⚙️", "[cfg]"),
    ("➡️", "->"),
    ("⬅️", "<-"),
    ("⬆️", "^"),
    ("⬇️", "v"),
    ("❤️", "<3"),
];

/// Translates sequences with the VS16 emoji selector (`\u{FE0F}`) into pure ASCII
/// equivalents for console rendering only, keeping vertical borders aligned
/// without modifying the Markdown file or the GUI.
fn sanitize_terminal_text(text: &str) -> String {
    if !text.contains('\u{FE0F}') {
        return text.to_owned();
    }

    let mut normalized = text.to_owned();
    for &(emoji, ascii) in VS16_ASCII_MAPPINGS {
        if normalized.contains(emoji) {
            normalized = normalized.replace(emoji, ascii);
        }
    }

    if !normalized.contains('\u{FE0F}') {
        return normalized;
    }

    let mut out = String::with_capacity(normalized.len());
    let mut chars = normalized.chars().peekable();

    while let Some(ch) = chars.next() {
        if chars.peek() == Some(&'\u{FE0F}') {
            chars.next();
            if chars.peek() == Some(&'\u{20E3}') {
                // Keycap sequence (e.g. `1️⃣`): preserve the ASCII base character
                chars.next();
                out.push(ch);
            } else {
                // Any other unknown VS16 symbol falls back to a safe ASCII marker
                out.push_str("[*]");
            }
        } else if ch != '\u{FE0F}' {
            out.push(ch);
        }
    }

    out
}

/// Renders a Kanban board as a terminal table in English (default language).
#[must_use]
pub fn render_board_terminal(board: &Board) -> String {
    render_board_terminal_with_lang(board, Language::En)
}

/// Renders a Kanban board as a terminal table using the given `lang`.
///
/// Places columns side by side with formatted headers and card counts,
/// aligning each card in individual cells for easy terminal reading.
#[must_use]
pub fn render_board_terminal_with_lang(board: &Board, lang: Language) -> String {
    if board.columns.is_empty() {
        return t_args(
            lang,
            "terminal.board_empty_cols",
            &[("title", &board.title)],
        );
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic);

    // Headers: column name and card count
    let headers: Vec<Cell> = board
        .columns
        .iter()
        .map(|col| {
            let clean_name = sanitize_terminal_text(&col.name);
            Cell::new(format!("{clean_name} ({})", col.cards.len())).fg(Color::Cyan)
        })
        .collect();
    table.set_header(headers);

    let max_cards = board
        .columns
        .iter()
        .map(|col| col.cards.len())
        .max()
        .unwrap_or(0);

    if max_cards == 0 {
        let empty_label = t(lang, "terminal.empty_cell");
        let empty_row: Vec<Cell> = board
            .columns
            .iter()
            .map(|_| Cell::new(&empty_label).fg(Color::DarkGrey))
            .collect();
        table.add_row(empty_row);
    } else {
        for i in 0..max_cards {
            let mut row: Vec<Cell> = Vec::with_capacity(board.columns.len());
            for col in &board.columns {
                if let Some(card) = col.cards.get(i) {
                    let mut cell_text = String::new();
                    if let Some(id) = &card.id {
                        let clean_id = sanitize_terminal_text(id);
                        cell_text.push_str(&format!("[{clean_id}] "));
                    }
                    cell_text.push_str(&sanitize_terminal_text(&card.title));

                    for meta in &card.metadata {
                        let clean_key = sanitize_terminal_text(&meta.key);
                        let clean_value = sanitize_terminal_text(&meta.value);
                        cell_text.push_str(&format!("\n• {clean_key}: {clean_value}"));
                    }
                    row.push(Cell::new(cell_text));
                } else {
                    row.push(Cell::new(""));
                }
            }
            table.add_row(row);
        }
    }

    let header = t_args(
        lang,
        "terminal.board_header",
        &[
            ("title", &board.title),
            ("total", &board.total_cards().to_string()),
        ],
    );
    format!("{header}\n{table}\n")
}

/// Renders the recent boards list as a terminal table in English (default language).
#[must_use]
pub fn render_recents_terminal(paths: &[PathBuf]) -> String {
    render_recents_terminal_with_lang(paths, Language::En)
}

/// Renders the recent boards list as a terminal table using `lang`,
/// automatically skipping paths that no longer exist on disk.
#[must_use]
pub fn render_recents_terminal_with_lang(paths: &[PathBuf], lang: Language) -> String {
    let existing: Vec<&PathBuf> = paths.iter().filter(|path| path.exists()).collect();

    if existing.is_empty() {
        return t(lang, "terminal.recents_empty");
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic);

    table.set_header(vec![
        Cell::new("#").fg(Color::Cyan),
        Cell::new(t(lang, "terminal.recents_col_name")).fg(Color::Cyan),
        Cell::new(t(lang, "terminal.recents_col_path")).fg(Color::Cyan),
    ]);

    for (index, path) in existing.iter().enumerate() {
        let raw_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let clean_name = sanitize_terminal_text(&raw_name);
        let clean_path = sanitize_terminal_text(&path.display().to_string());

        table.add_row(vec![
            Cell::new((index + 1).to_string()),
            Cell::new(clean_name),
            Cell::new(clean_path),
        ]);
    }

    let header = t_args(
        lang,
        "terminal.recents_header",
        &[("count", &existing.len().to_string())],
    );
    format!("{header}\n{table}\n")
}

/// Formats a `ValidationReport` in CLI linter style in English (default language).
#[must_use]
pub fn render_validation_report(path: &Path, report: &ValidationReport, strict: bool) -> String {
    render_validation_report_with_lang(path, report, strict, Language::En)
}

/// Formats a `ValidationReport` in CLI linter style (`file:line: [ERROR|WARN] message`)
/// with a portable ASCII summary footer using `lang`.
#[must_use]
pub fn render_validation_report_with_lang(
    path: &Path,
    report: &ValidationReport,
    strict: bool,
    lang: Language,
) -> String {
    let display_path = path.display().to_string();

    if report.diagnostics.is_empty() {
        return t_args(lang, "terminal.check_clean", &[("path", &display_path)]);
    }

    let mut out = String::new();
    for diag in &report.diagnostics {
        let _ = writeln!(
            out,
            "{display_path}:{}: [{}] {}",
            diag.line,
            diag.severity.as_str(),
            diag.message
        );
    }

    let errors = report.error_count().to_string();
    let warnings = report.warning_count().to_string();
    if report.is_valid(strict) {
        let summary = t_args(
            lang,
            "terminal.check_ok",
            &[
                ("path", &display_path),
                ("errors", &errors),
                ("warnings", &warnings),
            ],
        );
        let _ = writeln!(out, "{summary}");
    } else {
        let strict_note = if strict && !report.has_errors() {
            t(lang, "terminal.check_strict_note")
        } else {
            String::new()
        };
        let summary = t_args(
            lang,
            "terminal.check_fail",
            &[
                ("path", &display_path),
                ("errors", &errors),
                ("warnings", &warnings),
                ("strict_note", &strict_note),
            ],
        );
        let _ = writeln!(out, "{summary}");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Card, CardStatus, Column};
    use crate::validator::{Diagnostic, DiagnosticCode, DiagnosticSeverity};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_render_board_terminal_layout() {
        let mut col_backlog = Column::new("Backlog");
        let mut card1 = Card::new(
            Some("TSK-001".to_string()),
            "Implementar CLI",
            CardStatus::Todo,
        );
        card1.add_metadata("Vía", "🟢 Estructurada");
        col_backlog.cards.push(card1);

        let mut col_done = Column::new("Done");
        let card2 = Card::new(
            Some("TSK-000".to_string()),
            "Parser básico",
            CardStatus::Done,
        );
        col_done.cards.push(card2);

        let board = Board {
            title: "Proyecto de Prueba".to_string(),
            columns: vec![col_backlog, col_done],
        };

        let output = render_board_terminal(&board);
        assert!(output.contains("Board: Proyecto de Prueba"));
        assert!(output.contains("Total: 2 cards"));
        assert!(output.contains("Backlog (1)"));
        assert!(output.contains("Done (1)"));
        assert!(output.contains("[TSK-001] Implementar CLI"));
        assert!(output.contains("• Vía: 🟢 Estructurada"));
        assert!(output.contains("[TSK-000] Parser básico"));

        let output_es = render_board_terminal_with_lang(&board, Language::Es);
        assert!(output_es.contains("Tablero: Proyecto de Prueba"));
        assert!(output_es.contains("Total: 2 tarjetas"));
    }

    #[test]
    fn test_render_board_terminal_empty() {
        let board = Board {
            title: "Empty Board".to_string(),
            columns: vec![Column::new("Backlog"), Column::new("Done")],
        };

        let output = render_board_terminal(&board);
        assert!(output.contains("Board: Empty Board"));
        assert!(output.contains("(empty)"));
    }

    #[test]
    fn test_sanitize_terminal_text_replaces_vs16_and_preserves_standard_emojis() {
        assert_eq!(sanitize_terminal_text("⚠️ Crítica"), "[!] Crítica");
        assert_eq!(
            sanitize_terminal_text("✔️ Hecho / ℹ️ Info"),
            "[x] Hecho / [i] Info"
        );
        assert_eq!(sanitize_terminal_text("Estado: ☀️ y 1️⃣"), "Estado: [*] y 1");
        assert_eq!(
            sanitize_terminal_text("🟢 Estructurada / ⚡ Orgánica"),
            "🟢 Estructurada / ⚡ Orgánica"
        );
    }

    #[test]
    fn test_render_board_terminal_sanitizes_vs16_for_straight_borders() {
        let mut col = Column::new("Backlog");
        let mut card = Card::new(Some("TSK-011".to_string()), "Migración", CardStatus::Todo);
        card.add_metadata("Vía", "⚠️ Crítica");
        col.cards.push(card);

        let board = Board {
            title: "Alineación".to_string(),
            columns: vec![col],
        };

        let output = render_board_terminal(&board);
        assert!(output.contains("• Vía: [!] Crítica"));
        assert!(!output.contains('\u{FE0F}'));
    }

    #[test]
    fn test_render_recents_terminal_empty_or_missing() {
        assert_eq!(
            render_recents_terminal(&[]),
            t(Language::En, "terminal.recents_empty")
        );

        let missing = vec![PathBuf::from("no_existe_kanban_12345.md")];
        assert_eq!(
            render_recents_terminal(&missing),
            t(Language::En, "terminal.recents_empty")
        );
    }

    #[test]
    fn test_render_recents_terminal_filters_missing_and_formats_table() {
        let dir = tempdir().expect("Failed to create temp dir");
        let first = dir.path().join("alpha.md");
        let missing = dir.path().join("ghost.md");
        let second = dir.path().join("beta.md");

        fs::write(&first, "# Alpha").expect("Write alpha.md");
        fs::write(&second, "# Beta").expect("Write beta.md");

        let output = render_recents_terminal(&[first, missing, second]);

        assert!(output.contains("Recent boards (2):"));
        assert!(output.contains(&t(Language::En, "terminal.recents_col_name")));
        assert!(output.contains(&t(Language::En, "terminal.recents_col_path")));
        assert!(output.contains("alpha.md"));
        assert!(output.contains("beta.md"));
        assert!(!output.contains("ghost.md"));
        assert!(output.contains("│ 1 "));
        assert!(output.contains("│ 2 "));
    }

    #[test]
    fn test_render_validation_report_clean_and_with_findings() {
        let clean = ValidationReport::default();
        let ok_out = render_validation_report(Path::new("BACKLOG.md"), &clean, false);
        assert!(ok_out.contains("[OK] BACKLOG.md: valid Kanban syntax"));

        let warn_report = ValidationReport {
            diagnostics: vec![Diagnostic {
                line: 12,
                severity: DiagnosticSeverity::Warning,
                code: DiagnosticCode::MissingCardId,
                message: "Missing ID".to_string(),
            }],
        };

        let permissive_out = render_validation_report(Path::new("BACKLOG.md"), &warn_report, false);
        assert!(permissive_out.contains("BACKLOG.md:12: [WARN] Missing ID"));
        assert!(permissive_out.contains("[OK] BACKLOG.md: valid (0 errors, 1 warnings)."));

        let strict_out = render_validation_report(Path::new("BACKLOG.md"), &warn_report, true);
        assert!(
            strict_out
                .contains("[FAIL] BACKLOG.md: 0 errors, 1 warnings (failed due to --strict).")
        );
    }
}
