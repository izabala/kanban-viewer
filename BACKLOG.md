---
kanban-plugin: basic
---

# kanban_viewer - Public Roadmap

## Backlog
- [x] TSK-027: Custom application icon for Windows/Linux/macOS executables & window <!-- id: TSK-027 -->
  - **Track:** 🟢 Structured (v0.1.2 / next)
  - **Why:** Replace the default generic OS executable/window icon with a recognizable `kanban_viewer` icon.
  - **What:** Design app icon (`.ico`, `.png`/`.desktop`), embed it in Windows binary via `build.rs` (`winresource`), and set Slint window icon.
- [ ] TSK-026: Card text search and quick filter (CLI & GUI) <!-- id: TSK-026 -->
  - **Track:** 🟢 Structured (v0.2.0)
  - **Why:** Quickly locate cards by ID, title, or metadata in medium and large boards.
  - **What:** Case-insensitive substring filter in core, CLI subcommand, and `Ctrl+F` / `Esc` filter bar in Slint GUI.

## In Progress

## Done
- [x] TSK-019: Open Source packaging (v0.1.0) and cross-platform CI (2026-12-15) <!-- id: TSK-019 -->
