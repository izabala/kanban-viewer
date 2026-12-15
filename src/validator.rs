//! Strict read-only validator for Kanban Markdown files.
//!
//! Detects structural and formatting issues (duplicate IDs, unclosed frontmatter,
//! invalid checkboxes, orphan or mis-indented metadata sub-bullets, missing Kanban
//! signature) with exact 1-indexed line numbers without modifying files or panicking.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

/// Severity of a diagnostic emitted by the Kanban validator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    /// Structural or integrity failure that invalidates the board.
    Error,
    /// Best-practice or recommended metadata warning (fails only under `--strict`).
    Warning,
}

impl DiagnosticSeverity {
    /// Compact textual representation for terminal output.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
        }
    }
}

/// Typed code classifying each validator finding programmatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCode {
    EmptyContent,
    UnclosedFrontmatter,
    NoColumnsFound,
    DuplicateCardId,
    EmptyCardId,
    EmptyCardTitle,
    InvalidCheckbox,
    OrphanMetadata,
    MalformedMetadataIndent,
    MalformedMetadataFormat,
    MissingCardId,
    MissingKanbanSignature,
}

/// Individual diagnostic reported for a specific line of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 1-indexed line number (`0` for global empty-file diagnostics).
    pub line: usize,
    pub severity: DiagnosticSeverity,
    pub code: DiagnosticCode,
    pub message: String,
}

/// Consolidated result of validating Kanban Markdown content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationReport {
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
    /// Returns `true` if at least one `Error` diagnostic is present.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    }

    /// Returns `true` if at least one `Warning` diagnostic is present.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Warning)
    }

    /// Total number of detected errors.
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count()
    }

    /// Total number of detected warnings.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count()
    }

    /// Determines whether validation succeeded.
    ///
    /// In normal mode (`strict == false`), warnings are tolerated; in strict mode
    /// (`strict == true`), both errors and warnings must be zero.
    #[must_use]
    pub fn is_valid(&self, strict: bool) -> bool {
        if strict {
            !self.has_errors() && !self.has_warnings()
        } else {
            !self.has_errors()
        }
    }
}

/// Result of analyzing a card's HTML comments for `<!-- id: ... -->`.
enum CardIdAnalysis<'a> {
    Present(&'a str),
    Empty,
    Missing,
}

/// Inspects a card line for `<!-- id: VALUE -->` and returns its status along with
/// the clean visible title (without the HTML ID comment).
fn analyze_card_id_and_title(raw_title: &str) -> (CardIdAnalysis<'_>, String) {
    if let Some(start_idx) = raw_title.find("<!--") {
        let after_start = &raw_title[start_idx..];
        if let Some(end_idx) = after_start.find("-->") {
            let full_end = start_idx + end_idx + 3;
            let comment = &raw_title[start_idx..full_end];

            let inner = comment
                .trim_start_matches("<!--")
                .trim_end_matches("-->")
                .trim();

            let id_state = match inner.strip_prefix("id:") {
                Some(raw_id) => {
                    let trimmed_id = raw_id.trim();
                    if trimmed_id.is_empty() {
                        CardIdAnalysis::Empty
                    } else {
                        CardIdAnalysis::Present(trimmed_id)
                    }
                }
                None => CardIdAnalysis::Missing,
            };

            let clean_title = format!(
                "{}{}",
                raw_title[..start_idx].trim_end(),
                raw_title[full_end..].trim_start()
            )
            .trim()
            .to_string();

            return (id_state, clean_title);
        }
    }

    (CardIdAnalysis::Missing, raw_title.trim().to_string())
}

/// Checks whether a line inside a column looks like a malformed checkbox attempt.
///
/// Avoids false positives on Markdown list links such as `- [text](https://...)`.
fn is_malformed_checkbox(trimmed: &str) -> bool {
    // 1. Valid checkbox prefix missing separating space before text (e.g. `- [ ]Task`)
    for valid_prefix in ["- [ ]", "- [/]", "- [x]", "- [X]"] {
        if let Some(rest) = trimmed.strip_prefix(valid_prefix) {
            return !rest.is_empty() && !rest.starts_with(char::is_whitespace);
        }
    }

    // 2. Bullet opening `- [` with invalid checkbox syntax
    if let Some(after_open) = trimmed.strip_prefix("- [") {
        if let Some((inside, after_close)) = after_open.split_once(']') {
            // If immediately followed by `(`, it is a Markdown link `- [label](url)`
            if after_close.starts_with('(') {
                return false;
            }
            // Any short bracket marker not matched above (e.g. `""`, `"~"`, `"v"`, `"  "`)
            return inside.chars().count() <= 2;
        }
        // Opened `- [` without closing `]` on the same line
        return true;
    }

    false
}

