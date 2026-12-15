# AGENTS.md

Technical guidelines for AI coding assistants and contributors working in `kanban_viewer`.

## Stack & Architecture

- **Language & Edition:** Rust (Edition 2024), Cargo.
- **UI Framework:** Slint (`ui/app_window.slint`), compiled via `build.rs`.
- **Crate Split:**
  - `src/lib.rs`: Pure, framework-agnostic core (`models`, `parser`, `mutator`, `validator`, `history`, `template`, `terminal`, `i18n`). Must remain free of Slint imports.
  - `src/main.rs`: Binary entry point, CLI dispatch, file watcher (`loader.rs`), config/recents (`config.rs`), Slint UI bindings, and headless GUI tests (`gui_tests.rs`).

## Key Rules

- **Cross-Platform:** Use `std::path::Path` / `PathBuf`, LF line endings (`.gitattributes`), and Slint `Path` vector icons instead of platform-dependent emojis.
- **Lossless Atomic I/O:** Mutations in `src/mutator.rs` must operate via `LineSpan` and write atomically (temp file + rename) without clobbering unrelated Markdown content.
- **i18n:** All user-facing UI and CLI strings live in `locales/en.json` and `locales/es.json`.

## Verification Commands

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
```
