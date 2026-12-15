# Architecture Overview

`kanban_viewer` is structured as a hybrid Rust crate: a pure, framework-agnostic core library (`src/lib.rs`) paired with a thin binary shell (`src/main.rs`) and a declarative Slint UI (`ui/app_window.slint`).

## 1. Core vs. UI Decoupling

- **Pure Core (`src/lib.rs`):** Contains domain models (`models.rs`), Markdown parser (`parser.rs`), span-based lossless mutator (`mutator.rs`), syntax validator (`validator.rs`), undo/redo history (`history.rs`), templates (`template.rs`), terminal table renderer (`terminal.rs`), and localization (`i18n.rs`). Zero dependencies on Slint.
- **Binary & Adapters (`src/main.rs`):** Handles CLI dispatch, file loading/watching (`loader.rs`), persistent user preferences & recents (`config.rs`), and translates domain models into Slint `ModelRc` structures.

## 2. Markdown Compatibility & Lossless Mutation

- **Format Support:** Parses `# Board Title`, `## Column`, `- [ ]` / `- [/]` / `- [x]` cards with optional `<!-- id: ... -->` comments and indented `- **Key:** Value` metadata bullets. Leading YAML frontmatter and trailing `%% kanban:settings` blocks are preserved untouched. In the GUI Settings modal, a strict mode toggle limits card status edits to `[ ]` and `[x]` (disabling `[/]`) to guarantee strict compatibility with Obsidian Kanban and Unified Kanban.
- **Span-Based Editing (`mutator.rs`):** Every card and column records its `LineSpan` in the original document. Mutations (`add`, `edit`, `move`, `reorder`, `rm`, `set-prop`, `rename-board`, `add-col`, `rename-col`, `rm-col`, `reorder-col`) rewrite only the affected line ranges rather than re-serializing the entire file.
- **Atomic Writes:** All disk writes serialize to a temporary file in the same directory and perform an atomic rename, preventing partial writes or corruption.

## 3. Reactive File Watching & Anti-Echo Coordination

- **Background Watcher (`notify`):** Watches the active board's parent directory (to survive atomic editor saves that replace the target inode), debounces filesystem bursts, and dispatches reload events to the Slint event loop via `slint::Weak`.
- **SelfWriteGuard:** Computes deterministic FNV-1a content hashes of self-initiated writes so the file watcher suppresses echo reloads triggered by `kanban_viewer` itself without pausing or missing external edits.
- **Undo/Redo (`history.rs`):** Maintains a bounded in-memory `HistoryStack` for GUI mutations, restoring exact snapshots atomically on `Ctrl+Z` / `Ctrl+Y`.

## 4. Deterministic Slint Viewports & Rendering

- **Virtual Viewports:** Both horizontal board scrolling and vertical per-column card scrolling compute card heights and viewport bounds deterministically in Rust/Slint rather than relying on nested native scroll containers, avoiding layout clipping and enabling smooth `scroll-into-view` keyboard navigation.
- **Independent Scaling:** `Board Zoom` (`70%–160%`) and `UI Scale` (`80%–150%`) are stored as bounded integer percentages (`u16`) with backward-compatible Serde defaults.
- **Cross-Platform Vector Icons:** Toolbar and modal icons use Slint `Path` vector geometry rather than platform-dependent Unicode emojis, ensuring crisp rendering across Windows and Linux.

## 5. Headless GUI Testing

- **No Display Server Required:** GUI regression tests (`src/gui_tests.rs`) run under `#[cfg(test)]` using `i-slint-backend-testing`, allowing full shortcut, modal, and state verification in CI (`ubuntu-latest` and `windows-latest`) without `Xvfb` or a physical display.

## 6. Single-Writer Boundary

- **Local-First Concurrency Model:** `kanban_viewer` assumes a single active writer on a given Markdown board (for example, one developer editing via the GUI/CLI alongside a local text editor). Atomic renames and `SelfWriteGuard` prevent self-echo loops and partial writes on a single machine, but the tool does not implement distributed locking or per-card CRDT merging across concurrent multi-user edits.

