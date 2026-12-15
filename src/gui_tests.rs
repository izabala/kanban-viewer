use super::*;
use kanban_viewer::{CardMetadata, Column};
use slint::Model;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{LogicalPosition, LogicalSize};
use tempfile::tempdir;

/// Creates an `AppWindow` with the headless backend (no event loop) and standard 1100x700 size.
fn setup_headless_app() -> AppWindow {
    i_slint_backend_testing::init_no_event_loop();
    let app = AppWindow::new().expect("Debe instanciarse AppWindow en modo headless");
    let size = LogicalSize::new(1100.0, 700.0);
    app.window().set_size(size);
    app.window().dispatch_event(WindowEvent::Resized { size });
    app
}

/// Builds a configurable synthetic board with `num_cols` columns and `cards_per_col` cards.
fn build_sample_board(num_cols: usize, cards_per_col: usize) -> Board {
    let mut board = Board::new("Headless Regression Board");

    for col_idx in 0..num_cols {
        let mut col = Column::new(format!("Columna {}", col_idx + 1));
        for card_idx in 0..cards_per_col {
            let mut card = Card::new(
                Some(format!("TSK-{:02}{:02}", col_idx + 1, card_idx + 1)),
                format!("Tarea {} en columna {}", card_idx + 1, col_idx + 1),
                match card_idx % 3 {
                    0 => CardStatus::Todo,
                    1 => CardStatus::InProgress,
                    _ => CardStatus::Done,
                },
            );
            card.metadata.push(CardMetadata {
                key: "Prioridad".to_string(),
                value: "Alta".to_string(),
            });
            col.cards.push(card);
        }
        board.add_column(col);
    }

    board
}

/// Simulates pressing and releasing a regular or special key.
fn press_key(app: &AppWindow, key: Key) {
    let text: SharedString = key.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

/// Simulates pressing a shortcut with `Control` held (e.g. `Ctrl + "+"`).
fn press_ctrl_char(app: &AppWindow, ch: &str) {
    let ctrl: SharedString = Key::Control.into();
    let key_text = SharedString::from(ch);

    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: key_text.clone(),
    });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key_text });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl });
}

/// Simulates pressing a shortcut with `Alt` held and a character (e.g. `Alt + "+"`).
fn press_alt_char(app: &AppWindow, ch: &str) {
    let alt: SharedString = Key::Alt.into();
    let key_text = SharedString::from(ch);

    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: key_text.clone(),
    });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key_text });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: alt });
}

#[test]
fn test_initial_empty_state_and_apply_board() {
    let app = setup_headless_app();

    assert!(!app.get_has_board());
    assert_eq!(app.get_total_cards_count(), 0);
    assert_eq!(app.get_zoom_percent(), 100);
    assert_eq!(app.get_ui_scale_percent(), 100);
    assert!(!app.get_show_help_modal());
    assert!(!app.get_show_settings_modal());

    let board = build_sample_board(3, 2);
    apply_board_to_ui(&app, &board, Path::new("BACKLOG.md"));

    assert!(app.get_has_board());
    assert_eq!(app.get_board_title(), "Headless Regression Board");
    assert_eq!(app.get_file_name(), "BACKLOG.md");
    assert_eq!(app.get_total_cards_count(), 6);
    assert_eq!(app.get_columns().row_count(), 3);
}

#[test]
fn test_keyboard_horizontal_navigation_and_scroll_into_view() {
    let app = setup_headless_app();
    // 5 columns of 320px (+ gaps) overflow the 1100px width
    let board = build_sample_board(5, 2);
    apply_board_to_ui(&app, &board, Path::new("TEST.md"));

    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_board_scroll_x(), 0.0);

    // Lower bound: LeftArrow on column 0 must not go below 0
    press_key(&app, Key::LeftArrow);
    assert_eq!(app.get_active_col(), 0);

    // Advance to the last column (index 4)
    for expected in 1..=4 {
        press_key(&app, Key::RightArrow);
        assert_eq!(app.get_active_col(), expected);
    }

    // Reaching columns outside the initial viewport shifts board-scroll-x left (< 0)
    assert!(
        app.get_board_scroll_x() < 0.0,
        "Se esperaba desplazamiento horizontal negativo, obtenido: {}",
        app.get_board_scroll_x()
    );

    // Upper bound: RightArrow on the last column must not exceed 4
    press_key(&app, Key::RightArrow);
    assert_eq!(app.get_active_col(), 4);

    // Returning to column 0 must restore horizontal scroll to the start (0.0)
    for _ in 0..4 {
        press_key(&app, Key::LeftArrow);
    }
    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_board_scroll_x(), 0.0);
}

