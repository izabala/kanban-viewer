//! Kanban board file loader from disk.
//!
//! Encapsulates file I/O and parser orchestration, ensuring strongly typed
//! error handling without panics.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use crate::models::Board;
use crate::parser::{ParseError, parse_kanban};

/// Typed errors that can occur when reading and parsing a board from disk.
#[derive(Debug)]
pub enum LoadError {
    /// Input/output error (missing file, insufficient permissions, etc.).
    Io(io::Error),
    /// Markdown syntax or structure error.
    Parse(ParseError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(err) => write!(f, "I/O error reading file: {err}"),
            LoadError::Parse(err) => write!(f, "Board parse error: {err}"),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Io(err) => Some(err),
            LoadError::Parse(err) => Some(err),
        }
    }
}

impl From<io::Error> for LoadError {
    fn from(err: io::Error) -> Self {
        LoadError::Io(err)
    }
}

impl From<ParseError> for LoadError {
    fn from(err: ParseError) -> Self {
        LoadError::Parse(err)
    }
}

/// Reads a Markdown file from disk and parses its contents into a `Board`.
///
/// # Errors
/// Returns `LoadError::Io` if the file cannot be read, or `LoadError::Parse`
/// if the board syntax has no valid columns. Never panics.
pub fn load_board_from_file(path: &Path) -> Result<Board, LoadError> {
    let content = fs::read_to_string(path)?;
    let board = parse_kanban(&content)?;
    Ok(board)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_load_board_success() {
        let mut file = NamedTempFile::new().expect("Failed to create temp file");
        writeln!(
            file,
            "# My Board\n\n## Column 1\n- [ ] Task 1 <!-- id: T-1 -->\n  - **Priority:** High"
        )
        .expect("Failed to write temp file");

        let board = load_board_from_file(file.path()).expect("Should load successfully");
        assert_eq!(board.title, "My Board");
        assert_eq!(board.columns.len(), 1);
        assert_eq!(board.total_cards(), 1);
    }

    #[test]
    fn test_load_board_missing_file_returns_io_error() {
        let non_existent_path = Path::new("non_existent_kanban_board_12345.md");
        let result = load_board_from_file(non_existent_path);

        assert!(result.is_err(), "Should fail when file does not exist");
        match result.unwrap_err() {
            LoadError::Io(err) => assert_eq!(err.kind(), io::ErrorKind::NotFound),
            LoadError::Parse(_) => panic!("Expected LoadError::Io, got LoadError::Parse"),
        }
    }

    #[test]
    fn test_load_board_corrupted_content_returns_parse_error() {
        let mut file = NamedTempFile::new().expect("Failed to create temp file");
        // File without valid columns (corrupted syntax for the parser)
        writeln!(file, "# Broken Board\nLoose text without columns or tasks")
            .expect("Failed to write temp file");

        let result = load_board_from_file(file.path());
        assert!(result.is_err(), "Should fail on content without columns");
        match result.unwrap_err() {
            LoadError::Parse(ParseError::NoColumnsFound) => {}
            other => panic!("Expected LoadError::Parse(NoColumnsFound), got {other:?}"),
        }
    }
}
