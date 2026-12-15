# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-15

### Added
- Native Rust + Slint Markdown Kanban viewer (`ui/app_window.slint`) with live file watching (`notify`) and `SelfWriteGuard` echo suppression.
- Lossless span-based Markdown mutator (`LineSpan`) and atomic file writes, preserving frontmatter, comments, and `%% kanban:settings`.
- Full CLI suite: `init`, `print`, `check [--strict]`, `recents`, `add`, `edit`, `move`, `reorder`, `set-prop`, `rm`, `rename-board`, `add-col`, `rename-col`, `rm-col`, and `reorder-col`.
- GUI card editor modal, board/column structure modals, in-memory `Undo`/`Redo` (`Ctrl+Z`/`Ctrl+Y`), and top/bottom card reordering (`Alt+Home`/`Alt+End`).
- Bilingual UI & CLI (`en` / `es`) with live language switching, independent `UI Scale` (`80%–150%`) and `Board Zoom` (`70%–160%`), recent boards modal, and multi-window support.
- Cross-platform vector `Path` icons for crisp rendering on Windows and Linux.
- Headless GUI regression suite via `i-slint-backend-testing` and property-based tests via `proptest`.