#[test]
fn test_vertical_scroll_keyboard_and_mouse_wheel() {
    let app = setup_headless_app();
    // 14 cards in column 0 guarantee vertical overflow at 700px height
    let board = build_sample_board(2, 14);
    apply_board_to_ui(&app, &board, Path::new("VERTICAL.md"));

    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_active_col_scroll_y(), 0.0);

    // Scroll down vertically with DownArrow key
    press_key(&app, Key::DownArrow);
    let after_down = app.get_active_col_scroll_y();
    assert!(
        after_down > 0.0,
        "DownArrow debe incrementar active_col_scroll_y, obtenido: {after_down}"
    );

    // Scroll up vertically with UpArrow key
    press_key(&app, Key::UpArrow);
    assert!(
        app.get_active_col_scroll_y() < after_down,
        "UpArrow debe reducir active_col_scroll_y"
    );

    // Simulate mouse wheel (negative delta_y = scroll down) over column 1 area (x=500, y=300)
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(500.0, 300.0),
        delta_x: 0.0,
        delta_y: -150.0,
    });
    assert_eq!(
        app.get_active_col(),
        1,
        "La rueda sobre la columna 1 debe activarla"
    );
    assert!(
        app.get_active_col_scroll_y() > 0.0,
        "La rueda hacia abajo debe desplazar verticalmente la columna 1"
    );

    // Strong upward wheel scroll must clamp cleanly at 0.0
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(500.0, 300.0),
        delta_x: 0.0,
        delta_y: 500.0,
    });
    assert_eq!(app.get_active_col_scroll_y(), 0.0);
}

#[test]
fn test_horizontal_scrollbar_click_and_drag() {
    let app = setup_headless_app();
    let board = build_sample_board(5, 2);
    apply_board_to_ui(&app, &board, Path::new("HSCROLL.md"));

    assert_eq!(app.get_board_scroll_x(), 0.0);

    // En ventana 1100x700: barra de estado ocupa 30px inferiores (y=670..700),
    // bottom divider 1px (y=669), and the horizontal track is in board_viewport y = height - 10..height - 4 (~662).
    let track_y = 662.0;
    let start_pos = LogicalPosition::new(550.0, track_y);
    let end_pos = LogicalPosition::new(900.0, track_y);

    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: start_pos,
        button: PointerEventButton::Left,
    });
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: end_pos });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: end_pos,
        button: PointerEventButton::Left,
    });

    assert!(
        app.get_board_scroll_x() < -100.0,
        "Arrastrar el scrollbar horizontal hacia la derecha debe desplazar el tablero (< -100), obtenido: {}",
        app.get_board_scroll_x()
    );
}

#[test]
fn test_dynamic_zoom_shortcuts_and_isolated_persistence() {
    let app = setup_headless_app();
    let board = build_sample_board(4, 2);
    apply_board_to_ui(&app, &board, Path::new("ZOOM.md"));

    let dir = tempdir().expect("Debe crearse directorio temporal");
    let cfg_path = dir.path().join("config.json");
    let config_arc = Arc::new(Mutex::new(AppConfig::default()));

    apply_zoom_to_ui(&app, &config_arc.lock().unwrap());
    register_zoom_callbacks(&app, &config_arc, Some(cfg_path.clone()));

    assert_eq!(app.get_zoom_percent(), 100);
    assert!((app.get_zoom_factor() - 1.0).abs() < f32::EPSILON);

    // Ctrl + "+" -> 110%
    press_ctrl_char(&app, "+");
    assert_eq!(app.get_zoom_percent(), 110);
    assert!((app.get_zoom_factor() - 1.1).abs() < 0.001);

    let persisted = AppConfig::load_from_path(&cfg_path).expect("Debe leer config temporal");
    assert_eq!(persisted.zoom_percent, 110);

    // Ctrl + "-" dos veces -> 100% -> 90%
    press_ctrl_char(&app, "-");
    press_ctrl_char(&app, "-");
    assert_eq!(app.get_zoom_percent(), 90);

    // Ctrl + "0" -> restablece a 100%
    press_ctrl_char(&app, "0");
    assert_eq!(app.get_zoom_percent(), 100);

    // Upper bound (160%)
    for _ in 0..10 {
        press_ctrl_char(&app, "+");
    }
    assert_eq!(app.get_zoom_percent(), 160);

    // Lower bound (70%)
    for _ in 0..15 {
        press_ctrl_char(&app, "-");
    }
    assert_eq!(app.get_zoom_percent(), 70);
}

#[test]
fn test_ui_scale_shortcuts_settings_modal_and_zoom_independence() {
    let app = setup_headless_app();
    let board = build_sample_board(3, 12);
    apply_board_to_ui(&app, &board, Path::new("UISCALE.md"));

    let dir = tempdir().expect("Debe crearse directorio temporal");
    let cfg_path = dir.path().join("config.json");
    let config_arc = Arc::new(Mutex::new(AppConfig::default()));

    {
        let cfg = config_arc.lock().unwrap();
        apply_zoom_to_ui(&app, &cfg);
        apply_ui_scale_to_ui(&app, &cfg);
    }
    register_zoom_callbacks(&app, &config_arc, Some(cfg_path.clone()));
    register_ui_scale_callbacks(&app, &config_arc, Some(cfg_path.clone()));

    assert_eq!(app.get_ui_scale_percent(), 100);
    assert!((app.get_ui_scale_factor() - 1.0).abs() < f32::EPSILON);
    assert!((app.global::<UiMetrics>().get_scale() - 1.0).abs() < f32::EPSILON);
    assert!(!app.get_show_settings_modal());

    // Ctrl + , opens SettingsModal and isolates board navigation
    press_ctrl_char(&app, ",");
    assert!(app.get_show_settings_modal());

    press_key(&app, Key::RightArrow);
    press_key(&app, Key::DownArrow);
    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_active_col_scroll_y(), 0.0);

    // Ctrl + Alt + "+" scales UI to 110% without touching board zoom (100%)
    press_alt_char(&app, "+");
    assert_eq!(app.get_ui_scale_percent(), 110);
    assert!((app.get_ui_scale_factor() - 1.1).abs() < 0.001);
    assert!((app.global::<UiMetrics>().get_scale() - 1.1).abs() < 0.001);
    assert_eq!(app.get_zoom_percent(), 100);

    let persisted = AppConfig::load_from_path(&cfg_path).expect("Debe leer config temporal");
    assert_eq!(persisted.ui_scale_percent, 110);
    assert_eq!(persisted.zoom_percent, 100);

    // Escape cierra SettingsModal
    press_key(&app, Key::Escape);
    assert!(!app.get_show_settings_modal());

    // Ctrl + "+" modifies board zoom without altering ui_scale_percent
    press_ctrl_char(&app, "+");
    assert_eq!(app.get_zoom_percent(), 110);
    assert_eq!(app.get_ui_scale_percent(), 110);

    // UI Scale bounds (80%..=150%) and reset
    for _ in 0..10 {
        press_alt_char(&app, "+");
    }
    assert_eq!(app.get_ui_scale_percent(), 150);

    for _ in 0..15 {
        press_alt_char(&app, "-");
    }
    assert_eq!(app.get_ui_scale_percent(), 80);

    press_alt_char(&app, "0");
    assert_eq!(app.get_ui_scale_percent(), 100);
    assert!((app.global::<UiMetrics>().get_scale() - 1.0).abs() < f32::EPSILON);

    // Segundo toggle Ctrl + , abre y cierra
    press_ctrl_char(&app, ",");
    assert!(app.get_show_settings_modal());
    press_ctrl_char(&app, ",");
    assert!(!app.get_show_settings_modal());
}

