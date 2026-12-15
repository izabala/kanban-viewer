slint::include_modules!();

use kanban_viewer::{
    AppConfig, Board, Card, CardStatus, ColumnReorderPosition, CreateBoardError, HistoryStack,
    Language, LoadError, ParseError, ReorderPosition, SelfWriteGuard, add_card,
    add_card_with_status, add_column, create_default_backlog_file, load_board_from_file, move_card,
    mutate_file, parse_kanban, remove_card, remove_empty_column, rename_board, rename_column,
    render_board_terminal_with_lang, render_recents_terminal_with_lang,
    render_validation_report_with_lang, reorder_card, reorder_column, set_card_property, t, t_args,
    update_card, validate_kanban_file, write_atomic,
};
use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Supported CLI actions and subcommands for `kanban_viewer`.
#[derive(Debug, PartialEq, Eq)]
pub enum CliCommand {
    /// Launches the GUI directly. If `target_path` exists, loads it immediately.
    Gui { target_path: Option<PathBuf> },
    /// Initializes a new Kanban board with the standard template if it does not exist.
    Init { path: PathBuf },
    /// Renders the board as a table in the terminal without launching the GUI.
    Print { path: Option<PathBuf> },
    /// Validates one or more Kanban Markdown files in read-only mode.
    Check { paths: Vec<PathBuf>, strict: bool },
    /// Prints the recorded recent boards table in the terminal.
    Recents,
    /// Immediately opens the most recent board in the GUI or terminal.
    OpenLast { terminal: bool },
    /// Adds a card to a board column without losing metadata.
    Add {
        path: PathBuf,
        column: String,
        title: String,
        id: Option<String>,
        props: Vec<(String, String)>,
    },
    /// Moves a card to another column.
    Move {
        path: PathBuf,
        target: String,
        dest_column: String,
    },
    /// Reorders a card within its column.
    Reorder {
        path: PathBuf,
        target: String,
        position: ReorderPosition,
    },
    /// Creates or updates a property on a card.
    SetProp {
        path: PathBuf,
        target: String,
        key: String,
        value: String,
    },
    /// Removes a card from the board.
    Rm { path: PathBuf, target: String },
    /// Edits an existing card's title, column, ID, status, or metadata properties.
    Edit {
        path: PathBuf,
        target: String,
        title: Option<String>,
        dest_column: Option<String>,
        id: Option<String>,
        clear_id: bool,
        status: Option<CardStatus>,
        props: Vec<(String, String)>,
        clear_props: bool,
    },
    /// Renames the board's main H1 title.
    RenameBoard { path: PathBuf, new_title: String },
    /// Appends a new empty column to the board.
    AddColumn { path: PathBuf, name: String },
    /// Renames an existing column header.
    RenameColumn {
        path: PathBuf,
        current_name: String,
        new_name: String,
    },
    /// Removes an empty column from the board.
    RemoveColumn { path: PathBuf, name: String },
    /// Reorders a column on the board.
    ReorderColumn {
        path: PathBuf,
        name: String,
        position: ColumnReorderPosition,
    },
    /// Shows usage help.
    Help,
    /// Shows the crate version.
    Version,
}

/// Parses command-line arguments into a `CliCommand`.
pub fn parse_cli_args<I>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().skip(1);
    let first = match iter.next() {
        None => return Ok(CliCommand::Gui { target_path: None }),
        Some(arg) => arg,
    };

    match first.as_str() {
        "-h" | "--help" => Ok(CliCommand::Help),
        "-V" | "--version" => Ok(CliCommand::Version),
        "init" => {
            let path = iter
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("BACKLOG.md"));
            Ok(CliCommand::Init { path })
        }
        "check" => {
            let mut paths = Vec::new();
            let mut strict = false;

            for arg in iter {
                match arg.as_str() {
                    "--strict" | "-s" => strict = true,
                    other if other.starts_with('-') => {
                        return Err(format!(
                            "Unrecognized option for 'check': '{other}'. Use --help to see available options."
                        ));
                    }
                    path => paths.push(PathBuf::from(path)),
                }
            }

            if paths.is_empty() {
                paths.push(PathBuf::from("BACKLOG.md"));
            }

            Ok(CliCommand::Check { paths, strict })
        }
        "recents" => match iter.next() {
            None => Ok(CliCommand::Recents),
            Some(extra) => Err(format!(
                "Unexpected argument for 'recents': '{extra}'. Use --help to see available options."
            )),
        },
        "add" => parse_add_args(iter),
        "move" => {
            let (path, pos) = extract_file_and_positionals(iter, "move")?;
            if pos.len() != 2 {
                return Err(
                    "Usage: kanban_viewer move [-f PATH] <ID_OR_TITLE> <DEST_COLUMN>".to_string(),
                );
            }
            Ok(CliCommand::Move {
                path,
                target: pos[0].clone(),
                dest_column: pos[1].clone(),
            })
        }
        "reorder" => {
            let (path, pos) = extract_file_and_positionals(iter, "reorder")?;
            if pos.len() != 2 {
                return Err(
                    "Usage: kanban_viewer reorder [-f PATH] <ID_OR_TITLE> <up|down|top|bottom|INDEX>"
                        .to_string(),
                );
            }
            let position = parse_reorder_position(&pos[1])?;
            Ok(CliCommand::Reorder {
                path,
                target: pos[0].clone(),
                position,
            })
        }
        "set-prop" => {
            let (path, pos) = extract_file_and_positionals(iter, "set-prop")?;
            if pos.len() != 3 {
                return Err(
                    "Usage: kanban_viewer set-prop [-f PATH] <ID_OR_TITLE> <KEY> <VALUE>"
                        .to_string(),
                );
            }
            Ok(CliCommand::SetProp {
                path,
                target: pos[0].clone(),
                key: pos[1].clone(),
                value: pos[2].clone(),
            })
        }
        "rm" => {
            let (path, pos) = extract_file_and_positionals(iter, "rm")?;
            if pos.len() != 1 {
                return Err("Usage: kanban_viewer rm [-f PATH] <ID_OR_TITLE>".to_string());
            }
            Ok(CliCommand::Rm {
                path,
                target: pos[0].clone(),
            })
        }
        "edit" => parse_edit_args(iter),
        "rename-board" => {
            let (path, pos) = extract_file_and_positionals(iter, "rename-board")?;
            if pos.len() != 1 {
                return Err("Usage: kanban_viewer rename-board [-f PATH] <NEW_TITLE>".to_string());
            }
            Ok(CliCommand::RenameBoard {
                path,
                new_title: pos[0].clone(),
            })
        }
        "add-col" => {
            let (path, pos) = extract_file_and_positionals(iter, "add-col")?;
            if pos.len() != 1 {
                return Err("Usage: kanban_viewer add-col [-f PATH] <NAME>".to_string());
            }
            Ok(CliCommand::AddColumn {
                path,
                name: pos[0].clone(),
            })
        }
        "rename-col" => {
            let (path, pos) = extract_file_and_positionals(iter, "rename-col")?;
            if pos.len() != 2 {
                return Err(
                    "Usage: kanban_viewer rename-col [-f PATH] <CURRENT_NAME> <NEW_NAME>"
                        .to_string(),
                );
            }
            Ok(CliCommand::RenameColumn {
                path,
                current_name: pos[0].clone(),
                new_name: pos[1].clone(),
            })
        }
        "rm-col" => {
            let (path, pos) = extract_file_and_positionals(iter, "rm-col")?;
            if pos.len() != 1 {
                return Err("Usage: kanban_viewer rm-col [-f PATH] <NAME>".to_string());
            }
            Ok(CliCommand::RemoveColumn {
                path,
                name: pos[0].clone(),
            })
        }
        "reorder-col" => {
            let (path, pos) = extract_file_and_positionals(iter, "reorder-col")?;
            if pos.len() != 2 {
                return Err(
                    "Usage: kanban_viewer reorder-col [-f PATH] <NAME> <left|right|first|last|INDEX>"
                        .to_string(),
                );
            }
            let position = parse_column_reorder_position(&pos[1])?;
            Ok(CliCommand::ReorderColumn {
                path,
                name: pos[0].clone(),
                position,
            })
        }
        "-l" | "--last" => match iter.next().as_deref() {
            None => Ok(CliCommand::OpenLast { terminal: false }),
            Some("print" | "--cli") => match iter.next() {
                None => Ok(CliCommand::OpenLast { terminal: true }),
                Some(extra) => Err(format!(
                    "Unexpected argument after '--last': '{extra}'. Use --help to see available options."
                )),
            },
            Some(extra) => Err(format!(
                "Incompatible option or argument with '--last': '{extra}'. Use --help to see available options."
            )),
        },
        "print" | "--cli" => match iter.next() {
            None => Ok(CliCommand::Print { path: None }),
            Some(arg) if arg == "--last" || arg == "-l" => match iter.next() {
                None => Ok(CliCommand::OpenLast { terminal: true }),
                Some(extra) => Err(format!(
                    "Unexpected argument after '--last': '{extra}'. Use --help to see available options."
                )),
            },
            Some(arg) if arg.starts_with('-') => Err(format!(
                "Unrecognized option for 'print': '{arg}'. Use --help to see available options."
            )),
            Some(path) => Ok(CliCommand::Print {
                path: Some(PathBuf::from(path)),
            }),
        },
        other if other.starts_with('-') => Err(format!(
            "Unrecognized option: '{other}'. Use --help to see available options."
        )),
        path => Ok(CliCommand::Gui {
            target_path: Some(PathBuf::from(path)),
        }),
    }
}

/// Extracts `-f / --file <PATH>` and positional arguments for edit subcommands.
fn extract_file_and_positionals<I>(
    mut iter: I,
    subcommand: &str,
) -> Result<(PathBuf, Vec<String>), String>
where
    I: Iterator<Item = String>,
{
    let mut path = PathBuf::from("BACKLOG.md");
    let mut positionals = Vec::new();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-f" | "--file" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires a file path."));
                };
                path = PathBuf::from(val);
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "Unrecognized option for '{subcommand}': '{other}'. Use --help to see available options."
                ));
            }
            pos => positionals.push(pos.to_string()),
        }
    }

    Ok((path, positionals))
}

fn parse_add_args<I>(mut iter: I) -> Result<CliCommand, String>
where
    I: Iterator<Item = String>,
{
    let mut path = PathBuf::from("BACKLOG.md");
    let mut id: Option<String> = None;
    let mut props: Vec<(String, String)> = Vec::new();
    let mut positionals = Vec::new();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-f" | "--file" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires a file path."));
                };
                path = PathBuf::from(val);
            }
            "--id" => {
                let Some(val) = iter.next() else {
                    return Err("Option '--id' requires an identifier.".to_string());
                };
                id = Some(val);
            }
            "--prop" | "-p" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires KEY=VALUE format."));
                };
                let Some((k, v)) = val.split_once('=') else {
                    return Err(format!(
                        "Invalid property format '{val}'. Expected KEY=VALUE."
                    ));
                };
                props.push((k.trim().to_string(), v.trim().to_string()));
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "Unrecognized option for 'add': '{other}'. Use --help to see available options."
                ));
            }
            pos => positionals.push(pos.to_string()),
        }
    }

    if positionals.len() != 2 {
        return Err(
            "Usage: kanban_viewer add [-f PATH] <COLUMN> <TITLE> [--id ID] [--prop KEY=VALUE]..."
                .to_string(),
        );
    }

    Ok(CliCommand::Add {
        path,
        column: positionals[0].clone(),
        title: positionals[1].clone(),
        id,
        props,
    })
}

fn parse_reorder_position(raw: &str) -> Result<ReorderPosition, String> {
    match raw.trim().to_lowercase().as_str() {
        "up" => Ok(ReorderPosition::Up),
        "down" => Ok(ReorderPosition::Down),
        "top" => Ok(ReorderPosition::Top),
        "bottom" => Ok(ReorderPosition::Bottom),
        other => other.parse::<usize>().map(ReorderPosition::Index).map_err(|_| {
            format!(
                "Invalid position '{raw}'. Use 'up', 'down', 'top', 'bottom', or a numeric index."
            )
        }),
    }
}

fn parse_column_reorder_position(raw: &str) -> Result<ColumnReorderPosition, String> {
    match raw.trim().to_lowercase().as_str() {
        "left" => Ok(ColumnReorderPosition::Left),
        "right" => Ok(ColumnReorderPosition::Right),
        "first" => Ok(ColumnReorderPosition::First),
        "last" => Ok(ColumnReorderPosition::Last),
        other => other
            .parse::<usize>()
            .map(ColumnReorderPosition::Index)
            .map_err(|_| {
                format!(
                    "Invalid column position '{raw}'. Use 'left', 'right', 'first', 'last', or a numeric index."
                )
            }),
    }
}

fn parse_card_status(raw: &str) -> Result<CardStatus, String> {
    match raw.trim().to_lowercase().as_str() {
        "todo" => Ok(CardStatus::Todo),
        "in-progress" | "in_progress" | "inprogress" => Ok(CardStatus::InProgress),
        "done" => Ok(CardStatus::Done),
        _ => Err(format!(
            "Invalid status '{raw}'. Use 'todo', 'in-progress', or 'done'."
        )),
    }
}