/// Checks whether a sub-bullet matches `- **Key:** Value` with a non-empty key.
fn is_valid_metadata_bullet(trimmed: &str) -> bool {
    let Some(without_bullet) = trimmed.strip_prefix('-') else {
        return false;
    };
    let without_space = without_bullet.trim_start();
    let Some(without_bold_start) = without_space.strip_prefix("**") else {
        return false;
    };
    let Some((key, _value)) = without_bold_start.split_once(":**") else {
        return false;
    };
    !key.trim().is_empty()
}

/// Returns `true` if the line looks like a metadata sub-bullet (`- **...`).
fn looks_like_metadata_bullet(trimmed: &str) -> bool {
    trimmed
        .strip_prefix('-')
        .is_some_and(|rest| rest.trim_start().starts_with("**"))
}

/// Validates Kanban Markdown content purely and deterministically.
///
/// Never mutates content or panics on malformed inputs.
#[must_use]
pub fn validate_kanban(content: &str) -> ValidationReport {
    let mut diagnostics = Vec::new();

    if content.trim().is_empty() {
        diagnostics.push(Diagnostic {
            line: 0,
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::EmptyContent,
            message: "The file is empty or contains only whitespace.".to_string(),
        });
        return ValidationReport { diagnostics };
    }

    let mut has_seen_non_empty = false;
    let mut frontmatter_open_line: Option<usize> = None;
    let mut has_kanban_signature = false;
    let mut columns_count: usize = 0;
    let mut active_card_line: Option<usize> = None;
    let mut seen_ids: HashMap<&str, usize> = HashMap::new();

    for (idx, line) in content.lines().enumerate() {
        let line_num = idx + 1;
        let trimmed = line.trim();

        // 1. Trailing `%% kanban:settings` block (marks Kanban signature and stops board parsing)
        if trimmed.starts_with("%% kanban:settings") {
            has_kanban_signature = true;
            break;
        }

        // 2. Leading YAML frontmatter
        if trimmed == "---" {
            if let Some(_open_line) = frontmatter_open_line {
                frontmatter_open_line = None;
                continue;
            } else if !has_seen_non_empty {
                frontmatter_open_line = Some(line_num);
                has_seen_non_empty = true;
                continue;
            }
        }

        if !trimmed.is_empty() {
            has_seen_non_empty = true;
        }

        if frontmatter_open_line.is_some() {
            if trimmed.contains("kanban-plugin:") {
                has_kanban_signature = true;
            }
            continue;
        }

        // 3. Column heading (`## Name`)
        if trimmed.starts_with("## ") {
            columns_count += 1;
            active_card_line = None;
            continue;
        }

        // Ignore card/metadata syntax outside columns
        if columns_count == 0 {
            continue;
        }

        // 4. Valid cards (`- [ ]`, `- [/]`, `- [x]`, `- [X]`) with proper spacing
        let valid_card_rest = trimmed
            .strip_prefix("- [ ]")
            .or_else(|| trimmed.strip_prefix("- [/]"))
            .or_else(|| trimmed.strip_prefix("- [x]"))
            .or_else(|| trimmed.strip_prefix("- [X]"))
            .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));

        if let Some(raw_rest) = valid_card_rest {
            let text_trimmed = raw_rest.trim();

            // Valid empty placeholders (e.g. `- [ ] <!-- No tasks -->`)
            if text_trimmed.starts_with("<!--")
                && text_trimmed.ends_with("-->")
                && !text_trimmed.contains("id:")
            {
                active_card_line = None;
                continue;
            }

            active_card_line = Some(line_num);
            let (id_analysis, clean_title) = analyze_card_id_and_title(text_trimmed);

            match id_analysis {
                CardIdAnalysis::Present(id_val) => {
                    if let Some(&first_line) = seen_ids.get(id_val) {
                        diagnostics.push(Diagnostic {
                            line: line_num,
                            severity: DiagnosticSeverity::Error,
                            code: DiagnosticCode::DuplicateCardId,
                            message: format!(
                                "Duplicate card ID '{id_val}' (previously defined on line {first_line})."
                            ),
                        });
                    } else {
                        seen_ids.insert(id_val, line_num);
                    }
                }
                CardIdAnalysis::Empty => {
                    diagnostics.push(Diagnostic {
                        line: line_num,
                        severity: DiagnosticSeverity::Error,
                        code: DiagnosticCode::EmptyCardId,
                        message: "Empty identifier comment `<!-- id: -->`.".to_string(),
                    });
                }
                CardIdAnalysis::Missing => {
                    diagnostics.push(Diagnostic {
                        line: line_num,
                        severity: DiagnosticSeverity::Warning,
                        code: DiagnosticCode::MissingCardId,
                        message: "Card is missing an `<!-- id: ... -->` identifier.".to_string(),
                    });
                }
            }

            if clean_title.is_empty() {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::EmptyCardTitle,
                    message: "Card has no visible title.".to_string(),
                });
            }
            continue;
        }

        // 5. Malformed checkboxes inside a column
        if is_malformed_checkbox(trimmed) {
            active_card_line = None;
            diagnostics.push(Diagnostic {
                line: line_num,
                severity: DiagnosticSeverity::Error,
                code: DiagnosticCode::InvalidCheckbox,
                message: format!(
                    "Invalid card checkbox: '{trimmed}'. Use `- [ ] `, `- [/] `, or `- [x] `."
                ),
            });
            continue;
        }

        // 6. Sub-bullet and metadata validation inside a column
        let starts_with_tab = line.starts_with('\t');
        let leading_spaces = line.chars().take_while(|&c| c == ' ').count();
        let valid_indent = starts_with_tab || (2..=4).contains(&leading_spaces);

        if valid_indent && trimmed.starts_with("- ") {
            if active_card_line.is_none() {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::OrphanMetadata,
                    message: "Orphan sub-bullet: does not belong to any active card.".to_string(),
                });
            } else if !is_valid_metadata_bullet(trimmed) {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::MalformedMetadataFormat,
                    message: format!(
                        "Invalid metadata format: '{trimmed}'. Expected `- **Key:** Value`."
                    ),
                });
            }
            continue;
        }

        if !starts_with_tab && leading_spaces < 2 && looks_like_metadata_bullet(trimmed) {
            if active_card_line.is_some() {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::MalformedMetadataIndent,
                    message:
                        "Mis-indented metadata: must use 2 to 4 spaces (or a tab) under its card."
                            .to_string(),
                });
            } else {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::OrphanMetadata,
                    message: "Orphan metadata without a parent card or indentation.".to_string(),
                });
            }
            continue;
        }

        if !starts_with_tab && leading_spaces > 4 && trimmed.starts_with("- ") {
            if active_card_line.is_some() {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::MalformedMetadataIndent,
                    message: format!(
                        "Excessive sub-bullet indentation ({leading_spaces} spaces): use 2 to 4 spaces."
                    ),
                });
            } else {
                diagnostics.push(Diagnostic {
                    line: line_num,
                    severity: DiagnosticSeverity::Error,
                    code: DiagnosticCode::OrphanMetadata,
                    message: "Orphan sub-bullet with excessive indentation.".to_string(),
                });
            }
            continue;
        }
    }

    if let Some(open_line) = frontmatter_open_line {
        diagnostics.push(Diagnostic {
            line: open_line,
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::UnclosedFrontmatter,
            message: "YAML frontmatter opened with `---` but never closed.".to_string(),
        });
    }

    if columns_count == 0 {
        diagnostics.push(Diagnostic {
            line: 1,
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::NoColumnsFound,
            message: "No Kanban columns found (`## Name`).".to_string(),
        });
    } else if !has_kanban_signature {
        diagnostics.push(Diagnostic {
            line: 1,
            severity: DiagnosticSeverity::Warning,
            code: DiagnosticCode::MissingKanbanSignature,
            message: "File lacks a Kanban signature (`kanban-plugin:` in frontmatter or `%% kanban:settings`)."
                .to_string(),
        });
    }

    diagnostics.sort_by_key(|d| d.line);

    ValidationReport { diagnostics }
}