#[test]
fn test_help_modal_f1_keyboard_isolation_and_escape() {
    let app = setup_headless_app();
    let board = build_sample_board(3, 12);
    apply_board_to_ui(&app, &board, Path::new("MODAL.md"));

    let dir = tempdir().expect("Debe crearse directorio temporal");
    let cfg_path = dir.path().join("config.json");
    let config_arc = Arc::new(Mutex::new(AppConfig::default()));
    apply_zoom_to_ui(&app, &config_arc.lock().unwrap());
    register_zoom_callbacks(&app, &config_arc, Some(cfg_path));

    assert!(!app.get_show_help_modal());
    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_active_col_scroll_y(), 0.0);

    // Open modal with F1
    press_key(&app, Key::F1);
    assert!(app.get_show_help_modal());

    // While modal is open, arrow keys and zoom must remain blocked
    press_key(&app, Key::RightArrow);
    press_key(&app, Key::DownArrow);
    press_ctrl_char(&app, "+");

    assert_eq!(
        app.get_active_col(),
        0,
        "RightArrow no debe cambiar de columna con el modal F1 abierto"
    );
    assert_eq!(
        app.get_active_col_scroll_y(),
        0.0,
        "DownArrow no debe hacer scroll con el modal F1 abierto"
    );
    assert_eq!(
        app.get_zoom_percent(),
        100,
        "Ctrl++ no debe cambiar zoom con el modal F1 abierto"
    );

    // Close with Escape
    press_key(&app, Key::Escape);
    assert!(!app.get_show_help_modal());

    // Closing the modal restores normal keyboard navigation on the board
    press_key(&app, Key::RightArrow);
    assert_eq!(app.get_active_col(), 1);

    // F1 also works as an open/close toggle
    press_key(&app, Key::F1);
    assert!(app.get_show_help_modal());
    press_key(&app, Key::F1);
    assert!(!app.get_show_help_modal());
}

#[test]
fn test_keyboard_shortcut_ctrl_n_and_ctrl_o() {
    let app = setup_headless_app();
    let new_called = Arc::new(Mutex::new(false));
    let open_called = Arc::new(Mutex::new(false));

    let new_clone = Arc::clone(&new_called);
    app.on_new_file_clicked(move || {
        *new_clone.lock().unwrap() = true;
    });

    let open_clone = Arc::clone(&open_called);
    app.on_open_file_clicked(move || {
        *open_clone.lock().unwrap() = true;
    });

    assert!(!*new_called.lock().unwrap());
    assert!(!*open_called.lock().unwrap());

    press_ctrl_char(&app, "n");
    assert!(
        *new_called.lock().unwrap(),
        "Ctrl+N debe disparar el callback on_new_file_clicked"
    );

    press_ctrl_char(&app, "o");
    assert!(
        *open_called.lock().unwrap(),
        "Ctrl+O debe disparar el callback on_open_file_clicked"
    );
}

#[test]
fn test_recents_modal_ctrl_r_and_shortcuts() {
    let app = setup_headless_app();

    // Initial state: modal closed and empty list
    assert!(!app.get_show_recents_modal());
    assert_eq!(app.get_recent_items().row_count(), 0);

    // Populate recents with two real files in a temp directory to pass the exists() filter
    let dir = tempdir().expect("Debe crearse directorio temporal");
    let file1 = dir.path().join("tablero_1.md");
    let file2 = dir.path().join("tablero_2.md");
    std::fs::write(&file1, "# Tablero 1\n").expect("Escribir file1");
    std::fs::write(&file2, "# Tablero 2\n").expect("Escribir file2");

    let mut config = AppConfig::default();
    config.add_recent(file1);
    config.add_recent(file2);
    update_recents_in_ui(&app, &config);

    assert_eq!(app.get_recent_items().row_count(), 2);
    let first = app.get_recent_items().row_data(0).unwrap();
    assert_eq!(first.name.as_str(), "tablero_2.md");

    // Toggle with Ctrl+R to open the modal
    press_ctrl_char(&app, "r");
    assert!(
        app.get_show_recents_modal(),
        "Ctrl+R debe abrir el modal de recientes"
    );

    // Escape debe cerrar el modal
    press_key(&app, Key::Escape);
    assert!(
        !app.get_show_recents_modal(),
        "Escape debe cerrar el modal de recientes"
    );

    // Toggle again with Ctrl+R: open and close
    press_ctrl_char(&app, "r");
    assert!(app.get_show_recents_modal());
    press_ctrl_char(&app, "r");
    assert!(
        !app.get_show_recents_modal(),
        "Segundo Ctrl+R debe cerrar el modal de recientes"
    );
}

