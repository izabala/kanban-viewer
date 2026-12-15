# Contributing to kanban_viewer

Thank you for your interest in contributing to `kanban_viewer`!

## Development Setup

1. Install [Rust](https://www.rust-lang.org/tools/install) (stable, Edition 2024).
2. On Linux (Debian / Ubuntu / MX Linux), install the required system build dependencies:
   ```bash
   sudo apt-get update
   sudo apt-get install -y pkg-config libfontconfig-dev
   ```
3. Clone the repository and run the test suite:
   ```bash
   git clone https://github.com/izabala/kanban-viewer.git
   cd kanban-viewer
   cargo test --all-targets
   ```

## Quality Checks

Before opening a Pull Request, please ensure all checks pass locally:

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
```

## Guidelines

- **Keep Core Pure:** Do not introduce Slint or GUI dependencies into `src/lib.rs` modules.
- **Preserve Lossless Editing:** Any new Markdown mutation must preserve unrelated prose, YAML frontmatter, and `%% kanban:settings` blocks, and use atomic file writes.
- **Cross-Platform:** Ensure file paths (`std::path::Path`), line endings (LF), and UI icons (`Path` vectors) work cleanly on both Windows and Linux.
- **Tests:** Add unit or property-based tests (`proptest`) for core logic, and headless GUI tests in `src/gui_tests.rs` for UI interactions.
- **i18n:** Keep user-facing strings in both `locales/en.json` and `locales/es.json`.