fn parse_edit_args<I>(mut iter: I) -> Result<CliCommand, String>
where
    I: Iterator<Item = String>,
{
    let mut path = PathBuf::from("BACKLOG.md");
    let mut title: Option<String> = None;
    let mut dest_column: Option<String> = None;
    let mut id: Option<String> = None;
    let mut clear_id = false;
    let mut status: Option<CardStatus> = None;
    let mut props: Vec<(String, String)> = Vec::new();
    let mut clear_props = false;
    let mut positionals = Vec::new();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-f" | "--file" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires a file path."));
                };
                path = PathBuf::from(val);
            }
            "--title" => {
                let Some(val) = iter.next() else {
                    return Err("Option '--title' requires a title.".to_string());
                };
                title = Some(val);
            }
            "--col" | "--column" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires a column name."));
                };
                dest_column = Some(val);
            }
            "--id" => {
                let Some(val) = iter.next() else {
                    return Err("Option '--id' requires an identifier.".to_string());
                };
                id = Some(val);
            }
            "--clear-id" => {
                clear_id = true;
            }
            "--status" => {
                let Some(val) = iter.next() else {
                    return Err(
                        "Option '--status' requires 'todo', 'in-progress', or 'done'.".to_string(),
                    );
                };
                status = Some(parse_card_status(&val)?);
            }
            "--prop" | "-p" => {
                let Some(val) = iter.next() else {
                    return Err(format!("Option '{arg}' requires KEY=VALUE format."));
                };
                let Some((k, v)) = val.split_once('=') else {
                    return Err(format!(
                        "Invalid property format '{val}'. Expected KEY=VALUE."
                    ));
                };
                props.push((k.trim().to_string(), v.trim().to_string()));
            }
            "--clear-props" => {
                clear_props = true;
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "Unrecognized option for 'edit': '{other}'. Use --help to see available options."
                ));
            }
            pos => positionals.push(pos.to_string()),
        }
    }

    if id.is_some() && clear_id {
        return Err("Options '--id' and '--clear-id' cannot be used together.".to_string());
    }

    if positionals.len() != 1 {
        return Err(
            "Usage: kanban_viewer edit [-f PATH] <ID_OR_TITLE> [--title TITLE] [--col COLUMN] [--id ID | --clear-id] [--status todo|in-progress|done] [--prop KEY=VALUE]... [--clear-props]"
                .to_string(),
        );
    }

    if title.is_none()
        && dest_column.is_none()
        && id.is_none()
        && !clear_id
        && status.is_none()
        && props.is_empty()
        && !clear_props
    {
        return Err(
            "At least one edit option (--title, --col, --id, --clear-id, --status, --prop, --clear-props) is required."
                .to_string(),
        );
    }

    Ok(CliCommand::Edit {
        path,
        target: positionals.remove(0),
        title,
        dest_column,
        id,
        clear_id,
        status,
        props,
        clear_props,
    })
}

/// Applies partial CLI card edits by preserving any omitted fields from the existing card.
#[allow(clippy::too_many_arguments)]
fn apply_cli_card_edit(
    content: &str,
    target: &str,
    title: Option<&str>,
    dest_column: Option<&str>,
    id: Option<&str>,
    clear_id: bool,
    status: Option<CardStatus>,
    props: &[(String, String)],
    clear_props: bool,
) -> Result<String, kanban_viewer::MutateError> {
    use kanban_viewer::MutateError;

    let clean_target = target.trim();
    if clean_target.is_empty() {
        return Err(MutateError::InvalidArgument(
            "Card selector cannot be empty".to_string(),
        ));
    }

    let board = parse_kanban(content).map_err(MutateError::Parse)?;

    let id_matches: Vec<(usize, usize)> = board
        .columns
        .iter()
        .enumerate()
        .flat_map(|(ci, col)| {
            col.cards.iter().enumerate().filter_map(move |(ki, card)| {
                if card.id.as_deref() == Some(clean_target) {
                    Some((ci, ki))
                } else {
                    None
                }
            })
        })
        .collect();

    let (col_idx, card_idx) = if id_matches.len() == 1 {
        id_matches[0]
    } else if id_matches.len() > 1 {
        return Err(MutateError::AmbiguousCard(clean_target.to_string()));
    } else {
        let title_matches: Vec<(usize, usize)> = board
            .columns
            .iter()
            .enumerate()
            .flat_map(|(ci, col)| {
                col.cards.iter().enumerate().filter_map(move |(ki, card)| {
                    if card.title == clean_target {
                        Some((ci, ki))
                    } else {
                        None
                    }
                })
            })
            .collect();

        if title_matches.len() == 1 {
            title_matches[0]
        } else if title_matches.len() > 1 {
            return Err(MutateError::AmbiguousCard(clean_target.to_string()));
        } else {
            return Err(MutateError::CardNotFound(clean_target.to_string()));
        }
    };

    let current_col = &board.columns[col_idx];
    let current_card = &current_col.cards[card_idx];

    let final_title = title.unwrap_or(&current_card.title);
    let final_dest_column = dest_column.unwrap_or(&current_col.name);
    let final_id = if clear_id {
        None
    } else {
        id.or(current_card.id.as_deref())
    };
    let final_status = status.unwrap_or_else(|| current_card.status.clone());

    let mut merged_props: Vec<(String, String)> = if clear_props {
        Vec::new()
    } else {
        current_card
            .metadata
            .iter()
            .map(|m| (m.key.clone(), m.value.clone()))
            .collect()
    };

    for (k, v) in props {
        if let Some(existing) = merged_props
            .iter_mut()
            .find(|(ek, _)| ek.eq_ignore_ascii_case(k))
        {
            existing.1 = v.clone();
        } else {
            merged_props.push((k.clone(), v.clone()));
        }
    }

    let prop_refs: Vec<(&str, &str)> = merged_props
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    update_card(
        content,
        clean_target,
        final_dest_column,
        final_title,
        final_id,
        final_status,
        &prop_refs,
    )
}

/// Extracts global `--lang <en|es>` / `--lang=<en|es>` flag from raw CLI arguments.
pub fn extract_lang_flag<I>(args: I) -> Result<(Option<Language>, Vec<String>), String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let mut filtered = Vec::new();
    let mut lang_override = None;

    if let Some(bin) = iter.next() {
        filtered.push(bin);
    }

    while let Some(arg) = iter.next() {
        if arg == "--lang" {
            let val = iter
                .next()
                .ok_or_else(|| "Missing value after --lang (expected: en or es).".to_string())?;
            let parsed = val.parse::<Language>().map_err(|e| e.to_string())?;
            lang_override = Some(parsed);
        } else if let Some(val) = arg.strip_prefix("--lang=") {
            let parsed = val.parse::<Language>().map_err(|e| e.to_string())?;
            lang_override = Some(parsed);
        } else {
            filtered.push(arg);
        }
    }

    Ok((lang_override, filtered))
}

fn execute_mutation<F>(path: &Path, success_key: &str, lang: Language, op: F)
where
    F: FnOnce(&str) -> Result<String, kanban_viewer::MutateError>,
{
    match mutate_file(path, op) {
        Ok(()) => {
            let action = t(lang, success_key);
            println!(
                "{}",
                t_args(
                    lang,
                    "cli.mutation_ok",
                    &[("action", &action), ("path", &path.display().to_string())],
                )
            );
        }
        Err(err) => {
            eprintln!(
                "{}",
                t_args(
                    lang,
                    "cli.mutation_err",
                    &[
                        ("path", &path.display().to_string()),
                        ("error", &err.to_string()),
                    ],
                )
            );
            std::process::exit(1);
        }
    }
}

/// Prints CLI help to stdout in the given language.
fn print_help(lang: Language) {
    println!(
        "{}",
        t_args(lang, "cli.help", &[("version", env!("CARGO_PKG_VERSION"))])
    );
}

/// Loads a board from disk and prints it as a terminal table or exits with code 1.
fn print_board_or_exit(target: &Path, lang: Language) {
    match load_board_from_file(target) {
        Ok(board) => {
            print!("{}", render_board_terminal_with_lang(&board, lang));
        }
        Err(err) => {
            eprintln!(
                "{}",
                t_args(
                    lang,
                    "cli.load_err",
                    &[
                        ("path", &target.display().to_string()),
                        ("error", &err.to_string()),
                    ],
                )
            );
            std::process::exit(1);
        }
    }
}

/// Runs validation over a list of paths and reports whether all passed.
fn execute_check(paths: &[PathBuf], strict: bool, lang: Language) -> bool {
    let mut all_valid = true;
    for path in paths {
        match validate_kanban_file(path) {
            Ok(report) => {
                print!(
                    "{}",
                    render_validation_report_with_lang(path, &report, strict, lang)
                );
                if !report.is_valid(strict) {
                    all_valid = false;
                }
            }
            Err(err) => {
                eprintln!(
                    "{}",
                    t_args(
                        lang,
                        "cli.read_err",
                        &[
                            ("path", &path.display().to_string()),
                            ("error", &err.to_string()),
                        ],
                    )
                );
                all_valid = false;
            }
        }
    }
    all_valid
}

/// Mapea el estado de dominio `CardStatus` a la cadena esperada por la interfaz Slint.
fn card_status_to_slint_str(status: &CardStatus) -> &'static str {
    match status {
        CardStatus::Todo => "Todo",
        CardStatus::InProgress => "InProgress",
        CardStatus::Done => "Done",
    }
}

/// Base height of each card in logical pixels (padding 12*2 + id/status 18 + gap 8 + title 18).
const CARD_BASE_HEIGHT: f32 = 68.0;
/// Approximate additional height for each extra wrapped line of a long title.
const CARD_TITLE_LINE_HEIGHT: f32 = 18.0;
/// Approximate height for each metadata tag on a card (tag box + gap).
const CARD_TAG_HEIGHT: f32 = 22.0;
/// Vertical spacing between consecutive cards inside a column.
const CARDS_GAP: f32 = 10.0;
/// Top and bottom vertical padding of the cards container.
const CONTAINER_VERTICAL_PADDING: f32 = 8.0;

/// Estimates the total pixel height a card will occupy in the Slint layout.
fn estimate_card_height(card: &Card) -> f32 {
    let mut h = CARD_BASE_HEIGHT;
    // Titles longer than 32 characters wrap onto extra lines in 320px columns
    let extra_lines = (card.title.chars().count().saturating_sub(32)) / 32;
    h += extra_lines as f32 * CARD_TITLE_LINE_HEIGHT;
    h += card.metadata.len() as f32 * CARD_TAG_HEIGHT;
    h
}

/// Transforms the `Board` domain model into a Slint-compatible `ModelRc<ColumnData>`.
fn board_to_slint_columns(board: &Board) -> ModelRc<ColumnData> {
    let mut slint_columns = Vec::new();

    for col in &board.columns {
        let mut slint_cards = Vec::new();
        let mut total_h = CONTAINER_VERTICAL_PADDING;

        for (i, card) in col.cards.iter().enumerate() {
            let tags: Vec<TagData> = card
                .metadata
                .iter()
                .map(|m| TagData {
                    key: SharedString::from(m.key.clone()),
                    value: SharedString::from(m.value.clone()),
                })
                .collect();

            slint_cards.push(CardData {
                id: SharedString::from(card.id.clone().unwrap_or_default()),
                title: SharedString::from(card.title.clone()),
                status: SharedString::from(card_status_to_slint_str(&card.status)),
                tags: ModelRc::new(VecModel::from(tags)),
            });

            total_h += estimate_card_height(card);
            if i + 1 < col.cards.len() {
                total_h += CARDS_GAP;
            }
        }
        total_h += CONTAINER_VERTICAL_PADDING;

        slint_columns.push(ColumnData {
            name: SharedString::from(col.name.clone()),
            cards: ModelRc::new(VecModel::from(slint_cards)),
            total_height: total_h,
        });
    }

    ModelRc::new(VecModel::from(slint_columns))
}

/// Applies the board state to the Slint UI models.
fn apply_board_to_ui(app: &AppWindow, board: &Board, file_path: &Path) {
    let file_name = file_path.file_name().and_then(|s| s.to_str()).unwrap_or("");

    app.set_has_board(true);
    app.set_board_title(SharedString::from(board.title.clone()));
    app.set_file_name(SharedString::from(file_name));
    app.set_file_path(SharedString::from(file_path.display().to_string()));
    app.set_total_cards_count(board.total_cards() as i32);
    app.set_status_message(SharedString::from(""));
    app.set_columns(board_to_slint_columns(board));
}

/// Syncs the persisted zoom level to the Slint window properties.
fn apply_zoom_to_ui(app: &AppWindow, config: &AppConfig) {
    app.set_zoom_percent(i32::from(config.normalized_zoom_percent()));
    app.set_zoom_factor(config.zoom_factor());
}

/// Synchronizes UI scale (`UI Scale`) to `AppWindow` and the global `UiMetrics` singleton.
fn apply_ui_scale_to_ui(app: &AppWindow, config: &AppConfig) {
    let factor = config.ui_scale_factor();
    app.set_ui_scale_percent(i32::from(config.normalized_ui_scale_percent()));
    app.set_ui_scale_factor(factor);
    app.global::<UiMetrics>().set_scale(factor);
}

/// Returns the active UI language from the `I18n` Slint global.
pub(crate) fn current_ui_language(app: &AppWindow) -> Language {
    app.global::<I18n>()
        .get_current_language()
        .as_str()
        .parse::<Language>()
        .unwrap_or_default()
}