#[test]
fn test_recent_file_and_new_window_callbacks() {
    let app = setup_headless_app();
    let recent_opened = Arc::new(Mutex::new(String::new()));
    let window_opened = Arc::new(Mutex::new(String::new()));

    let r_clone = Arc::clone(&recent_opened);
    app.on_open_recent_file(move |path| {
        *r_clone.lock().unwrap() = path.to_string();
    });

    let w_clone = Arc::clone(&window_opened);
    app.on_open_new_window(move |path| {
        *w_clone.lock().unwrap() = path.to_string();
    });

    app.invoke_open_recent_file(SharedString::from("proyecto/BACKLOG.md"));
    assert_eq!(*recent_opened.lock().unwrap(), "proyecto/BACKLOG.md");

    app.invoke_open_new_window(SharedString::from("otro/BACKLOG.md"));
    assert_eq!(*window_opened.lock().unwrap(), "otro/BACKLOG.md");
}

/// Simulates pressing a shortcut with `Alt` held (e.g. `Alt + RightArrow`).
fn press_alt_key(app: &AppWindow, key: Key) {
    let alt: SharedString = Key::Alt.into();
    let key_text: SharedString = key.into();

    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: key_text.clone(),
    });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key_text });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: alt });
}

#[test]
fn test_gui_move_reorder_undo_redo_and_self_write_guard() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Debe crearse directorio temporal");
    let board_path = dir.path().join("BACKLOG.md");
    let initial_md = "\
# Sprint Board
## Backlog
- [ ] Primera tarea <!-- id: TSK-001 -->
- [ ] Segunda tarea <!-- id: TSK-002 -->
## In Progress
## Done
";
    std::fs::write(&board_path, initial_md).expect("Escribir tablero temporal");

    let board = load_board_from_file(&board_path).expect("Debe cargar tablero");
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Select first card in Backlog
    app.set_active_col(0);
    app.set_active_card(0);

    // Alt + RightArrow mueve TSK-001 a In Progress y mantiene el foco en ella
    press_alt_key(&app, Key::RightArrow);
    assert_eq!(app.get_active_col(), 1);
    assert_eq!(app.get_active_card(), 0);
    assert_eq!(app.get_columns().row_data(0).unwrap().cards.row_count(), 1);
    assert_eq!(app.get_columns().row_data(1).unwrap().cards.row_count(), 1);

    let disk_after_move = std::fs::read_to_string(&board_path).unwrap();
    assert!(
        write_guard_arc
            .lock()
            .unwrap()
            .should_ignore_content(&disk_after_move),
        "SelfWriteGuard debe suprimir la recarga redundante de la escritura propia"
    );

    // Select TSK-002 (now index 0 in Backlog) and move it to In Progress as well
    app.set_active_col(0);
    app.set_active_card(0);
    press_alt_key(&app, Key::RightArrow);
    assert_eq!(app.get_active_col(), 1);
    assert_eq!(app.get_active_card(), 1);
    assert_eq!(app.get_columns().row_data(1).unwrap().cards.row_count(), 2);

    // Alt + UpArrow moves TSK-002 up to index 0 inside In Progress
    press_alt_key(&app, Key::UpArrow);
    assert_eq!(app.get_active_card(), 0);
    let first_in_progress = app
        .get_columns()
        .row_data(1)
        .unwrap()
        .cards
        .row_data(0)
        .unwrap();
    assert_eq!(first_in_progress.id.as_str(), "TSK-002");

    // Ctrl + Z deshace el reordenamiento
    press_ctrl_char(&app, "z");
    let first_after_undo = app
        .get_columns()
        .row_data(1)
        .unwrap()
        .cards
        .row_data(0)
        .unwrap();
    assert_eq!(first_after_undo.id.as_str(), "TSK-001");

    // Ctrl + Y rehace el reordenamiento
    press_ctrl_char(&app, "y");
    let first_after_redo = app
        .get_columns()
        .row_data(1)
        .unwrap()
        .cards
        .row_data(0)
        .unwrap();
    assert_eq!(first_after_redo.id.as_str(), "TSK-002");
}

