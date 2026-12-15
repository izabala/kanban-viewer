//! Canonical Kanban board template generation and safe file creation.
//!
//! Provides pure functions to generate Markdown templates compatible with
//! Obsidian Kanban and `kanban_viewer`, plus atomic disk creation helpers.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Typed errors that can occur when creating a new board file on disk.
#[derive(Debug)]
pub enum CreateBoardError {
    /// The target file already exists at the given path.
    AlreadyExists(PathBuf),
    /// General operating system I/O error.
    Io(io::Error),
}

impl fmt::Display for CreateBoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreateBoardError::AlreadyExists(path) => {
                write!(
                    f,
                    "File already exists: '{}'. Will not overwrite.",
                    path.display()
                )
            }
            CreateBoardError::Io(err) => write!(f, "I/O error creating file: {err}"),
        }
    }
}

impl std::error::Error for CreateBoardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CreateBoardError::AlreadyExists(_) => None,
            CreateBoardError::Io(err) => Some(err),
        }
    }
}

impl From<io::Error> for CreateBoardError {
    fn from(err: io::Error) -> Self {
        CreateBoardError::Io(err)
    }
}

/// Generates canonical Markdown text for a new Kanban board.
///
/// Defaults to `"Kanban Board"` when `title` is `None` or blank.
#[must_use]
pub fn generate_default_backlog_template(title: Option<&str>) -> String {
    let board_title = match title {
        Some(t) if !t.trim().is_empty() => t.trim(),
        _ => "Kanban Board",
    };

    format!(
        r#"---
kanban-plugin: basic
---

# {board_title}

## Backlog

## In Progress

## Done

%% kanban:settings
```json
{{
  "kanban-plugin": "basic"
}}
```
%%
"#
    )
}

/// Safely creates a new board file at the given path.
///
/// Atomically guarantees at the OS kernel level that an existing file is never
/// overwritten (`create_new(true)`).
///
/// # Errors
///
/// Returns `CreateBoardError::AlreadyExists` if the file already exists, or
/// `CreateBoardError::Io` if permissions or writes fail.
pub fn create_default_backlog_file(
    path: &Path,
    title: Option<&str>,
) -> Result<(), CreateBoardError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            return Err(CreateBoardError::AlreadyExists(path.to_path_buf()));
        }
        Err(err) => return Err(CreateBoardError::Io(err)),
    };

    let content = generate_default_backlog_template(title);
    file.write_all(content.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_kanban;
    use tempfile::tempdir;

    #[test]
    fn test_generate_default_backlog_template_content_and_parsing() {
        let content = generate_default_backlog_template(Some("My Agile Project"));
        assert!(content.contains("# My Agile Project"));
        assert!(content.contains("## Backlog"));
        assert!(content.contains("## In Progress"));
        assert!(content.contains("## Done"));
        assert!(content.contains("kanban-plugin: basic"));

        // Verify the core parser can read it without errors.
        let board = parse_kanban(&content).expect("Template must be valid Kanban");
        assert_eq!(board.title, "My Agile Project");
        assert_eq!(board.columns.len(), 3);
        assert_eq!(board.columns[0].name, "Backlog");
        assert_eq!(board.columns[1].name, "In Progress");
        assert_eq!(board.columns[2].name, "Done");
        assert_eq!(board.total_cards(), 0);
    }

    #[test]
    fn test_generate_default_backlog_template_fallback_title() {
        let content_none = generate_default_backlog_template(None);
        assert!(content_none.contains("# Kanban Board"));

        let content_empty = generate_default_backlog_template(Some("   "));
        assert!(content_empty.contains("# Kanban Board"));
    }

    #[test]
    fn test_create_default_backlog_file_success_and_protection() {
        let dir = tempdir().expect("Create temp dir");
        let file_path = dir.path().join("subdir").join("NEW_BACKLOG.md");

        // 1. Successful creation (must create parent directories if missing).
        let res = create_default_backlog_file(&file_path, Some("Sprint 1"));
        assert!(res.is_ok(), "File must be created successfully");
        assert!(file_path.exists());

        let read_content = fs::read_to_string(&file_path).expect("Read created file");
        assert!(read_content.contains("# Sprint 1"));

        // 2. Overwrite protection: creating it again must return AlreadyExists.
        let res_duplicate = create_default_backlog_file(&file_path, Some("Overwrite"));
        match res_duplicate {
            Err(CreateBoardError::AlreadyExists(p)) => {
                assert_eq!(p, file_path);
            }
            other => panic!("Expected AlreadyExists, got: {other:?}"),
        }

        // Original content must remain untouched.
        let final_content = fs::read_to_string(&file_path).expect("Read file after attempt");
        assert!(final_content.contains("# Sprint 1"));
    }
}