/// Updates all reactive `I18n` global properties in Slint for the given `lang`.
pub(crate) fn retranslate_ui(app: &AppWindow, lang: Language) {
    let g = app.global::<I18n>();
    let set = |key: &str| SharedString::from(t(lang, key));

    g.set_current_language(SharedString::from(lang.code()));
    g.set_toolbar_new(set("toolbar.new"));
    g.set_toolbar_open(set("toolbar.open"));
    g.set_toolbar_recents(set("toolbar.recents"));
    g.set_toolbar_window(set("toolbar.window"));
    g.set_empty_title(set("empty.title"));
    g.set_empty_subtitle(set("empty.subtitle"));
    g.set_empty_new_board(set("empty.new_board"));
    g.set_empty_open_markdown(set("empty.open_markdown"));
    g.set_status_watching(set("status.watching"));
    g.set_status_ready(set("status.ready"));
    g.set_status_columns_label(set("status.columns_label"));
    g.set_status_cards_label(set("status.cards_label"));
    g.set_modal_close_esc(set("modal.close_esc"));
    g.set_help_title(set("help.title"));
    g.set_help_syntax_section(set("help.syntax_section"));
    g.set_help_syntax_example(set("help.syntax_example"));
    g.set_help_syntax_note(set("help.syntax_note"));
    g.set_help_shortcuts_section(set("help.shortcuts_section"));
    g.set_help_shortcut_new(set("help.shortcut_new"));
    g.set_help_shortcut_open(set("help.shortcut_open"));
    g.set_help_shortcut_recents(set("help.shortcut_recents"));
    g.set_help_shortcut_settings(set("help.shortcut_settings"));
    g.set_help_shortcut_cols(set("help.shortcut_cols"));
    g.set_help_shortcut_cards(set("help.shortcut_cards"));
    g.set_help_shortcut_move(set("help.shortcut_move"));
    g.set_help_shortcut_reorder(set("help.shortcut_reorder"));
    g.set_help_shortcut_reorder_ends(set("help.shortcut_reorder_ends"));
    g.set_help_shortcut_undo_redo(set("help.shortcut_undo_redo"));
    g.set_help_shortcut_zoom(set("help.shortcut_zoom"));
    g.set_help_shortcut_ui_scale(set("help.shortcut_ui_scale"));
    g.set_help_shortcut_help(set("help.shortcut_help"));
    g.set_help_alt_arrows(set("help.alt_arrows"));
    g.set_recents_title(set("recents.title"));
    g.set_recents_empty_title(set("recents.empty_title"));
    g.set_recents_empty_subtitle(set("recents.empty_subtitle"));
    g.set_recents_open(set("recents.open"));
    g.set_recents_new_window(set("recents.new_window"));
    g.set_recents_independent_window(set("recents.independent_window"));
    g.set_settings_title(set("settings.title"));
    g.set_settings_ui_scale_title(set("settings.ui_scale_title"));
    g.set_settings_ui_scale_desc(set("settings.ui_scale_desc"));
    g.set_settings_zoom_title(set("settings.zoom_title"));
    g.set_settings_zoom_desc(set("settings.zoom_desc"));
    g.set_settings_language_title(set("settings.language_title"));
    g.set_settings_language_desc(set("settings.language_desc"));
    g.set_settings_footer_hint(set("settings.footer_hint"));
    g.set_settings_in_progress_title(set("settings.in_progress_title"));
    g.set_settings_in_progress_desc(set("settings.in_progress_desc"));
    g.set_settings_in_progress_enabled(set("settings.in_progress_enabled"));
    g.set_settings_in_progress_disabled(set("settings.in_progress_disabled"));
    g.set_toolbar_new_card(set("ui.toolbar.new_card"));
    g.set_card_editor_create_title(set("ui.card_editor.create_title"));
    g.set_card_editor_edit_title(set("ui.card_editor.edit_title"));
    g.set_card_editor_column_label(set("ui.card_editor.column_label"));
    g.set_card_editor_title_label(set("ui.card_editor.title_label"));
    g.set_card_editor_title_placeholder(set("ui.card_editor.title_placeholder"));
    g.set_card_editor_id_label(set("ui.card_editor.id_label"));
    g.set_card_editor_id_placeholder(set("ui.card_editor.id_placeholder"));
    g.set_card_editor_id_auto(set("ui.card_editor.id_auto"));
    g.set_card_editor_status_label(set("ui.card_editor.status_label"));
    g.set_card_editor_status_todo(set("ui.card_editor.status_todo"));
    g.set_card_editor_status_in_progress(set("ui.card_editor.status_in_progress"));
    g.set_card_editor_status_done(set("ui.card_editor.status_done"));
    g.set_card_editor_props_label(set("ui.card_editor.props_label"));
    g.set_card_editor_prop_add(set("ui.card_editor.prop_add"));
    g.set_card_editor_prop_key_placeholder(set("ui.card_editor.prop_key_placeholder"));
    g.set_card_editor_prop_value_placeholder(set("ui.card_editor.prop_value_placeholder"));
    g.set_card_editor_save(set("ui.card_editor.save"));
    g.set_card_editor_cancel(set("ui.card_editor.cancel"));
    g.set_card_editor_delete(set("ui.card_editor.delete"));
    g.set_card_editor_delete_confirm(set("ui.card_editor.delete_confirm"));
    g.set_toolbar_new_column(set("ui.toolbar.new_column"));
    g.set_structure_rename_board_title(set("ui.structure.rename_board_title"));
    g.set_structure_add_column_title(set("ui.structure.add_column_title"));
    g.set_structure_edit_column_title(set("ui.structure.edit_column_title"));
    g.set_structure_board_title_label(set("ui.structure.board_title_label"));
    g.set_structure_column_name_label(set("ui.structure.column_name_label"));
    g.set_structure_board_title_placeholder(set("ui.structure.board_title_placeholder"));
    g.set_structure_column_name_placeholder(set("ui.structure.column_name_placeholder"));
    g.set_structure_save(set("ui.structure.save"));
    g.set_structure_cancel(set("ui.structure.cancel"));
    g.set_structure_delete_column(set("ui.structure.delete_column"));
    g.set_structure_delete_column_confirm(set("ui.structure.delete_column_confirm"));
    g.set_structure_non_empty_hint(set("ui.structure.non_empty_hint"));
}

/// Registers the `set-language` callback in `AppWindow`, retranslating the UI and persisting config.
pub(crate) fn register_language_callback(
    app: &AppWindow,
    config_arc: &Arc<Mutex<AppConfig>>,
    config_path: Option<PathBuf>,
) {
    let initial_allow = config_arc.lock().unwrap().allow_in_progress_checkbox;
    app.set_allow_in_progress_checkbox(initial_allow);

    let app_weak = app.as_weak();
    let config_lang = Arc::clone(config_arc);
    let config_path_lang = config_path.clone();
    app.on_set_language(move |lang_code| {
        let Ok(lang) = lang_code.as_str().parse::<Language>() else {
            return;
        };
        if let Some(app) = app_weak.upgrade() {
            {
                let mut cfg = config_lang.lock().unwrap();
                cfg.language = lang;
                persist_config(&cfg, config_path_lang.as_deref());
            }
            retranslate_ui(&app, lang);
        }
    });

    let app_weak_compat = app.as_weak();
    let config_compat = Arc::clone(config_arc);
    app.on_set_allow_in_progress_checkbox(move |allow| {
        if let Some(app) = app_weak_compat.upgrade() {
            {
                let mut cfg = config_compat.lock().unwrap();
                cfg.allow_in_progress_checkbox = allow;
                persist_config(&cfg, config_path.as_deref());
            }
            app.set_allow_in_progress_checkbox(allow);
        }
    });
}

/// Projects the configured recent files list onto the GUI model,
/// filtering out paths that no longer exist on disk to keep history clean.
pub(crate) fn update_recents_in_ui(app: &AppWindow, config: &AppConfig) {
    let recent_items: Vec<RecentItem> = config
        .recent_files
        .iter()
        .filter(|path| path.exists())
        .map(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            RecentItem {
                name: SharedString::from(name),
                path: SharedString::from(path.display().to_string()),
            }
        })
        .collect();
    app.set_recent_items(ModelRc::new(VecModel::from(recent_items)));
}

/// Lanza una nueva instancia del visor en un subproceso independiente del sistema operativo.
/// If `target_path` is provided, passes it as an argument to open that board immediately.
pub(crate) fn spawn_new_window(target_path: Option<&str>) {
    match std::env::current_exe() {
        Ok(exe_path) => {
            let mut cmd = std::process::Command::new(exe_path);
            if let Some(path) = target_path
                && !path.trim().is_empty()
            {
                cmd.arg(path);
            }
            match cmd.spawn() {
                Ok(child) => {
                    println!(
                        "[Multi-Instance] New window launched successfully (PID: {})",
                        child.id()
                    );
                }
                Err(err) => {
                    eprintln!("[Multi-Instance Error] Failed to launch new window: {err}");
                }
            }
        }
        Err(err) => {
            eprintln!("[Multi-Instance Error] Could not determine current executable: {err}");
        }
    }
}

/// Persists `AppConfig` to an explicit path if provided, or to the canonical default path.
fn persist_config(cfg: &AppConfig, config_path: Option<&Path>) {
    let res = match config_path {
        Some(path) => cfg.save_to_path(path),
        None => cfg.save(),
    };
    if let Err(err) = res {
        eprintln!("[Config Warning] Could not persist configuration: {err}");
    }
}

/// Updates a visual metric (`zoom` or `ui_scale`) using function pointers,
/// syncs Slint, and persists to disk.
fn update_config_metric_and_save(
    app: &AppWindow,
    config_arc: &Arc<Mutex<AppConfig>>,
    config_path: Option<&Path>,
    updater: fn(&mut AppConfig) -> u16,
    applier: fn(&AppWindow, &AppConfig),
) {
    let mut cfg = config_arc.lock().unwrap();
    let _ = updater(&mut cfg);
    applier(app, &cfg);
    persist_config(&cfg, config_path);
}

/// Moves a card from `(col_idx, card_idx)` to an adjacent column (`col_delta` = -1 or +1),
/// persists atomically to disk, updates `SelfWriteGuard`, and records the step in `HistoryStack`.
fn perform_gui_move(
    path: &Path,
    col_idx: usize,
    card_idx: usize,
    col_delta: isize,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<Option<(Board, usize, usize, String)>, String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;

    let dest_col_isize = col_idx as isize + col_delta;
    if dest_col_isize < 0 || dest_col_isize >= board.columns.len() as isize {
        return Ok(None);
    }
    let dest_col_idx = dest_col_isize as usize;

    let card = board
        .columns
        .get(col_idx)
        .and_then(|c| c.cards.get(card_idx))
        .ok_or_else(|| t(lang, "gui.err.card_missing"))?;
    let dest_name = &board.columns[dest_col_idx].name;
    let target = card.id.as_deref().unwrap_or(card.title.as_str());

    let after = move_card(&before, target, dest_name).map_err(|err| err.to_string())?;
    if after == before {
        return Ok(None);
    }

    guard.record_write(&after);
    if let Err(err) = write_atomic(path, &after) {
        guard.clear();
        return Err(t_args(
            lang,
            "gui.err.save_move",
            &[("error", &err.to_string())],
        ));
    }

    let new_board = parse_kanban(&after).map_err(|err| err.to_string())?;
    let new_card_idx = new_board
        .columns
        .get(dest_col_idx)
        .map(|c| c.cards.len().saturating_sub(1))
        .unwrap_or(0);
    let desc = t_args(
        lang,
        "gui.desc.moved",
        &[("title", &card.title), ("column", dest_name)],
    );
    history.record(before, after, desc.clone());

    Ok(Some((new_board, dest_col_idx, new_card_idx, desc)))
}

/// Reorders a card within its column (`up = true`) or down (`up = false`),
/// atomically persists to disk, updates `SelfWriteGuard`, and records the step in `HistoryStack`.
fn perform_gui_reorder(
    path: &Path,
    col_idx: usize,
    card_idx: usize,
    pos: ReorderPosition,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<Option<(Board, usize, usize, String)>, String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;

    let col = board
        .columns
        .get(col_idx)
        .ok_or_else(|| t(lang, "gui.err.column_missing"))?;
    let card = col
        .cards
        .get(card_idx)
        .ok_or_else(|| t(lang, "gui.err.card_missing"))?;

    let is_noop = match pos {
        ReorderPosition::Up | ReorderPosition::Top => card_idx == 0,
        ReorderPosition::Down | ReorderPosition::Bottom => card_idx + 1 >= col.cards.len(),
        ReorderPosition::Index(idx) => idx == card_idx || idx >= col.cards.len(),
    };
    if is_noop {
        return Ok(None);
    }

    let target = card.id.as_deref().unwrap_or(card.title.as_str());
    let after = reorder_card(&before, target, pos).map_err(|err| err.to_string())?;
    if after == before {
        return Ok(None);
    }

    guard.record_write(&after);
    if let Err(err) = write_atomic(path, &after) {
        guard.clear();
        return Err(t_args(
            lang,
            "gui.err.save_reorder",
            &[("error", &err.to_string())],
        ));
    }

    let new_board = parse_kanban(&after).map_err(|err| err.to_string())?;
    let new_card_idx = match pos {
        ReorderPosition::Up => card_idx - 1,
        ReorderPosition::Down => card_idx + 1,
        ReorderPosition::Top => 0,
        ReorderPosition::Bottom => col.cards.len().saturating_sub(1),
        ReorderPosition::Index(idx) => idx.min(col.cards.len().saturating_sub(1)),
    };
    let dir_label = match pos {
        ReorderPosition::Up => t(lang, "gui.dir.up"),
        ReorderPosition::Down => t(lang, "gui.dir.down"),
        ReorderPosition::Top => t(lang, "gui.dir.top"),
        ReorderPosition::Bottom | ReorderPosition::Index(_) => t(lang, "gui.dir.bottom"),
    };
    let desc = t_args(
        lang,
        "gui.desc.reordered",
        &[("title", &card.title), ("direction", &dir_label)],
    );
    history.record(before, after, desc.clone());

    Ok(Some((new_board, col_idx, new_card_idx, desc)))
}