#[test]
fn test_gui_undo_aborts_safely_on_external_modification() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Debe crearse directorio temporal");
    let board_path = dir.path().join("BACKLOG.md");
    let initial_md = "\
# Sprint Board
## Backlog
- [ ] Unica tarea <!-- id: TSK-010 -->
## In Progress
";
    std::fs::write(&board_path, initial_md).expect("Escribir tablero temporal");

    let board = load_board_from_file(&board_path).expect("Debe cargar tablero");
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.set_active_col(0);
    app.set_active_card(0);
    press_alt_key(&app, Key::RightArrow);

    // Simulate external edit in Zed
    let zed_edit = "\
# Sprint Board
## Backlog
## In Progress
- [ ] Unica tarea editada en Zed <!-- id: TSK-010 -->
";
    std::fs::write(&board_path, zed_edit).expect("Simulate external edit");

    // Ctrl+Z must abort safely without overwriting the external edit
    press_ctrl_char(&app, "z");
    let current_disk = std::fs::read_to_string(&board_path).unwrap();
    assert_eq!(current_disk, zed_edit);
    assert!(
        app.get_status_message()
            .as_str()
            .contains("changed externally"),
        "Must report the conflict in the status bar: {}",
        app.get_status_message()
    );
}

#[test]
fn test_gui_language_switch_and_persistence() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let config_path = dir.path().join("config.json");

    let config_arc = Arc::new(Mutex::new(AppConfig::default()));
    register_language_callback(&app, &config_arc, Some(config_path.clone()));
    retranslate_ui(&app, Language::En);

    assert_eq!(app.global::<I18n>().get_current_language().as_str(), "en");
    assert_eq!(
        app.global::<I18n>().get_settings_title().as_str(),
        t(Language::En, "settings.title")
    );

    // Switch to Spanish via Slint callback
    app.invoke_set_language(SharedString::from("es"));
    assert_eq!(app.global::<I18n>().get_current_language().as_str(), "es");
    assert_eq!(
        app.global::<I18n>().get_settings_title().as_str(),
        t(Language::Es, "settings.title")
    );

    // Verify persistence on disk
    let persisted = AppConfig::load_from_path(&config_path).expect("Load persisted config");
    assert_eq!(persisted.language, Language::Es);

    // Switch back to English
    app.invoke_set_language(SharedString::from("en"));
    assert_eq!(app.global::<I18n>().get_current_language().as_str(), "en");
    let persisted_en = AppConfig::load_from_path(&config_path).expect("Load persisted config");
    assert_eq!(persisted_en.language, Language::En);
}

#[test]
fn test_gui_card_editor_create_with_props_and_undo_redo() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.invoke_open_create_card(0);
    assert!(app.get_show_card_editor_modal());
    assert!(!app.get_card_editor_is_edit());

    app.set_card_editor_title(SharedString::from("Created via modal"));
    app.invoke_card_editor_auto_id();
    assert_eq!(app.get_card_editor_id().as_str(), "TSK-002");
    app.set_card_editor_id(SharedString::from("TSK-010"));
    app.set_card_editor_status(SharedString::from("InProgress"));
    app.invoke_card_editor_add_prop();
    app.invoke_card_editor_prop_key_changed(0, SharedString::from("Priority"));
    app.invoke_card_editor_prop_value_changed(0, SharedString::from("High"));
    app.invoke_card_editor_save();

    assert!(!app.get_show_card_editor_modal());
    let after_create = std::fs::read_to_string(&board_path).unwrap();
    assert!(after_create.contains("- [/] Created via modal <!-- id: TSK-010 -->"));
    assert!(after_create.contains("  - **Priority:** High"));
    assert!(
        write_guard_arc
            .lock()
            .unwrap()
            .should_ignore_content(&after_create)
    );

    // Undo and Redo in one step
    press_ctrl_char(&app, "z");
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), initial);

    press_ctrl_char(&app, "y");
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), after_create);
}

#[test]
fn test_gui_card_editor_edit_preload_and_update() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Original <!-- id: TSK-001 -->\n  - **Owner:** Ivan\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.set_active_col(0);
    app.set_active_card(0);
    app.invoke_open_edit_card(0, 0);

    assert!(app.get_show_card_editor_modal());
    assert!(app.get_card_editor_is_edit());
    assert_eq!(app.get_card_editor_title().as_str(), "Original");
    assert_eq!(app.get_card_editor_id().as_str(), "TSK-001");
    assert_eq!(app.get_card_editor_props().row_count(), 1);

    app.set_card_editor_title(SharedString::from("Updated Title"));
    app.set_card_editor_col_index(1);
    app.set_card_editor_status(SharedString::from("Done"));
    app.invoke_card_editor_prop_value_changed(0, SharedString::from("Team"));
    app.invoke_card_editor_save();

    assert!(!app.get_show_card_editor_modal());
    let after_edit = std::fs::read_to_string(&board_path).unwrap();
    assert!(
        after_edit
            .contains("## Done\n- [x] Updated Title <!-- id: TSK-001 -->\n  - **Owner:** Team")
    );
}

#[test]
fn test_gui_card_editor_validation_keeps_modal_open() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.invoke_open_create_card(0);
    app.set_card_editor_title(SharedString::from("   "));
    app.invoke_card_editor_save();
    assert!(app.get_show_card_editor_modal());
    assert!(!app.get_card_editor_error().is_empty());

    app.set_card_editor_title(SharedString::from("Valid Title"));
    app.set_card_editor_id(SharedString::from("TSK-001"));
    app.invoke_card_editor_save();
    assert!(app.get_show_card_editor_modal());
    assert!(app.get_card_editor_error().as_str().contains("TSK-001"));

    // Escape closes the modal without mutating disk
    press_key(&app, slint::platform::Key::Escape);
    assert!(!app.get_show_card_editor_modal());
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), initial);
}

