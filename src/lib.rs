//! Core library for `kanban_viewer`.
//!
//! Provides domain models, deterministic Markdown parser, file loader,
//! templates, structural validation, surgical mutator, history, and config persistence.

pub mod config;
pub mod history;
pub mod i18n;
pub mod loader;
pub mod models;
pub mod mutator;
pub mod parser;
pub mod template;
pub mod terminal;
pub mod validator;

// Re-export the most common types for an ergonomic public API.
pub use config::{AppConfig, ConfigError};
pub use history::{
    DEFAULT_MAX_HISTORY_STEPS, HistoryEntry, HistoryError, HistoryStack, PendingHistoryStep,
    SelfWriteGuard, content_fingerprint,
};
pub use i18n::{Language, UnsupportedLanguageError, t, t_args};
pub use loader::{LoadError, load_board_from_file};
pub use models::{Board, Card, CardMetadata, CardStatus, Column};
pub use mutator::{
    ColumnReorderPosition, LineSpan, MutateError, ReorderPosition, add_card, add_card_with_status,
    add_column, move_card, mutate_file, remove_card, remove_empty_column, rename_board,
    rename_column, reorder_card, reorder_column, set_card_property, update_card, write_atomic,
};
pub use parser::{ParseError, parse_kanban};
pub use template::{
    CreateBoardError, create_default_backlog_file, generate_default_backlog_template,
};
pub use terminal::{
    render_board_terminal, render_board_terminal_with_lang, render_recents_terminal,
    render_recents_terminal_with_lang, render_validation_report,
    render_validation_report_with_lang,
};
pub use validator::{
    Diagnostic, DiagnosticCode, DiagnosticSeverity, ValidationReport, validate_kanban,
    validate_kanban_file,
};