/// Reverts the last mutation in memory if the file on disk has not been externally edited.
fn perform_gui_undo(
    path: &Path,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, String), String> {
    let current = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let step = history
        .prepare_undo(&current)
        .map_err(|err| err.to_string())?;

    guard.record_write(&step.target_content);
    if let Err(err) = write_atomic(path, &step.target_content) {
        guard.clear();
        return Err(t_args(
            lang,
            "gui.err.undo_disk",
            &[("error", &err.to_string())],
        ));
    }
    history.commit_undo();

    let new_board = parse_kanban(&step.target_content).map_err(|err| err.to_string())?;
    Ok((
        new_board,
        t_args(
            lang,
            "gui.status.undone",
            &[("description", &step.description)],
        ),
    ))
}

/// Reapplies the last undone mutation if the file on disk matches the expected state.
fn perform_gui_redo(
    path: &Path,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, String), String> {
    let current = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let step = history
        .prepare_redo(&current)
        .map_err(|err| err.to_string())?;

    guard.record_write(&step.target_content);
    if let Err(err) = write_atomic(path, &step.target_content) {
        guard.clear();
        return Err(t_args(
            lang,
            "gui.err.redo_disk",
            &[("error", &err.to_string())],
        ));
    }
    history.commit_redo();

    let new_board = parse_kanban(&step.target_content).map_err(|err| err.to_string())?;
    Ok((
        new_board,
        t_args(
            lang,
            "gui.status.redone",
            &[("description", &step.description)],
        ),
    ))
}

struct CardEditorSaveInput {
    dest_col_idx: usize,
    title: String,
    id: Option<String>,
    status: CardStatus,
    props: Vec<(String, String)>,
}

fn parse_card_status_input(raw: &str) -> CardStatus {
    match raw {
        "InProgress" => CardStatus::InProgress,
        "Done" => CardStatus::Done,
        _ => CardStatus::Todo,
    }
}

fn read_card_editor_props(app: &AppWindow) -> Vec<(String, String)> {
    let model = app.get_card_editor_props();
    let mut out = Vec::new();
    for i in 0..model.row_count() {
        if let Some(row) = model.row_data(i) {
            let k = row.key.to_string();
            let v = row.value.to_string();
            // Skip completely blank draft rows so an accidental "+ Add property" doesn't block saving.
            if k.trim().is_empty() && v.trim().is_empty() {
                continue;
            }
            out.push((k, v));
        }
    }
    out
}

struct MutationContext<'a> {
    history: &'a mut HistoryStack,
    guard: &'a mut SelfWriteGuard,
    lang: Language,
}

fn persist_board_mutation(
    path: &Path,
    before: String,
    after: String,
    desc: String,
    err_key: &str,
    ctx: MutationContext<'_>,
) -> Result<Board, String> {
    let new_board = parse_kanban(&after).map_err(|err| err.to_string())?;
    ctx.guard.record_write(&after);
    if let Err(err) = write_atomic(path, &after) {
        ctx.guard.clear();
        return Err(t_args(ctx.lang, err_key, &[("error", &err.to_string())]));
    }
    ctx.history.record(before, after, desc);
    Ok(new_board)
}

fn perform_gui_create_card(
    path: &Path,
    input: &CardEditorSaveInput,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, usize, usize, String, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;
    let dest_col = board
        .columns
        .get(input.dest_col_idx)
        .ok_or_else(|| t(lang, "gui.err.column_missing"))?;
    let prop_refs: Vec<(&str, &str)> = input
        .props
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let after = add_card_with_status(
        &before,
        &dest_col.name,
        &input.title,
        input.id.as_deref(),
        Some(input.status.clone()),
        &prop_refs,
    )
    .map_err(|err| err.to_string())?;

    let clean_title = input.title.trim();
    let desc = t_args(lang, "gui.desc.created", &[("title", clean_title)]);
    let status = t_args(lang, "gui.status.card_created", &[("title", clean_title)]);
    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc,
        "gui.err.save_card",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    let new_card_idx = new_board
        .columns
        .get(input.dest_col_idx)
        .map(|c| c.cards.len().saturating_sub(1))
        .unwrap_or(0);
    Ok((
        new_board,
        input.dest_col_idx,
        new_card_idx,
        desc_or_status(status),
        clean_title.to_string(),
    ))
}

fn desc_or_status(s: String) -> String {
    s
}

fn perform_gui_update_card(
    path: &Path,
    src_col_idx: usize,
    src_card_idx: usize,
    input: &CardEditorSaveInput,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, usize, usize, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;
    let src_card = board
        .columns
        .get(src_col_idx)
        .and_then(|c| c.cards.get(src_card_idx))
        .ok_or_else(|| t(lang, "gui.err.card_missing"))?;
    let dest_col = board
        .columns
        .get(input.dest_col_idx)
        .ok_or_else(|| t(lang, "gui.err.column_missing"))?;
    let target = src_card.id.as_deref().unwrap_or(src_card.title.as_str());
    let prop_refs: Vec<(&str, &str)> = input
        .props
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let after = update_card(
        &before,
        target,
        &dest_col.name,
        &input.title,
        input.id.as_deref(),
        input.status.clone(),
        &prop_refs,
    )
    .map_err(|err| err.to_string())?;

    let clean_title = input.title.trim();
    if after == before {
        return Ok((board, src_col_idx, src_card_idx, String::new()));
    }

    let desc = t_args(lang, "gui.desc.updated", &[("title", clean_title)]);
    let status = t_args(lang, "gui.status.card_updated", &[("title", clean_title)]);
    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc,
        "gui.err.save_card",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    let new_card_idx = if src_col_idx == input.dest_col_idx {
        src_card_idx.min(
            new_board
                .columns
                .get(input.dest_col_idx)
                .map(|c| c.cards.len().saturating_sub(1))
                .unwrap_or(0),
        )
    } else {
        new_board
            .columns
            .get(input.dest_col_idx)
            .map(|c| c.cards.len().saturating_sub(1))
            .unwrap_or(0)
    };
    Ok((new_board, input.dest_col_idx, new_card_idx, status))
}

fn perform_gui_delete_card(
    path: &Path,
    src_col_idx: usize,
    src_card_idx: usize,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;
    let card = board
        .columns
        .get(src_col_idx)
        .and_then(|c| c.cards.get(src_card_idx))
        .ok_or_else(|| t(lang, "gui.err.card_missing"))?;
    let target = card.id.as_deref().unwrap_or(card.title.as_str());
    let after = remove_card(&before, target).map_err(|err| err.to_string())?;

    let desc = t_args(lang, "gui.desc.deleted", &[("title", &card.title)]);
    let status = t_args(lang, "gui.status.card_deleted", &[("title", &card.title)]);
    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc,
        "gui.err.delete_card",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    Ok((new_board, status))
}

fn perform_gui_structure_save(
    path: &Path,
    mode: &str,
    col_index: i32,
    input: &str,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let clean = input.trim();
    let (after, desc) = match mode {
        "rename-board" => {
            let after = rename_board(&before, clean).map_err(|err| err.to_string())?;
            let desc = t_args(lang, "gui.desc.board_renamed", &[("title", clean)]);
            (after, desc)
        }
        "add-column" => {
            let after = add_column(&before, clean).map_err(|err| err.to_string())?;
            let desc = t_args(lang, "gui.desc.column_added", &[("name", clean)]);
            (after, desc)
        }
        _ => {
            let board = parse_kanban(&before).map_err(|err| err.to_string())?;
            let current_col = board
                .columns
                .get(col_index.max(0) as usize)
                .ok_or_else(|| format!("Column index {col_index} out of range"))?;
            let old_name = current_col.name.clone();
            let after = rename_column(&before, &old_name, clean).map_err(|err| err.to_string())?;
            let desc = t_args(
                lang,
                "gui.desc.column_renamed",
                &[("old", &old_name), ("new", clean)],
            );
            (after, desc)
        }
    };

    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc.clone(),
        "gui.err.structure_save",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    Ok((new_board, desc))
}

fn perform_gui_delete_column(
    path: &Path,
    col_index: i32,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;
    let col = board
        .columns
        .get(col_index.max(0) as usize)
        .ok_or_else(|| format!("Column index {col_index} out of range"))?;
    let col_name = col.name.clone();
    let after = remove_empty_column(&before, &col_name).map_err(|err| err.to_string())?;
    let desc = t_args(lang, "gui.desc.column_removed", &[("name", &col_name)]);

    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc.clone(),
        "gui.err.structure_save",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    Ok((new_board, desc))
}

fn perform_gui_reorder_column(
    path: &Path,
    col_index: i32,
    pos: ColumnReorderPosition,
    history: &mut HistoryStack,
    guard: &mut SelfWriteGuard,
    lang: Language,
) -> Result<(Board, usize, String), String> {
    let before = std::fs::read_to_string(path).map_err(|err| {
        t_args(
            lang,
            "gui.err.read_file",
            &[
                ("path", &path.display().to_string()),
                ("error", &err.to_string()),
            ],
        )
    })?;
    let board = parse_kanban(&before).map_err(|err| err.to_string())?;
    let col_idx =
        usize::try_from(col_index).map_err(|_| format!("Invalid column index {col_index}"))?;
    let col = board
        .columns
        .get(col_idx)
        .ok_or_else(|| format!("Column index {col_index} out of range"))?;
    let col_name = col.name.clone();
    let col_count = board.columns.len();
    let new_col_idx = match pos {
        ColumnReorderPosition::Left => col_idx.saturating_sub(1),
        ColumnReorderPosition::Right => (col_idx + 1).min(col_count.saturating_sub(1)),
        ColumnReorderPosition::First => 0,
        ColumnReorderPosition::Last => col_count.saturating_sub(1),
        ColumnReorderPosition::Index(i) => i.min(col_count.saturating_sub(1)),
    };

    let after = reorder_column(&before, &col_name, pos).map_err(|err| err.to_string())?;
    let desc = t_args(lang, "gui.desc.column_reordered", &[("name", &col_name)]);

    let new_board = persist_board_mutation(
        path,
        before,
        after,
        desc.clone(),
        "gui.err.structure_save",
        MutationContext {
            history,
            guard,
            lang,
        },
    )?;
    Ok((new_board, new_col_idx, desc))
}

/// Ajusta `active-col` y `active-card` en Slint tras aplicar un nuevo `Board` (p. ej. tras Undo/Redo).
fn clamp_selection_to_board(app: &AppWindow, board: &Board) {
    if board.columns.is_empty() {
        app.set_active_col(0);
        app.set_active_card(-1);
        app.invoke_clamp_board_scroll();
        return;
    }
    let col_idx = (app.get_active_col().max(0) as usize).min(board.columns.len() - 1);
    app.set_active_col(col_idx as i32);

    let card_len = board.columns[col_idx].cards.len();
    let active_card = app.get_active_card();
    if card_len == 0 {
        app.set_active_card(-1);
    } else if active_card >= card_len as i32 {
        app.set_active_card((card_len - 1) as i32);
    }
    app.invoke_clamp_board_scroll();
}