#[test]
fn test_gui_card_editor_delete_card() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "---\nkanban-plugin: basic\n---\n\n# Test Board\n\n## Backlog\n- [ ] To Delete <!-- id: TSK-001 -->\n  - **Tag:** Temp\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.set_active_col(0);
    app.set_active_card(0);
    app.invoke_open_edit_card(0, 0);
    app.invoke_card_editor_delete();

    assert!(!app.get_show_card_editor_modal());
    let after_del = std::fs::read_to_string(&board_path).unwrap();
    assert!(!after_del.contains("TSK-001"));

    press_ctrl_char(&app, "z");
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), initial);
}

#[test]
fn test_gui_structure_rename_board_and_undo_redo() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Original Board\n\n## Backlog\n- [ ] Task 1\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.invoke_open_rename_board();
    assert!(app.get_show_structure_modal());
    assert_eq!(app.get_structure_modal_mode().as_str(), "rename-board");
    assert_eq!(app.get_structure_modal_input().as_str(), "Original Board");

    app.set_structure_modal_input(SharedString::from("Renamed Roadmap"));
    app.invoke_structure_modal_save();

    assert!(!app.get_show_structure_modal());
    assert_eq!(app.get_board_title().as_str(), "Renamed Roadmap");
    assert!(
        std::fs::read_to_string(&board_path)
            .unwrap()
            .contains("# Renamed Roadmap")
    );

    press_ctrl_char(&app, "z");
    assert_eq!(app.get_board_title().as_str(), "Original Board");
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), initial);

    press_ctrl_char(&app, "y");
    assert_eq!(app.get_board_title().as_str(), "Renamed Roadmap");
}

#[test]
fn test_gui_structure_add_rename_and_delete_empty_column() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "---\nkanban-plugin: basic\n---\n\n# Board\n\n## Backlog\n- [ ] Task 1\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.invoke_open_add_column();
    assert!(app.get_show_structure_modal());
    app.set_structure_modal_input(SharedString::from("Review"));
    app.invoke_structure_modal_save();

    assert!(!app.get_show_structure_modal());
    assert_eq!(app.get_columns().row_count(), 2);
    assert!(
        std::fs::read_to_string(&board_path)
            .unwrap()
            .contains("## Review")
    );

    app.invoke_open_edit_column(1);
    assert!(app.get_show_structure_modal());
    assert!(app.get_structure_modal_can_delete());
    app.set_structure_modal_input(SharedString::from("QA"));
    app.invoke_structure_modal_save();

    assert!(!app.get_show_structure_modal());
    let after_rename = std::fs::read_to_string(&board_path).unwrap();
    assert!(after_rename.contains("## QA"));
    assert!(!after_rename.contains("## Review"));

    app.invoke_open_edit_column(1);
    assert!(app.get_structure_modal_can_delete());
    app.invoke_structure_modal_delete_column();

    assert!(!app.get_show_structure_modal());
    assert_eq!(app.get_columns().row_count(), 1);
    assert_eq!(app.get_board_scroll_x(), 0.0);
    assert!(
        !std::fs::read_to_string(&board_path)
            .unwrap()
            .contains("## QA")
    );

    press_ctrl_char(&app, "z");
    assert_eq!(app.get_columns().row_count(), 2);
    assert!(
        std::fs::read_to_string(&board_path)
            .unwrap()
            .contains("## QA")
    );
}

#[test]
fn test_gui_structure_validation_and_non_empty_column_guard() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Board\n\n## Backlog\n- [ ] Task 1\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Duplicate column name keeps modal open with inline error
    app.invoke_open_add_column();
    app.set_structure_modal_input(SharedString::from("backlog"));
    app.invoke_structure_modal_save();
    assert!(app.get_show_structure_modal());
    assert!(!app.get_structure_modal_error().is_empty());

    press_key(&app, slint::platform::Key::Escape);
    assert!(!app.get_show_structure_modal());

    // Non-empty column disables delete button and rejects deletion
    app.invoke_open_edit_column(0);
    assert!(!app.get_structure_modal_can_delete());
    app.invoke_structure_modal_delete_column();
    assert!(app.get_show_structure_modal());
    assert!(!app.get_structure_modal_error().is_empty());
    assert_eq!(std::fs::read_to_string(&board_path).unwrap(), initial);
}

#[test]
fn test_vertical_scroll_multiline_cards_reaches_bottom() {
    let app = setup_headless_app();
    let long_why = "Allow users to inspect and edit every detail of long backlog cards without clipping or requiring manual window resizing across different UI scales.";
    let long_what = "Implement deterministic layout measurement for multiline card properties, verify scrollbar bounds, and ensure keyboard and wheel scrolling reach the bottom of the last card.";
    let markdown = format!(
        "# Board\n\n## Backlog\n\
        - [ ] TSK-001: First card with long multiline metadata\n  - **Why:** {long_why}\n  - **What:** {long_what}\n\
        - [ ] TSK-002: Second card with long multiline metadata\n  - **Why:** {long_why}\n  - **What:** {long_what}\n\
        - [ ] TSK-003: Third card with long multiline metadata\n  - **Why:** {long_why}\n  - **What:** {long_what}\n\
        - [ ] TSK-004: Fourth card with long multiline metadata\n  - **Why:** {long_why}\n  - **What:** {long_what}\n"
    );
    let board = parse_kanban(&markdown).expect("Failed to parse markdown");
    apply_board_to_ui(&app, &board, Path::new("MULTILINE_SCROLL.md"));

    assert_eq!(app.get_active_col(), 0);
    assert_eq!(app.get_active_col_scroll_y(), 0.0);

    // Scroll strongly downward on column 0 (x=150, y=300)
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(150.0, 300.0),
        delta_x: 0.0,
        delta_y: -5000.0,
    });

    let max_scroll = app.get_active_col_scroll_y();
    assert!(
        max_scroll > 250.0,
        "Vertical scroll must account for multiline card metadata height (> 250px, was 0px before fix), got: {max_scroll}"
    );
}