/// Reads a Markdown file from disk in read-only mode and returns its `ValidationReport`.
///
/// # Errors
/// Returns `io::Error` if the file does not exist or cannot be read.
pub fn validate_kanban_file(path: &Path) -> Result<ValidationReport, io::Error> {
    let content = fs::read_to_string(path)?;
    Ok(validate_kanban(&content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn has_code(report: &ValidationReport, code: DiagnosticCode) -> bool {
        report.diagnostics.iter().any(|d| d.code == code)
    }

    #[test]
    fn test_valid_board_returns_clean_report() {
        let md = r#"---
kanban-plugin: basic
---

# Tablero Limpio

## Backlog
- [ ] Diseñar validador <!-- id: TSK-010 -->
  - **Vía:** 🟢 Estructurada
  - **Prioridad:** Alta
- [ ] <!-- Sin tareas -->

## Done
- [x] Tarea cerrada <!-- id: TSK-001 -->

%% kanban:settings
```json
{
  "kanban-plugin": "basic"
}
```
%%
"#;
        let report = validate_kanban(md);
        assert!(report.diagnostics.is_empty());
        assert!(report.is_valid(false));
        assert!(report.is_valid(true));
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.warning_count(), 0);
    }

    #[test]
    fn test_empty_content_and_no_columns() {
        let empty_report = validate_kanban("   \n  ");
        assert!(empty_report.has_errors());
        assert!(has_code(&empty_report, DiagnosticCode::EmptyContent));

        let no_cols = validate_kanban("# Solo título\n\nTexto sin columnas.");
        assert!(no_cols.has_errors());
        assert!(has_code(&no_cols, DiagnosticCode::NoColumnsFound));
    }

    #[test]
    fn test_unclosed_frontmatter_reports_opening_line() {
        let md =
            "---\nkanban-plugin: basic\n\n# Tablero\n## Backlog\n- [ ] Tarea <!-- id: T-1 -->\n";
        let report = validate_kanban(md);
        let diag = report
            .diagnostics
            .iter()
            .find(|d| d.code == DiagnosticCode::UnclosedFrontmatter)
            .expect("Debe detectar frontmatter sin cerrar");
        assert_eq!(diag.line, 1);
        assert_eq!(diag.severity, DiagnosticSeverity::Error);
    }

    #[test]
    fn test_duplicate_card_id_reports_exact_lines() {
        let md = r#"---
kanban-plugin: basic
---
# Tablero
## Backlog
- [ ] Primera tarea <!-- id: TSK-010 -->
## Done
- [x] Segunda tarea <!-- id: TSK-010 -->
"#;
        let report = validate_kanban(md);
        let dup = report
            .diagnostics
            .iter()
            .find(|d| d.code == DiagnosticCode::DuplicateCardId)
            .expect("Must detect duplicate ID");
        assert_eq!(dup.line, 8);
        assert!(dup.message.contains("TSK-010"));
        assert!(dup.message.contains("line 6"));
    }

    #[test]
    fn test_empty_id_and_empty_title() {
        let md = r#"---
kanban-plugin: basic
---
## Backlog
- [ ] Tarea sin valor de ID <!-- id:   -->
- [ ] <!-- id: TSK-099 -->
"#;
        let report = validate_kanban(md);
        assert!(has_code(&report, DiagnosticCode::EmptyCardId));
        assert!(has_code(&report, DiagnosticCode::EmptyCardTitle));
        assert_eq!(report.error_count(), 2);
    }

    #[test]
    fn test_invalid_checkbox_variants_and_markdown_link_exception() {
        let md = r#"---
kanban-plugin: basic
---
## Backlog
- [] Checkbox vacío sin espacio
- [~] Checkbox con símbolo inválido
- [ ]Sin espacio después de corchete
- [Enlace normal](https://example.com)
"#;
        let report = validate_kanban(md);
        let invalid_lines: Vec<usize> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::InvalidCheckbox)
            .map(|d| d.line)
            .collect();
        assert_eq!(invalid_lines, vec![5, 6, 7]);
    }

    #[test]
    fn test_metadata_orphan_indent_and_format_errors() {
        let md = r#"---
kanban-plugin: basic
---
## Backlog
  - **Huérfano:** Antes de cualquier tarjeta
- [ ] Tarjeta válida <!-- id: T-1 -->
- **SinSangria:** Falta indentación
 - **UnEspacio:** Sangría insuficiente
     - **CincoEspacios:** Sangría excesiva
  - **SinCierre: valor sin asteriscos de cierre
  - Sin negrita: valor
"#;
        let report = validate_kanban(md);
        assert!(has_code(&report, DiagnosticCode::OrphanMetadata));
        assert_eq!(
            report
                .diagnostics
                .iter()
                .filter(|d| d.code == DiagnosticCode::MalformedMetadataIndent)
                .count(),
            3
        );
        assert_eq!(
            report
                .diagnostics
                .iter()
                .filter(|d| d.code == DiagnosticCode::MalformedMetadataFormat)
                .count(),
            2
        );
    }

    #[test]
    fn test_warnings_and_strict_mode() {
        let md = "## Backlog\n- [ ] Tarjeta sin ID\n";
        let report = validate_kanban(md);

        assert!(!report.has_errors());
        assert!(report.has_warnings());
        assert!(has_code(&report, DiagnosticCode::MissingCardId));
        assert!(has_code(&report, DiagnosticCode::MissingKanbanSignature));
        assert_eq!(report.warning_count(), 2);

        assert!(report.is_valid(false));
        assert!(!report.is_valid(true));
    }

    #[test]
    fn test_validate_kanban_file_reads_without_modifying() {
        let mut file = NamedTempFile::new().expect("Crear archivo temporal");
        let content = "---\nkanban-plugin: basic\n---\n\n## Todo\n- [ ] OK <!-- id: A-1 -->\n";
        file.write_all(content.as_bytes())
            .expect("Escribir tablero temporal");

        let report = validate_kanban_file(file.path()).expect("Validar archivo");
        assert!(report.is_valid(true));
        let after = fs::read_to_string(file.path()).expect("Releer archivo");
        assert_eq!(after, content);
    }
}