/// Registers card movement (`Alt+Arrows` / micro-buttons) and Undo/Redo (`Ctrl+Z` / `Ctrl+Y`) callbacks.
fn register_mutation_and_history_callbacks(
    app: &AppWindow,
    history_arc: &Arc<Mutex<HistoryStack>>,
    write_guard_arc: &Arc<Mutex<SelfWriteGuard>>,
) {
    let register_move = |app_weak: slint::Weak<AppWindow>,
                         history_c: Arc<Mutex<HistoryStack>>,
                         guard_c: Arc<Mutex<SelfWriteGuard>>,
                         col_delta: isize| {
        move |col_idx: i32, card_idx: i32| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let path_str = app.get_file_path();
            if path_str.is_empty() || col_idx < 0 || card_idx < 0 {
                return;
            }
            let path = PathBuf::from(path_str.as_str());
            let mut history = history_c.lock().unwrap();
            let mut guard = guard_c.lock().unwrap();
            match perform_gui_move(
                &path,
                col_idx as usize,
                card_idx as usize,
                col_delta,
                &mut history,
                &mut guard,
                current_ui_language(&app),
            ) {
                Ok(Some((board, new_col, new_card, desc))) => {
                    apply_board_to_ui(&app, &board, &path);
                    app.set_active_col(new_col as i32);
                    app.set_active_card(new_card as i32);
                    app.set_status_message(SharedString::from(desc));
                }
                Ok(None) => {}
                Err(err) => {
                    app.set_status_message(SharedString::from(err));
                }
            }
        }
    };

    app.on_move_card_left(register_move(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        -1,
    ));
    app.on_move_card_right(register_move(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        1,
    ));

    let register_reorder = |app_weak: slint::Weak<AppWindow>,
                            history_c: Arc<Mutex<HistoryStack>>,
                            guard_c: Arc<Mutex<SelfWriteGuard>>,
                            pos: ReorderPosition| {
        move |col_idx: i32, card_idx: i32| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let path_str = app.get_file_path();
            if path_str.is_empty() || col_idx < 0 || card_idx < 0 {
                return;
            }
            let path = PathBuf::from(path_str.as_str());
            let mut history = history_c.lock().unwrap();
            let mut guard = guard_c.lock().unwrap();
            match perform_gui_reorder(
                &path,
                col_idx as usize,
                card_idx as usize,
                pos,
                &mut history,
                &mut guard,
                current_ui_language(&app),
            ) {
                Ok(Some((board, new_col, new_card, desc))) => {
                    apply_board_to_ui(&app, &board, &path);
                    app.set_active_col(new_col as i32);
                    app.set_active_card(new_card as i32);
                    app.set_status_message(SharedString::from(desc));
                }
                Ok(None) => {}
                Err(err) => {
                    app.set_status_message(SharedString::from(err));
                }
            }
        }
    };

    app.on_move_card_up(register_reorder(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        ReorderPosition::Up,
    ));
    app.on_move_card_down(register_reorder(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        ReorderPosition::Down,
    ));
    app.on_move_card_top(register_reorder(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        ReorderPosition::Top,
    ));
    app.on_move_card_bottom(register_reorder(
        app.as_weak(),
        Arc::clone(history_arc),
        Arc::clone(write_guard_arc),
        ReorderPosition::Bottom,
    ));

    let app_weak_undo = app.as_weak();
    let history_undo = Arc::clone(history_arc);
    let guard_undo = Arc::clone(write_guard_arc);
    app.on_undo_requested(move || {
        let Some(app) = app_weak_undo.upgrade() else {
            return;
        };
        let path_str = app.get_file_path();
        if path_str.is_empty() {
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let mut history = history_undo.lock().unwrap();
        let mut guard = guard_undo.lock().unwrap();
        match perform_gui_undo(&path, &mut history, &mut guard, current_ui_language(&app)) {
            Ok((board, msg)) => {
                apply_board_to_ui(&app, &board, &path);
                clamp_selection_to_board(&app, &board);
                app.set_status_message(SharedString::from(msg));
            }
            Err(err) => {
                app.set_status_message(SharedString::from(err));
            }
        }
    });

    let app_weak_redo = app.as_weak();
    let history_redo = Arc::clone(history_arc);
    let guard_redo = Arc::clone(write_guard_arc);
    app.on_redo_requested(move || {
        let Some(app) = app_weak_redo.upgrade() else {
            return;
        };
        let path_str = app.get_file_path();
        if path_str.is_empty() {
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let mut history = history_redo.lock().unwrap();
        let mut guard = guard_redo.lock().unwrap();
        match perform_gui_redo(&path, &mut history, &mut guard, current_ui_language(&app)) {
            Ok((board, msg)) => {
                apply_board_to_ui(&app, &board, &path);
                clamp_selection_to_board(&app, &board);
                app.set_status_message(SharedString::from(msg));
            }
            Err(err) => {
                app.set_status_message(SharedString::from(err));
            }
        }
    });

    // Card Editor Modal callbacks (TSK-013)
    let app_weak_open_create = app.as_weak();
    app.on_open_create_card(move |col_idx| {
        let Some(app) = app_weak_open_create.upgrade() else {
            return;
        };
        let cols = app.get_columns();
        let col_count = cols.row_count();
        if col_count == 0 {
            app.set_status_message(SharedString::from(t(
                current_ui_language(&app),
                "gui.err.no_board_open",
            )));
            return;
        }
        let target_col = (col_idx.max(0) as usize).min(col_count - 1);
        let default_status = cols
            .row_data(target_col)
            .map(|c| {
                let lower = c.name.to_lowercase();
                if lower == "done" || lower.contains("hecho") || lower.contains("completad") {
                    "Done"
                } else {
                    "Todo"
                }
            })
            .unwrap_or("Todo");

        app.set_card_editor_is_edit(false);
        app.set_card_editor_col_index(target_col as i32);
        app.set_card_editor_card_index(-1);
        app.set_card_editor_title(SharedString::default());
        app.set_card_editor_id(SharedString::default());
        app.set_card_editor_status(SharedString::from(default_status));
        app.set_card_editor_props(ModelRc::new(VecModel::<PropertyDraft>::default()));
        app.set_card_editor_error(SharedString::default());
        app.set_card_editor_confirm_delete(false);
        app.set_show_card_editor_modal(true);
    });

    let app_weak_open_edit = app.as_weak();
    app.on_open_edit_card(move |col_idx, card_idx| {
        let Some(app) = app_weak_open_edit.upgrade() else {
            return;
        };
        if col_idx < 0 || card_idx < 0 {
            return;
        }
        let cols = app.get_columns();
        let Some(col) = cols.row_data(col_idx as usize) else {
            return;
        };
        let Some(card) = col.cards.row_data(card_idx as usize) else {
            return;
        };

        let mut drafts = Vec::with_capacity(card.tags.row_count());
        for i in 0..card.tags.row_count() {
            if let Some(tag) = card.tags.row_data(i) {
                drafts.push(PropertyDraft {
                    key: tag.key,
                    value: tag.value,
                });
            }
        }

        app.set_card_editor_is_edit(true);
        app.set_card_editor_col_index(col_idx);
        app.set_card_editor_card_index(card_idx);
        app.set_card_editor_title(card.title);
        app.set_card_editor_id(card.id);
        app.set_card_editor_status(card.status);
        app.set_card_editor_props(ModelRc::new(VecModel::from(drafts)));
        app.set_card_editor_error(SharedString::default());
        app.set_card_editor_confirm_delete(false);
        app.set_show_card_editor_modal(true);
    });

    let app_weak_add_prop = app.as_weak();
    app.on_card_editor_add_prop(move || {
        let Some(app) = app_weak_add_prop.upgrade() else {
            return;
        };
        let model = app.get_card_editor_props();
        let mut items = Vec::with_capacity(model.row_count() + 1);
        for i in 0..model.row_count() {
            if let Some(row) = model.row_data(i) {
                items.push(row);
            }
        }
        items.push(PropertyDraft {
            key: SharedString::default(),
            value: SharedString::default(),
        });
        app.set_card_editor_props(ModelRc::new(VecModel::from(items)));
    });

    let app_weak_rm_prop = app.as_weak();
    app.on_card_editor_remove_prop(move |idx| {
        let Some(app) = app_weak_rm_prop.upgrade() else {
            return;
        };
        if idx < 0 {
            return;
        }
        let model = app.get_card_editor_props();
        let mut items = Vec::with_capacity(model.row_count());
        for i in 0..model.row_count() {
            if i != idx as usize
                && let Some(row) = model.row_data(i)
            {
                items.push(row);
            }
        }
        app.set_card_editor_props(ModelRc::new(VecModel::from(items)));
    });

    let app_weak_key_prop = app.as_weak();
    app.on_card_editor_prop_key_changed(move |idx, val| {
        let Some(app) = app_weak_key_prop.upgrade() else {
            return;
        };
        if idx < 0 {
            return;
        }
        let model = app.get_card_editor_props();
        if let Some(mut row) = model.row_data(idx as usize) {
            row.key = val;
            model.set_row_data(idx as usize, row);
        }
    });

    let app_weak_val_prop = app.as_weak();
    app.on_card_editor_prop_value_changed(move |idx, val| {
        let Some(app) = app_weak_val_prop.upgrade() else {
            return;
        };
        if idx < 0 {
            return;
        }
        let model = app.get_card_editor_props();
        if let Some(mut row) = model.row_data(idx as usize) {
            row.value = val;
            model.set_row_data(idx as usize, row);
        }
    });

    let app_weak_auto_id = app.as_weak();
    app.on_card_editor_auto_id(move || {
        let Some(app) = app_weak_auto_id.upgrade() else {
            return;
        };
        let path_str = app.get_file_path();
        let next_id = if !path_str.is_empty()
            && let Ok(content) = std::fs::read_to_string(path_str.as_str())
            && let Ok(board) = parse_kanban(&content)
        {
            board.next_card_id()
        } else {
            let cols = app.get_columns();
            let mut board = Board::new("Board");
            for ci in 0..cols.row_count() {
                if let Some(col_data) = cols.row_data(ci) {
                    let mut col = kanban_viewer::Column::new(col_data.name.as_str());
                    for ki in 0..col_data.cards.row_count() {
                        if let Some(card_data) = col_data.cards.row_data(ki) {
                            let id = if card_data.id.trim().is_empty() {
                                None
                            } else {
                                Some(card_data.id.to_string())
                            };
                            col.add_card(Card::new(id, card_data.title.as_str(), CardStatus::Todo));
                        }
                    }
                    board.add_column(col);
                }
            }
            board.next_card_id()
        };
        app.set_card_editor_id(SharedString::from(next_id));
    });

    let app_weak_save = app.as_weak();
    let history_save = Arc::clone(history_arc);
    let guard_save = Arc::clone(write_guard_arc);
    app.on_card_editor_save(move || {
        let Some(app) = app_weak_save.upgrade() else {
            return;
        };
        let lang = current_ui_language(&app);
        let path_str = app.get_file_path();
        if path_str.is_empty() {
            app.set_card_editor_error(SharedString::from(t(lang, "gui.err.no_board_open")));
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let id_raw = app.get_card_editor_id().to_string();
        let input = CardEditorSaveInput {
            dest_col_idx: app.get_card_editor_col_index().max(0) as usize,
            title: app.get_card_editor_title().to_string(),
            id: if id_raw.trim().is_empty() {
                None
            } else {
                Some(id_raw)
            },
            status: parse_card_status_input(app.get_card_editor_status().as_str()),
            props: read_card_editor_props(&app),
        };

        let mut history = history_save.lock().unwrap();
        let mut guard = guard_save.lock().unwrap();
        let result = if app.get_card_editor_is_edit() {
            let src_col = app.get_active_col().max(0) as usize;
            let src_card = app.get_card_editor_card_index().max(0) as usize;
            perform_gui_update_card(
                &path,
                src_col,
                src_card,
                &input,
                &mut history,
                &mut guard,
                lang,
            )
        } else {
            perform_gui_create_card(&path, &input, &mut history, &mut guard, lang)
                .map(|(board, c, k, status, _)| (board, c, k, status))
        };

        match result {
            Ok((board, new_col, new_card, status)) => {
                apply_board_to_ui(&app, &board, &path);
                app.set_active_col(new_col as i32);
                app.set_active_card(new_card as i32);
                if !status.is_empty() {
                    app.set_status_message(SharedString::from(status));
                }
                app.set_card_editor_error(SharedString::default());
                app.set_show_card_editor_modal(false);
            }
            Err(err) => {
                app.set_card_editor_error(SharedString::from(err));
            }
        }
    });

    let app_weak_delete = app.as_weak();
    let history_delete = Arc::clone(history_arc);
    let guard_delete = Arc::clone(write_guard_arc);
    app.on_card_editor_delete(move || {
        let Some(app) = app_weak_delete.upgrade() else {
            return;
        };
        let lang = current_ui_language(&app);
        let path_str = app.get_file_path();
        if path_str.is_empty() || !app.get_card_editor_is_edit() {
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let src_col = app.get_active_col().max(0) as usize;
        let src_card = app.get_card_editor_card_index().max(0) as usize;
        let mut history = history_delete.lock().unwrap();
        let mut guard = guard_delete.lock().unwrap();

        match perform_gui_delete_card(&path, src_col, src_card, &mut history, &mut guard, lang) {
            Ok((board, status)) => {
                apply_board_to_ui(&app, &board, &path);
                clamp_selection_to_board(&app, &board);
                app.set_status_message(SharedString::from(status));
                app.set_card_editor_error(SharedString::default());
                app.set_card_editor_confirm_delete(false);
                app.set_show_card_editor_modal(false);
            }
            Err(err) => {
                app.set_card_editor_error(SharedString::from(err));
            }
        }
    });

    let app_weak_rename_board = app.as_weak();
    app.on_open_rename_board(move || {
        let Some(app) = app_weak_rename_board.upgrade() else {
            return;
        };
        if !app.get_has_board() || app.get_file_path().is_empty() {
            return;
        }
        app.set_structure_modal_mode(SharedString::from("rename-board"));
        app.set_structure_modal_col_index(-1);
        app.set_structure_modal_can_delete(false);
        app.set_structure_modal_input(app.get_board_title());
        app.set_structure_modal_error(SharedString::default());
        app.set_structure_modal_confirm_delete(false);
        app.set_show_structure_modal(true);
    });

    let app_weak_add_col = app.as_weak();
    app.on_open_add_column(move || {
        let Some(app) = app_weak_add_col.upgrade() else {
            return;
        };
        if !app.get_has_board() || app.get_file_path().is_empty() {
            return;
        }
        app.set_structure_modal_mode(SharedString::from("add-column"));
        app.set_structure_modal_col_index(-1);
        app.set_structure_modal_can_delete(false);
        app.set_structure_modal_input(SharedString::default());
        app.set_structure_modal_error(SharedString::default());
        app.set_structure_modal_confirm_delete(false);
        app.set_show_structure_modal(true);
    });

    let app_weak_edit_col = app.as_weak();
    app.on_open_edit_column(move |col_idx| {
        let Some(app) = app_weak_edit_col.upgrade() else {
            return;
        };
        if !app.get_has_board() || app.get_file_path().is_empty() {
            return;
        }
        let cols = app.get_columns();
        let total_cols = cols.row_count();
        let Some(col) = cols.row_data(col_idx.max(0) as usize) else {
            return;
        };
        let can_delete = total_cols > 1 && col.cards.row_count() == 0;
        app.set_structure_modal_mode(SharedString::from("edit-column"));
        app.set_structure_modal_col_index(col_idx);
        app.set_structure_modal_can_delete(can_delete);
        app.set_structure_modal_input(col.name);
        app.set_structure_modal_error(SharedString::default());
        app.set_structure_modal_confirm_delete(false);
        app.set_show_structure_modal(true);
    });

    let app_weak_struct_save = app.as_weak();
    let history_struct_save = Arc::clone(history_arc);
    let guard_struct_save = Arc::clone(write_guard_arc);
    app.on_structure_modal_save(move || {
        let Some(app) = app_weak_struct_save.upgrade() else {
            return;
        };
        let lang = current_ui_language(&app);
        let path_str = app.get_file_path();
        if path_str.is_empty() {
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let mode = app.get_structure_modal_mode().to_string();
        let col_idx = app.get_structure_modal_col_index();
        let input = app.get_structure_modal_input().to_string();
        let mut history = history_struct_save.lock().unwrap();
        let mut guard = guard_struct_save.lock().unwrap();

        match perform_gui_structure_save(
            &path,
            &mode,
            col_idx,
            &input,
            &mut history,
            &mut guard,
            lang,
        ) {
            Ok((board, status)) => {
                apply_board_to_ui(&app, &board, &path);
                if mode == "add-column" && !board.columns.is_empty() {
                    app.set_active_col((board.columns.len() - 1) as i32);
                }
                clamp_selection_to_board(&app, &board);
                app.set_status_message(SharedString::from(status));
                app.set_structure_modal_error(SharedString::default());
                app.set_show_structure_modal(false);
            }
            Err(err) => {
                app.set_structure_modal_error(SharedString::from(err));
            }
        }
    });

    let app_weak_struct_del = app.as_weak();
    let history_struct_del = Arc::clone(history_arc);
    let guard_struct_del = Arc::clone(write_guard_arc);
    app.on_structure_modal_delete_column(move || {
        let Some(app) = app_weak_struct_del.upgrade() else {
            return;
        };
        let lang = current_ui_language(&app);
        let path_str = app.get_file_path();
        if path_str.is_empty() {
            return;
        }
        let path = PathBuf::from(path_str.as_str());
        let col_idx = app.get_structure_modal_col_index();
        let mut history = history_struct_del.lock().unwrap();
        let mut guard = guard_struct_del.lock().unwrap();

        match perform_gui_delete_column(&path, col_idx, &mut history, &mut guard, lang) {
            Ok((board, status)) => {
                apply_board_to_ui(&app, &board, &path);
                clamp_selection_to_board(&app, &board);
                app.set_status_message(SharedString::from(status));
                app.set_structure_modal_error(SharedString::default());
                app.set_structure_modal_confirm_delete(false);
                app.set_show_structure_modal(false);
            }
            Err(err) => {
                app.set_structure_modal_error(SharedString::from(err));
            }
        }
    });

    register_column_move_callback(
        app,
        history_arc,
        write_guard_arc,
        ColumnReorderPosition::Left,
        |app, handler| app.on_move_column_left(handler),
    );
    register_column_move_callback(
        app,
        history_arc,
        write_guard_arc,
        ColumnReorderPosition::Right,
        |app, handler| app.on_move_column_right(handler),
    );
}

type ColumnMoveBinder = fn(&AppWindow, Box<dyn FnMut(i32)>);

fn register_column_move_callback(
    app: &AppWindow,
    history_arc: &Arc<Mutex<HistoryStack>>,
    write_guard_arc: &Arc<Mutex<SelfWriteGuard>>,
    pos: ColumnReorderPosition,
    bind: ColumnMoveBinder,
) {
    let app_weak = app.as_weak();
    let history_arc = Arc::clone(history_arc);
    let guard_arc = Arc::clone(write_guard_arc);
    bind(
        app,
        Box::new(move |col_idx: i32| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let lang = current_ui_language(&app);
            let path_str = app.get_file_path();
            if path_str.is_empty() {
                return;
            }
            let path = PathBuf::from(path_str.as_str());
            let mut history = history_arc.lock().unwrap();
            let mut guard = guard_arc.lock().unwrap();

            match perform_gui_reorder_column(&path, col_idx, pos, &mut history, &mut guard, lang) {
                Ok((board, new_col_idx, status)) => {
                    apply_board_to_ui(&app, &board, &path);
                    app.set_active_col(new_col_idx as i32);
                    clamp_selection_to_board(&app, &board);
                    app.invoke_scroll_to_column(new_col_idx as i32);
                    app.set_status_message(SharedString::from(status));
                }
                Err(err) => {
                    app.set_status_message(SharedString::from(err));
                }
            }
        }),
    );
}

/// Registers dynamic zoom callbacks (`zoom-in`, `zoom-out`, `zoom-reset`) on `AppWindow`.
fn register_zoom_callbacks(
    app: &AppWindow,
    config_arc: &Arc<Mutex<AppConfig>>,
    config_path: Option<PathBuf>,
) {
    let app_weak_zoom_in = app.as_weak();
    let config_zoom_in = Arc::clone(config_arc);
    let path_in = config_path.clone();
    app.on_zoom_in(move || {
        if let Some(app) = app_weak_zoom_in.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_zoom_in,
                path_in.as_deref(),
                AppConfig::zoom_in,
                apply_zoom_to_ui,
            );
        }
    });

    let app_weak_zoom_out = app.as_weak();
    let config_zoom_out = Arc::clone(config_arc);
    let path_out = config_path.clone();
    app.on_zoom_out(move || {
        if let Some(app) = app_weak_zoom_out.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_zoom_out,
                path_out.as_deref(),
                AppConfig::zoom_out,
                apply_zoom_to_ui,
            );
        }
    });

    let app_weak_zoom_reset = app.as_weak();
    let config_zoom_reset = Arc::clone(config_arc);
    app.on_zoom_reset(move || {
        if let Some(app) = app_weak_zoom_reset.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_zoom_reset,
                config_path.as_deref(),
                AppConfig::reset_zoom,
                apply_zoom_to_ui,
            );
        }
    });
}