/// Simulates typing text character by character into the currently focused `TextInput`.
fn type_text(app: &AppWindow, text: &str) {
    for ch in text.chars() {
        let s = SharedString::from(ch.to_string());
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: s });
    }
}

/// Simulates pressing `Shift+Tab` by sending `Key::Shift` + `Key::Tab`.
fn press_shift_tab(app: &AppWindow) {
    let shift: SharedString = Key::Shift.into();
    let tab: SharedString = Key::Tab.into();
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: tab.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: tab });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
}

/// Simulates pressing `Ctrl+Enter` (`Key::Control` + `Key::Return`).
fn press_ctrl_return(app: &AppWindow) {
    let ctrl: SharedString = Key::Control.into();
    let ret: SharedString = Key::Return.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ret.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ret });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl });
}

#[test]
fn test_gui_card_editor_keyboard_focus_tab_and_ctrl_enter() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Open Create Card modal: title field must receive initial focus automatically
    app.invoke_open_create_card(0);
    assert!(app.get_show_card_editor_modal());

    type_text(&app, "Task");
    assert_eq!(app.get_card_editor_title().as_str(), "Task");

    // Tab moves focus to ID field
    press_key(&app, Key::Tab);
    type_text(&app, "TSK-099");
    assert_eq!(app.get_card_editor_id().as_str(), "TSK-099");

    // Add two dynamic property rows and navigate across them with Tab
    app.invoke_card_editor_add_prop();
    app.invoke_card_editor_add_prop();

    press_key(&app, Key::Tab);
    type_text(&app, "Owner");
    press_key(&app, Key::Tab);
    type_text(&app, "Ivan");

    press_key(&app, Key::Tab);
    type_text(&app, "Priority");
    press_key(&app, Key::Tab);
    type_text(&app, "High");

    let props = app.get_card_editor_props();
    assert_eq!(props.row_data(0).unwrap().key.as_str(), "Owner");
    assert_eq!(props.row_data(0).unwrap().value.as_str(), "Ivan");
    assert_eq!(props.row_data(1).unwrap().key.as_str(), "Priority");
    assert_eq!(props.row_data(1).unwrap().value.as_str(), "High");

    // Tab from last property value wraps around to Title
    press_key(&app, Key::Tab);
    type_text(&app, "!");
    assert_eq!(app.get_card_editor_title().as_str(), "Task!");

    // Shift+Tab wraps backwards to last property value, then its key
    press_shift_tab(&app);
    type_text(&app, "!");
    press_shift_tab(&app);
    type_text(&app, "!");
    let props_after = app.get_card_editor_props();
    assert_eq!(props_after.row_data(1).unwrap().value.as_str(), "High!");
    assert_eq!(props_after.row_data(1).unwrap().key.as_str(), "Priority!");

    // Ctrl+Enter saves and closes the modal, returning focus to board
    press_ctrl_return(&app);
    assert!(!app.get_show_card_editor_modal());

    let saved = std::fs::read_to_string(&board_path).unwrap();
    assert!(saved.contains("- [ ] Task! <!-- id: TSK-099 -->"));
    assert!(saved.contains("  - **Owner:** Ivan"));
    assert!(saved.contains("  - **Priority!:** High!"));

    assert_eq!(app.get_active_col(), 0);
    press_key(&app, Key::RightArrow);
    assert_eq!(app.get_active_col(), 1);
}

#[test]
fn test_gui_structure_modal_initial_focus_tab_trap_and_ctrl_enter() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Open Add Column modal: input must receive initial focus
    app.invoke_open_add_column();
    assert!(app.get_show_structure_modal());

    type_text(&app, "Review");
    assert_eq!(app.get_structure_modal_input().as_str(), "Review");

    // Tab and Shift+Tab keep focus trapped inside the modal input
    press_key(&app, Key::Tab);
    type_text(&app, " QA");
    assert_eq!(app.get_structure_modal_input().as_str(), "Review QA");

    // Ctrl+Enter saves and closes modal, returning focus to the board
    press_ctrl_return(&app);
    assert!(!app.get_show_structure_modal());

    let saved = std::fs::read_to_string(&board_path).unwrap();
    assert!(saved.contains("## Review QA"));

    assert_eq!(app.get_active_col(), 2);
    press_key(&app, Key::LeftArrow);
    assert_eq!(app.get_active_col(), 1);
}