/// Registra los callbacks de escala de interfaz (`ui-scale-in`, `ui-scale-out`, `ui-scale-reset`).
fn register_ui_scale_callbacks(
    app: &AppWindow,
    config_arc: &Arc<Mutex<AppConfig>>,
    config_path: Option<PathBuf>,
) {
    let app_weak_in = app.as_weak();
    let config_in = Arc::clone(config_arc);
    let path_in = config_path.clone();
    app.on_ui_scale_in(move || {
        if let Some(app) = app_weak_in.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_in,
                path_in.as_deref(),
                AppConfig::ui_scale_in,
                apply_ui_scale_to_ui,
            );
        }
    });

    let app_weak_out = app.as_weak();
    let config_out = Arc::clone(config_arc);
    let path_out = config_path.clone();
    app.on_ui_scale_out(move || {
        if let Some(app) = app_weak_out.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_out,
                path_out.as_deref(),
                AppConfig::ui_scale_out,
                apply_ui_scale_to_ui,
            );
        }
    });

    let app_weak_reset = app.as_weak();
    let config_reset = Arc::clone(config_arc);
    app.on_ui_scale_reset(move || {
        if let Some(app) = app_weak_reset.upgrade() {
            update_config_metric_and_save(
                &app,
                &config_reset,
                config_path.as_deref(),
                AppConfig::reset_ui_scale,
                apply_ui_scale_to_ui,
            );
        }
    });
}

/// Registers callbacks for selecting recent files and opening independent windows.
fn register_recent_and_window_callbacks(
    app: &AppWindow,
    watcher_holder: &Arc<Mutex<Option<RecommendedWatcher>>>,
    config_arc: &Arc<Mutex<AppConfig>>,
    history_arc: &Arc<Mutex<HistoryStack>>,
    write_guard_arc: &Arc<Mutex<SelfWriteGuard>>,
) {
    let app_weak_recent = app.as_weak();
    let watcher_holder_recent = Arc::clone(watcher_holder);
    let config_recent = Arc::clone(config_arc);
    let history_recent = Arc::clone(history_arc);
    let guard_recent = Arc::clone(write_guard_arc);

    app.on_open_recent_file(move |slint_path| {
        let path = PathBuf::from(slint_path.as_str());
        if let Some(app) = app_weak_recent.upgrade() {
            let mut cfg = config_recent.lock().unwrap();
            match open_and_watch_board(
                &app,
                path.clone(),
                &watcher_holder_recent,
                &mut cfg,
                &history_recent,
                &guard_recent,
            ) {
                Ok(()) => {
                    println!("Recent board opened: {}", path.display());
                }
                Err(err) => {
                    eprintln!("Error opening recent board '{}': {}", path.display(), err);
                    handle_open_file_failure(&app, &err);
                }
            }
        }
    });

    app.on_open_new_window(move |slint_path| {
        let path_str = slint_path.as_str();
        let target = if path_str.is_empty() {
            None
        } else {
            Some(path_str)
        };
        spawn_new_window(target);
    });
}

/// Displays a friendly status message when loading or parsing a board fails.
fn handle_open_file_failure(app: &AppWindow, err: &LoadError) {
    let lang = current_ui_language(app);
    let msg = match err {
        LoadError::Io(io_err) => t_args(
            lang,
            "gui.err.load_board",
            &[("error", &io_err.to_string())],
        ),
        LoadError::Parse(parse_err) => match parse_err {
            ParseError::NoColumnsFound => t(lang, "gui.err.parse.no_columns"),
            ParseError::EmptyContent => t(lang, "gui.err.parse.empty_content"),
            ParseError::NotAKanbanBoard => t(lang, "gui.err.parse.not_a_kanban_board"),
        },
    };
    app.set_status_message(SharedString::from(msg));
}

/// Configures a background reactive file watcher that reloads the board on changes.
fn setup_reactive_watcher(
    file_path: PathBuf,
    ui_weak: slint::Weak<AppWindow>,
    write_guard_arc: Arc<Mutex<SelfWriteGuard>>,
) -> notify::Result<RecommendedWatcher> {
    let (tx, rx) = mpsc::channel();

    let mut watcher = RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(res);
        },
        Config::default(),
    )?;

    let watch_dir = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    watcher.watch(watch_dir, RecursiveMode::NonRecursive)?;

    let target_file_name = file_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();

    let active_path = file_path.clone();

    // Hilo worker desacoplado: procesa eventos, aplica debounce y despacha al hilo de Slint
    std::thread::spawn(move || {
        let event_matches = |res: &notify::Result<notify::Event>| matches!(res, Ok(event) if event.paths.iter().any(|p| p.file_name() == Some(&target_file_name)));

        while let Ok(event_res) = rx.recv() {
            let mut matched = event_matches(&event_res);

            // Drain rapid subsequent events (150ms debounce)
            while let Ok(next_res) = rx.recv_timeout(Duration::from_millis(150)) {
                if event_matches(&next_res) {
                    matched = true;
                }
            }

            if matched {
                match std::fs::read_to_string(&active_path) {
                    Ok(disk_content) => {
                        if write_guard_arc
                            .lock()
                            .unwrap()
                            .should_ignore_content(&disk_content)
                        {
                            continue;
                        }
                        match parse_kanban(&disk_content) {
                            Ok(board) => {
                                println!(
                                    "[Hot-Reload] Tablero '{}' actualizado ({} columnas, {} tarjetas).",
                                    board.title,
                                    board.columns.len(),
                                    board.total_cards()
                                );
                                let path_clone = active_path.clone();
                                let _ = ui_weak.upgrade_in_event_loop(move |app| {
                                    apply_board_to_ui(&app, &board, &path_clone);
                                });
                            }
                            Err(err) => {
                                eprintln!("[Hot-Reload Error] {}", err);
                            }
                        }
                    }
                    Err(err) => {
                        eprintln!(
                            "[Hot-Reload Error] No se pudo leer '{}': {}",
                            active_path.display(),
                            err
                        );
                    }
                }
            }
        }
    });

    Ok(watcher)
}

/// Loads a board from disk, updates the UI, re-arms the reactive watcher,
/// and atomically updates recent history in the user configuration.
fn open_and_watch_board(
    app: &AppWindow,
    path: PathBuf,
    watcher_holder: &Arc<Mutex<Option<RecommendedWatcher>>>,
    config: &mut AppConfig,
    history_arc: &Arc<Mutex<HistoryStack>>,
    write_guard_arc: &Arc<Mutex<SelfWriteGuard>>,
) -> Result<(), LoadError> {
    let board = load_board_from_file(&path)?;

    history_arc.lock().unwrap().clear();
    write_guard_arc.lock().unwrap().clear();
    app.set_active_col(0);
    app.set_active_card(-1);

    // 1. Aplicar estado a la UI
    apply_board_to_ui(app, &board, &path);

    // 2. Re-suscribir observador reactivo
    match setup_reactive_watcher(path.clone(), app.as_weak(), Arc::clone(write_guard_arc)) {
        Ok(new_watcher) => {
            let mut lock = watcher_holder.lock().unwrap();
            *lock = Some(new_watcher); // El observador anterior se descarta por RAII y su worker termina
            println!("[Watcher] Observando reactivamente: {}", path.display());
        }
        Err(err) => {
            eprintln!(
                "[Watcher Error] No se pudo observar {}: {}",
                path.display(),
                err
            );
        }
    }

    // 3. Persist to configuration only if the file was valid
    // Uses atomic read-modify-write to preserve changes from other concurrent windows
    if let Err(err) = config.record_recent_and_save(path) {
        eprintln!("[Config Warning] Failed to persist configuration: {err}");
    }
    update_recents_in_ui(app, config);

    Ok(())
}