#[test]
fn test_gui_card_editor_click_add_prop_preserves_focus_and_tab() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "# Test Board\n\n## Backlog\n- [ ] Existing <!-- id: TSK-001 -->\n\n## Done\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    app.invoke_open_create_card(0);
    assert!(app.get_show_card_editor_modal());

    type_text(&app, "With Clicked Prop");
    press_key(&app, Key::Tab);
    type_text(&app, "TSK-050");

    // Simulate real pointer click on the Add Property button using its actual layout geometry
    let add_prop_btn = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "CardEditorModal::add_prop_btn",
    )
    .next()
    .expect("Add Property button should exist in CardEditorModal");
    let btn_pos = add_prop_btn.absolute_position();
    let btn_size = add_prop_btn.size();
    let click_pos = LogicalPosition::new(
        btn_pos.x + btn_size.width / 2.0,
        btn_pos.y + btn_size.height / 2.0,
    );
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: click_pos,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: click_pos,
        button: PointerEventButton::Left,
    });

    assert_eq!(app.get_card_editor_props().row_count(), 1);

    // Focus must move into the newly added property key field, and Tab/Shift+Tab must keep working
    type_text(&app, "Env");
    press_key(&app, Key::Tab);
    type_text(&app, "Prod");
    press_shift_tab(&app);
    type_text(&app, "2");

    let props = app.get_card_editor_props();
    assert_eq!(props.row_data(0).unwrap().key.as_str(), "Env2");
    assert_eq!(props.row_data(0).unwrap().value.as_str(), "Prod");

    press_ctrl_return(&app);
    assert!(!app.get_show_card_editor_modal());

    let saved = std::fs::read_to_string(&board_path).unwrap();
    assert!(saved.contains("- [ ] With Clicked Prop <!-- id: TSK-050 -->"));
    assert!(saved.contains("  - **Env2:** Prod"));
}

#[test]
fn test_gui_column_reorder_left_right_and_undo_redo() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "---\nkanban-plugin: basic\n---\n\n# Board\n\n## Backlog\n- [ ] Task 1\n\n## Review\n- [/] Task 2\n\n## Done\n- [x] Task 3\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Move "Review" (index 1) left -> index 0
    app.invoke_move_column_left(1);
    assert_eq!(app.get_active_col(), 0);
    let cols = app.get_columns();
    assert_eq!(cols.row_data(0).unwrap().name.as_str(), "Review");
    assert_eq!(cols.row_data(1).unwrap().name.as_str(), "Backlog");
    assert_eq!(cols.row_data(2).unwrap().name.as_str(), "Done");

    // Move "Review" (now index 0) right -> index 1
    app.invoke_move_column_right(0);
    assert_eq!(app.get_active_col(), 1);
    let cols = app.get_columns();
    assert_eq!(cols.row_data(0).unwrap().name.as_str(), "Backlog");
    assert_eq!(cols.row_data(1).unwrap().name.as_str(), "Review");

    // Undo restores "Review" at index 0
    press_ctrl_char(&app, "z");
    let cols = app.get_columns();
    assert_eq!(cols.row_data(0).unwrap().name.as_str(), "Review");
    assert_eq!(cols.row_data(1).unwrap().name.as_str(), "Backlog");

    // Redo moves "Review" back to index 1
    press_ctrl_char(&app, "y");
    let cols = app.get_columns();
    assert_eq!(cols.row_data(0).unwrap().name.as_str(), "Backlog");
    assert_eq!(cols.row_data(1).unwrap().name.as_str(), "Review");
}

#[test]
fn test_gui_card_reorder_top_bottom_and_undo_redo() {
    let app = setup_headless_app();
    let dir = tempdir().expect("Failed to create temp dir");
    let board_path = dir.path().join("BACKLOG.md");
    let initial = "---\nkanban-plugin: basic\n---\n\n# Board\n\n## Backlog\n- [ ] First <!-- id: TSK-1 -->\n- [ ] Middle <!-- id: TSK-2 -->\n- [ ] Last <!-- id: TSK-3 -->\n";
    std::fs::write(&board_path, initial).unwrap();

    let board = parse_kanban(initial).unwrap();
    apply_board_to_ui(&app, &board, &board_path);

    let history_arc = Arc::new(Mutex::new(HistoryStack::default()));
    let write_guard_arc = Arc::new(Mutex::new(SelfWriteGuard::new()));
    register_mutation_and_history_callbacks(&app, &history_arc, &write_guard_arc);

    // Move Last (index 2) to Top -> index 0
    app.invoke_move_card_top(0, 2);
    assert_eq!(app.get_active_card(), 0);
    let col0 = app.get_columns().row_data(0).unwrap();
    assert_eq!(col0.cards.row_data(0).unwrap().id.as_str(), "TSK-3");
    assert_eq!(col0.cards.row_data(1).unwrap().id.as_str(), "TSK-1");
    assert_eq!(col0.cards.row_data(2).unwrap().id.as_str(), "TSK-2");

    // Move TSK-3 (index 0) to Bottom -> index 2
    app.invoke_move_card_bottom(0, 0);
    assert_eq!(app.get_active_card(), 2);
    let col0 = app.get_columns().row_data(0).unwrap();
    assert_eq!(col0.cards.row_data(0).unwrap().id.as_str(), "TSK-1");
    assert_eq!(col0.cards.row_data(1).unwrap().id.as_str(), "TSK-2");
    assert_eq!(col0.cards.row_data(2).unwrap().id.as_str(), "TSK-3");

    // Undo restores TSK-3 at Top
    press_ctrl_char(&app, "z");
    let col0 = app.get_columns().row_data(0).unwrap();
    assert_eq!(col0.cards.row_data(0).unwrap().id.as_str(), "TSK-3");

    // Redo puts TSK-3 back at Bottom
    press_ctrl_char(&app, "y");
    let col0 = app.get_columns().row_data(0).unwrap();
    assert_eq!(col0.cards.row_data(2).unwrap().id.as_str(), "TSK-3");
}