/// Runs the interactive Slint GUI.
fn run_gui(
    target_path: Option<PathBuf>,
    lang_override: Option<Language>,
) -> Result<(), slint::PlatformError> {
    println!("Starting kanban_viewer GUI...");

    let app = AppWindow::new()?;
    let watcher_holder: Arc<Mutex<Option<RecommendedWatcher>>> = Arc::new(Mutex::new(None));
    let history_arc: Arc<Mutex<HistoryStack>> = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc: Arc<Mutex<SelfWriteGuard>> = Arc::new(Mutex::new(SelfWriteGuard::new()));

    let mut config = AppConfig::load();
    apply_zoom_to_ui(&app, &config);
    apply_ui_scale_to_ui(&app, &config);
    retranslate_ui(&app, lang_override.unwrap_or(config.language));
    update_recents_in_ui(&app, &config);
    let mut board_loaded = false;

    // 1. If a direct path was passed via CLI, try opening it first
    if let Some(direct_path) = target_path {
        match open_and_watch_board(
            &app,
            direct_path.clone(),
            &watcher_holder,
            &mut config,
            &history_arc,
            &write_guard_arc,
        ) {
            Ok(()) => {
                println!(
                    "Tablero especificado por CLI cargado: {}",
                    direct_path.display()
                );
                board_loaded = true;
            }
            Err(err) => {
                eprintln!(
                    "No se pudo cargar el tablero indicado ({}): {}",
                    direct_path.display(),
                    err
                );
                handle_open_file_failure(&app, &err);
            }
        }
    }

    // 2. Try loading the last opened file from persisted configuration
    if !board_loaded
        && let Some(ref last_path) = config.last_opened_file.clone()
        && last_path.exists()
    {
        match open_and_watch_board(
            &app,
            last_path.clone(),
            &watcher_holder,
            &mut config,
            &history_arc,
            &write_guard_arc,
        ) {
            Ok(()) => {
                println!("Persisted board loaded: {}", last_path.display());
                board_loaded = true;
            }
            Err(err) => {
                eprintln!(
                    "Could not load previous board ({}): {}",
                    last_path.display(),
                    err
                );
            }
        }
    }

    // 3. If there was no last file or it was missing, try falling back to local BACKLOG.md if it exists
    if !board_loaded {
        let default_backlog = PathBuf::from("BACKLOG.md");
        if default_backlog.exists()
            && let Ok(()) = open_and_watch_board(
                &app,
                default_backlog,
                &watcher_holder,
                &mut config,
                &history_arc,
                &write_guard_arc,
            )
        {
            board_loaded = true;
        }
    }

    // 4. If no board is loaded yet, start explicitly in Empty State
    if !board_loaded {
        app.set_has_board(false);
        app.set_file_name(SharedString::from(""));
        app.set_file_path(SharedString::from(""));
        app.set_status_message(SharedString::from(""));
        app.set_total_cards_count(0);
    }

    let app_weak = app.as_weak();
    let watcher_holder_clone = Arc::clone(&watcher_holder);
    let config_arc = Arc::new(Mutex::new(config));
    let config_open = Arc::clone(&config_arc);
    let history_open = Arc::clone(&history_arc);
    let guard_open = Arc::clone(&write_guard_arc);

    // 5. Configure open-file callback (UI button and Ctrl+O)
    app.on_open_file_clicked(move || {
        let lang = app_weak
            .upgrade()
            .map(|a| current_ui_language(&a))
            .unwrap_or_default();
        let mut dialog = rfd::FileDialog::new()
            .set_title(t(lang, "dialog.open_title"))
            .add_filter(t(lang, "dialog.filter_markdown"), &["md", "markdown"]);

        // Initial directory priority: current board folder > CWD
        if let Some(app) = app_weak.upgrade() {
            let current_path = PathBuf::from(app.get_file_path().as_str());
            if let Some(parent) = current_path
                .parent()
                .filter(|p| p.exists() && !p.as_os_str().is_empty())
            {
                dialog = dialog.set_directory(parent);
            } else if let Ok(cwd) = std::env::current_dir() {
                dialog = dialog.set_directory(&cwd);
            }
        }

        let file = dialog.pick_file();

        if let Some(path) = file
            && let Some(app) = app_weak.upgrade()
        {
            let mut cfg = config_open.lock().unwrap();
            match open_and_watch_board(
                &app,
                path.clone(),
                &watcher_holder_clone,
                &mut cfg,
                &history_open,
                &guard_open,
            ) {
                Ok(()) => {
                    println!("Board opened successfully: {}", path.display());
                }
                Err(err) => {
                    eprintln!("Error opening board '{}': {}", path.display(), err);
                    handle_open_file_failure(&app, &err);
                }
            }
        }
    });

    // 6. Configure new-file creation callback (UI button and Ctrl+N)
    let app_weak_new = app.as_weak();
    let watcher_holder_new = Arc::clone(&watcher_holder);
    let config_new = Arc::clone(&config_arc);
    let history_new = Arc::clone(&history_arc);
    let guard_new = Arc::clone(&write_guard_arc);

    app.on_new_file_clicked(move || {
        let lang = app_weak_new
            .upgrade()
            .map(|a| current_ui_language(&a))
            .unwrap_or_default();
        let mut dialog = rfd::FileDialog::new()
            .set_title(t(lang, "dialog.new_title"))
            .add_filter(t(lang, "dialog.filter_markdown"), &["md", "markdown"])
            .set_file_name("BACKLOG.md");

        // Contextual initial directory: current board folder > CWD
        if let Some(app) = app_weak_new.upgrade() {
            let current_path = PathBuf::from(app.get_file_path().as_str());
            if let Some(parent) = current_path
                .parent()
                .filter(|p| p.exists() && !p.as_os_str().is_empty())
            {
                dialog = dialog.set_directory(parent);
            } else if let Ok(cwd) = std::env::current_dir() {
                dialog = dialog.set_directory(&cwd);
            }
        }

        let file = dialog.save_file();

        if let Some(mut path) = file
            && let Some(app) = app_weak_new.upgrade()
        {
            if path.extension().is_none() {
                path.set_extension("md");
            }

            match create_default_backlog_file(&path, None) {
                Ok(()) => {
                    println!("Board created successfully: {}", path.display());
                    let mut cfg = config_new.lock().unwrap();
                    if let Err(err) = open_and_watch_board(
                        &app,
                        path.clone(),
                        &watcher_holder_new,
                        &mut cfg,
                        &history_new,
                        &guard_new,
                    ) {
                        eprintln!(
                            "Error loading newly created board '{}': {}",
                            path.display(),
                            err
                        );
                        handle_open_file_failure(&app, &err);
                    }
                }
                Err(CreateBoardError::AlreadyExists(p)) => {
                    println!(
                        "File already exists: '{}'. Opening existing file...",
                        p.display()
                    );
                    let mut cfg = config_new.lock().unwrap();
                    if let Err(err) = open_and_watch_board(
                        &app,
                        p.clone(),
                        &watcher_holder_new,
                        &mut cfg,
                        &history_new,
                        &guard_new,
                    ) {
                        eprintln!("Error opening board '{}': {}", p.display(), err);
                        handle_open_file_failure(&app, &err);
                    } else {
                        let lang = current_ui_language(&app);
                        app.set_status_message(SharedString::from(t(
                            lang,
                            "gui.err.already_exists_opened",
                        )));
                    }
                }
                Err(err) => {
                    eprintln!("Error creating board '{}': {}", path.display(), err);
                    let lang = current_ui_language(&app);
                    app.set_status_message(SharedString::from(t_args(
                        lang,
                        "gui.err.create_board",
                        &[("error", &err.to_string())],
                    )));
                }
            }
        }
    });

    // 7. Configure recent boards and multi-window callbacks
    register_recent_and_window_callbacks(
        &app,
        &watcher_holder,
        &config_arc,
        &history_arc,
        &write_guard_arc,
    );

    // 8. Register dynamic zoom, UI scale, and language callbacks
    register_zoom_callbacks(&app, &config_arc, None);
    register_ui_scale_callbacks(&app, &config_arc, None);
    register_language_callback(&app, &config_arc, None);

    // 9. Configure card movement and Undo/Redo stack callbacks
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.run()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raw_args: Vec<String> = std::env::args().collect();
    let (lang_override, filtered_args) = match extract_lang_flag(raw_args) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    let config = AppConfig::load();
    let lang = lang_override.unwrap_or(config.language);

    let command = match parse_cli_args(filtered_args) {
        Ok(cmd) => cmd,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };

    match command {
        CliCommand::Help => {
            print_help(lang);
            Ok(())
        }
        CliCommand::Version => {
            println!("kanban_viewer {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        CliCommand::Init { path } => match create_default_backlog_file(&path, None) {
            Ok(()) => {
                println!(
                    "{}",
                    t_args(
                        lang,
                        "cli.init_ok",
                        &[("path", &path.display().to_string())]
                    )
                );
                Ok(())
            }
            Err(CreateBoardError::AlreadyExists(p)) => {
                eprintln!(
                    "{}",
                    t_args(
                        lang,
                        "cli.init_exists",
                        &[("path", &p.display().to_string())]
                    )
                );
                std::process::exit(1);
            }
            Err(err) => {
                eprintln!(
                    "{}",
                    t_args(lang, "cli.init_err", &[("error", &err.to_string())])
                );
                std::process::exit(1);
            }
        },
        CliCommand::Print { path } => {
            let target = path.unwrap_or_else(|| PathBuf::from("BACKLOG.md"));
            print_board_or_exit(&target, lang);
            Ok(())
        }
        CliCommand::Check { paths, strict } => {
            if !execute_check(&paths, strict, lang) {
                std::process::exit(1);
            }
            Ok(())
        }
        CliCommand::Recents => {
            print!(
                "{}",
                render_recents_terminal_with_lang(&config.recent_files, lang)
            );
            Ok(())
        }
        CliCommand::OpenLast { terminal } => {
            let Some(last_path) = config.latest_existing_recent() else {
                eprintln!("{}", t(lang, "cli.no_recents"));
                std::process::exit(1);
            };

            if terminal {
                print_board_or_exit(&last_path, lang);
                Ok(())
            } else {
                run_gui(Some(last_path), lang_override)?;
                Ok(())
            }
        }
        CliCommand::Add {
            path,
            column,
            title,
            id,
            props,
        } => {
            let prop_refs: Vec<(&str, &str)> = props
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            execute_mutation(&path, "cli.mutation_added", lang, |content| {
                add_card(content, &column, &title, id.as_deref(), &prop_refs)
            });
            Ok(())
        }
        CliCommand::Move {
            path,
            target,
            dest_column,
        } => {
            execute_mutation(&path, "cli.mutation_moved", lang, |content| {
                move_card(content, &target, &dest_column)
            });
            Ok(())
        }
        CliCommand::Reorder {
            path,
            target,
            position,
        } => {
            execute_mutation(&path, "cli.mutation_reordered", lang, |content| {
                reorder_card(content, &target, position)
            });
            Ok(())
        }
        CliCommand::SetProp {
            path,
            target,
            key,
            value,
        } => {
            execute_mutation(&path, "cli.mutation_prop_updated", lang, |content| {
                set_card_property(content, &target, &key, &value)
            });
            Ok(())
        }
        CliCommand::Rm { path, target } => {
            execute_mutation(&path, "cli.mutation_removed", lang, |content| {
                remove_card(content, &target)
            });
            Ok(())
        }
        CliCommand::Edit {
            path,
            target,
            title,
            dest_column,
            id,
            clear_id,
            status,
            props,
            clear_props,
        } => {
            execute_mutation(&path, "cli.mutation_edited", lang, |content| {
                apply_cli_card_edit(
                    content,
                    &target,
                    title.as_deref(),
                    dest_column.as_deref(),
                    id.as_deref(),
                    clear_id,
                    status,
                    &props,
                    clear_props,
                )
            });
            Ok(())
        }
        CliCommand::RenameBoard { path, new_title } => {
            execute_mutation(&path, "cli.mutation_board_renamed", lang, |content| {
                rename_board(content, &new_title)
            });
            Ok(())
        }
        CliCommand::AddColumn { path, name } => {
            execute_mutation(&path, "cli.mutation_col_added", lang, |content| {
                add_column(content, &name)
            });
            Ok(())
        }
        CliCommand::RenameColumn {
            path,
            current_name,
            new_name,
        } => {
            execute_mutation(&path, "cli.mutation_col_renamed", lang, |content| {
                rename_column(content, &current_name, &new_name)
            });
            Ok(())
        }
        CliCommand::RemoveColumn { path, name } => {
            execute_mutation(&path, "cli.mutation_col_removed", lang, |content| {
                remove_empty_column(content, &name)
            });
            Ok(())
        }
        CliCommand::ReorderColumn {
            path,
            name,
            position,
        } => {
            execute_mutation(&path, "cli.mutation_col_reordered", lang, |content| {
                reorder_column(content, &name, position)
            });
            Ok(())
        }
        CliCommand::Gui { target_path } => {
            run_gui(target_path, lang_override)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod gui_tests;

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn test_parse_cli_args_gui_default() {
        let args = vec!["kanban_viewer".to_string()];
        let cmd = parse_cli_args(args).expect("Debe parsear sin argumentos a GUI");
        assert_eq!(cmd, CliCommand::Gui { target_path: None });
    }

    #[test]
    fn test_parse_cli_args_direct_path() {
        let args = vec!["kanban_viewer".to_string(), "mi_tablero.md".to_string()];
        let cmd = parse_cli_args(args).expect("Debe parsear ruta directa");
        assert_eq!(
            cmd,
            CliCommand::Gui {
                target_path: Some(PathBuf::from("mi_tablero.md"))
            }
        );
    }

    #[test]
    fn test_parse_cli_args_help_and_version() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "-h".into()]).unwrap(),
            CliCommand::Help
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "--help".into()]).unwrap(),
            CliCommand::Help
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "-V".into()]).unwrap(),
            CliCommand::Version
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "--version".into()]).unwrap(),
            CliCommand::Version
        );
    }

    #[test]
    fn test_parse_cli_args_init() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "init".into()]).unwrap(),
            CliCommand::Init {
                path: PathBuf::from("BACKLOG.md")
            }
        );
        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "init".into(),
                "docs/BOARD.md".into()
            ])
            .unwrap(),
            CliCommand::Init {
                path: PathBuf::from("docs/BOARD.md")
            }
        );
    }

    #[test]
    fn test_parse_cli_args_print() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "print".into()]).unwrap(),
            CliCommand::Print { path: None }
        );
        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "--cli".into(),
                "BACKLOG.md".into()
            ])
            .unwrap(),
            CliCommand::Print {
                path: Some(PathBuf::from("BACKLOG.md"))
            }
        );
    }

    #[test]
    fn test_parse_cli_args_check_default_multi_and_strict() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "check".into()]).unwrap(),
            CliCommand::Check {
                paths: vec![PathBuf::from("BACKLOG.md")],
                strict: false
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "check".into(),
                "--strict".into(),
                "A.md".into(),
                "B.md".into(),
            ])
            .unwrap(),
            CliCommand::Check {
                paths: vec![PathBuf::from("A.md"), PathBuf::from("B.md")],
                strict: true
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "check".into(),
                "SPRINT.md".into(),
                "-s".into(),
            ])
            .unwrap(),
            CliCommand::Check {
                paths: vec![PathBuf::from("SPRINT.md")],
                strict: true
            }
        );

        let bad_flag = parse_cli_args(vec!["kanban_viewer".into(), "check".into(), "--fix".into()]);
        assert!(bad_flag.is_err());
        assert!(
            bad_flag
                .unwrap_err()
                .contains("Unrecognized option for 'check'")
        );
    }

    #[test]
    fn test_parse_cli_args_recents() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "recents".into()]).unwrap(),
            CliCommand::Recents
        );

        let extra_err = parse_cli_args(vec![
            "kanban_viewer".into(),
            "recents".into(),
            "extra".into(),
        ]);
        assert!(extra_err.is_err());
        assert!(extra_err.unwrap_err().contains("Unexpected argument"));
    }

    #[test]
    fn test_parse_cli_args_last_flag_gui_and_terminal() {
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "--last".into()]).unwrap(),
            CliCommand::OpenLast { terminal: false }
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "-l".into()]).unwrap(),
            CliCommand::OpenLast { terminal: false }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "print".into(),
                "--last".into()
            ])
            .unwrap(),
            CliCommand::OpenLast { terminal: true }
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "--cli".into(), "-l".into()]).unwrap(),
            CliCommand::OpenLast { terminal: true }
        );
        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "--last".into(),
                "--cli".into()
            ])
            .unwrap(),
            CliCommand::OpenLast { terminal: true }
        );
        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "-l".into(), "print".into()]).unwrap(),
            CliCommand::OpenLast { terminal: true }
        );

        let bad_last = parse_cli_args(vec![
            "kanban_viewer".into(),
            "--last".into(),
            "otro.md".into(),
        ]);
        assert!(bad_last.is_err());

        let bad_print_flag = parse_cli_args(vec![
            "kanban_viewer".into(),
            "print".into(),
            "--unknown".into(),
        ]);
        assert!(bad_print_flag.is_err());
    }

    #[test]
    fn test_parse_cli_args_unknown_flag() {
        let res = parse_cli_args(vec!["kanban_viewer".into(), "--unknown".into()]);
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("Unrecognized option"));
    }

    #[test]
    fn test_parse_cli_args_mutation_subcommands() {
        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "add".into(),
                "-f".into(),
                "SPRINT.md".into(),
                "Backlog".into(),
                "Nueva tarea".into(),
                "--id".into(),
                "TSK-099".into(),
                "--prop".into(),
                "Tipo=Feature".into(),
            ])
            .unwrap(),
            CliCommand::Add {
                path: PathBuf::from("SPRINT.md"),
                column: "Backlog".into(),
                title: "Nueva tarea".into(),
                id: Some("TSK-099".into()),
                props: vec![("Tipo".into(), "Feature".into())],
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "move".into(),
                "TSK-099".into(),
                "Done".into(),
            ])
            .unwrap(),
            CliCommand::Move {
                path: PathBuf::from("BACKLOG.md"),
                target: "TSK-099".into(),
                dest_column: "Done".into(),
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "reorder".into(),
                "TSK-099".into(),
                "top".into(),
            ])
            .unwrap(),
            CliCommand::Reorder {
                path: PathBuf::from("BACKLOG.md"),
                target: "TSK-099".into(),
                position: ReorderPosition::Top,
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "set-prop".into(),
                "TSK-099".into(),
                "Prioridad".into(),
                "Alta".into(),
            ])
            .unwrap(),
            CliCommand::SetProp {
                path: PathBuf::from("BACKLOG.md"),
                target: "TSK-099".into(),
                key: "Prioridad".into(),
                value: "Alta".into(),
            }
        );

        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "rm".into(), "TSK-099".into()]).unwrap(),
            CliCommand::Rm {
                path: PathBuf::from("BACKLOG.md"),
                target: "TSK-099".into(),
            }
        );
    }

    #[test]
    fn test_parse_cli_args_mutation_errors() {
        assert!(
            parse_cli_args(vec!["kanban_viewer".into(), "add".into(), "Backlog".into()]).is_err()
        );
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "add".into(),
                "Backlog".into(),
                "Titulo".into(),
                "--prop".into(),
                "sin_igual".into(),
            ])
            .is_err()
        );
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "move".into(),
                "TSK-001".into(),
                "-f".into(),
            ])
            .is_err()
        );
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "reorder".into(),
                "TSK-001".into(),
                "diagonal".into(),
            ])
            .is_err()
        );
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "set-prop".into(),
                "TSK-001".into(),
                "Clave".into(),
            ])
            .is_err()
        );
        assert!(parse_cli_args(vec!["kanban_viewer".into(), "rm".into()]).is_err());
    }

    #[test]
    fn test_extract_lang_flag_variants() {
        let (lang, rest) = extract_lang_flag(vec![
            "kanban_viewer".into(),
            "--lang".into(),
            "es".into(),
            "print".into(),
        ])
        .expect("Should parse --lang es");
        assert_eq!(lang, Some(Language::Es));
        assert_eq!(rest, vec!["kanban_viewer", "print"]);

        let (lang_eq, rest_eq) = extract_lang_flag(vec![
            "kanban_viewer".into(),
            "--lang=en".into(),
            "-h".into(),
        ])
        .expect("Should parse --lang=en");
        assert_eq!(lang_eq, Some(Language::En));
        assert_eq!(rest_eq, vec!["kanban_viewer", "-h"]);

        assert!(extract_lang_flag(vec!["kanban_viewer".into(), "--lang".into()]).is_err());
        assert!(
            extract_lang_flag(vec!["kanban_viewer".into(), "--lang".into(), "fr".into()]).is_err()
        );
    }

    #[test]
    fn test_parse_cli_args_parity_commands() {
        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "edit".into(),
                "-f".into(),
                "custom.md".into(),
                "TSK-001".into(),
                "--title".into(),
                "Updated title".into(),
                "--col".into(),
                "Done".into(),
                "--status".into(),
                "done".into(),
                "--prop".into(),
                "Priority=High".into(),
            ])
            .expect("Should parse edit command"),
            CliCommand::Edit {
                path: PathBuf::from("custom.md"),
                target: "TSK-001".into(),
                title: Some("Updated title".into()),
                dest_column: Some("Done".into()),
                id: None,
                clear_id: false,
                status: Some(CardStatus::Done),
                props: vec![("Priority".into(), "High".into())],
                clear_props: false,
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "edit".into(),
                "TSK-002".into(),
                "--clear-id".into(),
                "--clear-props".into(),
                "--status".into(),
                "in-progress".into(),
            ])
            .expect("Should parse edit clear flags"),
            CliCommand::Edit {
                path: PathBuf::from("BACKLOG.md"),
                target: "TSK-002".into(),
                title: None,
                dest_column: None,
                id: None,
                clear_id: true,
                status: Some(CardStatus::InProgress),
                props: vec![],
                clear_props: true,
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "rename-board".into(),
                "-f".into(),
                "board.md".into(),
                "New Board Title".into(),
            ])
            .expect("Should parse rename-board"),
            CliCommand::RenameBoard {
                path: PathBuf::from("board.md"),
                new_title: "New Board Title".into(),
            }
        );

        assert_eq!(
            parse_cli_args(vec!["kanban_viewer".into(), "add-col".into(), "QA".into(),])
                .expect("Should parse add-col"),
            CliCommand::AddColumn {
                path: PathBuf::from("BACKLOG.md"),
                name: "QA".into(),
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "rename-col".into(),
                "To Do".into(),
                "Backlog".into(),
            ])
            .expect("Should parse rename-col"),
            CliCommand::RenameColumn {
                path: PathBuf::from("BACKLOG.md"),
                current_name: "To Do".into(),
                new_name: "Backlog".into(),
            }
        );

        assert_eq!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "rm-col".into(),
                "Archive".into(),
            ])
            .expect("Should parse rm-col"),
            CliCommand::RemoveColumn {
                path: PathBuf::from("BACKLOG.md"),
                name: "Archive".into(),
            }
        );
    }

    #[test]
    fn test_parse_cli_args_parity_errors() {
        // Missing edit options
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "edit".into(),
                "TSK-001".into()
            ])
            .is_err()
        );
        // Conflicting --id and --clear-id
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "edit".into(),
                "TSK-001".into(),
                "--id".into(),
                "TSK-999".into(),
                "--clear-id".into(),
            ])
            .is_err()
        );
        // Invalid status
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "edit".into(),
                "TSK-001".into(),
                "--status".into(),
                "blocked".into(),
            ])
            .is_err()
        );
        // Missing positional args for structure commands
        assert!(parse_cli_args(vec!["kanban_viewer".into(), "rename-board".into()]).is_err());
        assert!(parse_cli_args(vec!["kanban_viewer".into(), "add-col".into()]).is_err());
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "rename-col".into(),
                "OnlyOne".into()
            ])
            .is_err()
        );
        assert!(
            parse_cli_args(vec![
                "kanban_viewer".into(),
                "rm-col".into(),
                "One".into(),
                "Two".into(),
            ])
            .is_err()
        );
    }

    #[test]
    fn test_apply_cli_card_edit_preserves_omitted_fields() {
        let md = "\
# Board

## Backlog
- [ ] First task <!-- id: TSK-001 -->
  - **Priority:** High
  - **Owner:** Ada

## Done
";

        // Partial edit: only update title and merge one property.
        let updated = apply_cli_card_edit(
            md,
            "TSK-001",
            Some("Renamed task"),
            None,
            None,
            false,
            None,
            &[("priority".to_string(), "Low".to_string())],
            false,
        )
        .expect("Partial edit should succeed");

        let board = parse_kanban(&updated).expect("Result should parse");
        let card = &board.columns[0].cards[0];
        assert_eq!(card.title, "Renamed task");
        assert_eq!(card.id.as_deref(), Some("TSK-001"));
        assert_eq!(card.status, CardStatus::Todo);
        assert_eq!(card.metadata.len(), 2);
        assert_eq!(card.metadata[0].value, "Low");
        assert_eq!(card.metadata[1].key, "Owner");
        assert_eq!(card.metadata[1].value, "Ada");

        // Clear ID and props while moving to Done.
        let cleared = apply_cli_card_edit(
            &updated,
            "TSK-001",
            None,
            Some("Done"),
            None,
            true,
            Some(CardStatus::Done),
            &[],
            true,
        )
        .expect("Clear edit should succeed");

        let board2 = parse_kanban(&cleared).expect("Cleared result should parse");
        assert!(board2.columns[0].cards.is_empty());
        assert_eq!(board2.columns[1].cards.len(), 1);
        let moved = &board2.columns[1].cards[0];
        assert_eq!(moved.title, "Renamed task");
        assert_eq!(moved.id, None);
        assert_eq!(moved.status, CardStatus::Done);
        assert!(moved.metadata.is_empty());
    }

    #[test]
    fn test_cli_structure_mutations_on_temp_file() {
        let initial = "# Old Board\n\n## Backlog\n- [ ] Sample\n";
        let file = tempfile::NamedTempFile::new().expect("Create temp file");
        std::fs::write(file.path(), initial).expect("Write initial board");

        mutate_file(file.path(), |c| rename_board(c, "New Board")).expect("Rename board");
        mutate_file(file.path(), |c| add_column(c, "Review")).expect("Add column");
        mutate_file(file.path(), |c| rename_column(c, "Review", "QA")).expect("Rename column");
        mutate_file(file.path(), |c| {
            reorder_column(c, "QA", ColumnReorderPosition::First)
        })
        .expect("Reorder column");

        let mid_content = std::fs::read_to_string(file.path()).expect("Read mid board");
        let mid_board = parse_kanban(&mid_content).expect("Parse mid board");
        assert_eq!(mid_board.columns[0].name, "QA");
        assert_eq!(mid_board.columns[1].name, "Backlog");

        mutate_file(file.path(), |c| remove_empty_column(c, "QA")).expect("Remove empty column");

        let final_content = std::fs::read_to_string(file.path()).expect("Read final board");
        let board = parse_kanban(&final_content).expect("Parse final board");
        assert_eq!(board.title, "New Board");
        assert_eq!(board.columns.len(), 1);
        assert_eq!(board.columns[0].name, "Backlog");
    }

    #[test]
    fn test_parse_cli_args_reorder_col() {
        assert_eq!(
            parse_cli_args([
                "kanban_viewer".into(),
                "reorder-col".into(),
                "-f".into(),
                "board.md".into(),
                "Done".into(),
                "left".into(),
            ])
            .expect("Should parse reorder-col"),
            CliCommand::ReorderColumn {
                path: PathBuf::from("board.md"),
                name: "Done".into(),
                position: ColumnReorderPosition::Left,
            }
        );

        assert!(
            parse_cli_args([
                "kanban_viewer".into(),
                "reorder-col".into(),
                "Done".into(),
                "invalid".into(),
            ])
            .is_err()
        );
    }
}
