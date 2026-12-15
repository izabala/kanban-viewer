# kanban_viewer

A fast, native Rust + Slint Markdown Kanban viewer and CLI with live file watching, lossless span-based editing, and full compatibility with Obsidian Kanban and Unified Kanban.

Built for developers using lightweight editors or terminal-first tools (such as **Zed**, **Neovim**, or **OpenCode**) that lack VS Code's *Unified Kanban* extension—as well as anyone who wants fast, local, plain-Markdown Kanban boards without vendor lock-in.

## Features

- **Plain-Markdown First:** Reads and edits standard `BACKLOG.md` files (`# Title`, `## Column`, `- [ ] Task <!-- id: ... -->`, `- [x]`, optional `- [/]` in-progress checkbox, and indented `- **Key:** Value` properties) while preserving YAML frontmatter, trailing `%% kanban:settings` blocks, and surrounding prose. A strict mode toggle in Settings restricts card editing to `[ ]` / `[x]` for full compatibility with Obsidian Kanban and Unified Kanban.
- **Hybrid Binary (GUI + CLI):** Launch the native Slint desktop GUI by default, or use deterministic CLI subcommands for scripting and terminal workflows.
- **Live File Watching:** Automatically reloads the GUI when your Markdown file is modified externally (`notify`), with deterministic `SelfWriteGuard` echo suppression so GUI edits never trigger reload loops.
- **Lossless Span-Based Mutation & Atomic I/O:** Edits cards and board structure by line spans (`LineSpan`) and writes via temporary file + atomic rename, with in-memory `Undo`/`Redo` (`Ctrl+Z` / `Ctrl+Y`).
- **Bilingual UI & CLI (`i18n`):** Built-in English and Spanish (`--lang en|es` or live switch in GUI Settings).
- **Accessibility & Ergonomics:** Independent Board Zoom (`70%–160%`), UI Scale (`80%–150%`), recent boards history, multi-window support, keyboard navigation, and strict syntax validation (`check --strict`).

## Installation

### Pre-built Binaries

Download pre-built portable binaries for **Windows** (`.zip`) and **Linux** (`.tar.gz`) from the [Releases](https://github.com/izabala/kanban-viewer/releases) page.

### Prerequisites

- **Rust toolchain:** Rust `1.85+` / Cargo (`edition = "2024"`).
- **Linux (Debian / Ubuntu / MX Linux) build dependencies:**
  ```bash
  sudo apt-get update
  sudo apt-get install -y pkg-config libfontconfig-dev
  ```
- **Linux desktop runtime packages (X11 / Xfce / Wayland):**
  `libfontconfig1 libx11-6 libx11-xcb1 libxkbcommon0 libxkbcommon-x11-0 libgl1 libgl1-mesa-dri xdg-desktop-portal xdg-desktop-portal-gtk`

### Build from Source

```bash
git clone https://github.com/izabala/kanban-viewer.git
cd kanban-viewer
cargo build --release
```

The binary will be available at `target/release/kanban_viewer` (or `target\release\kanban_viewer.exe` on Windows).

You can also install it locally with Cargo:

```bash
cargo install --path .
```

## Quick Start

Try the included sample board:

```bash
# Open the example board in the GUI
kanban_viewer examples/BACKLOG.md

# Or render it as a UTF-8 table in the terminal
kanban_viewer print examples/BACKLOG.md
```

## CLI Usage

```text
kanban_viewer [OPTIONS] [PATH]
```

If `[PATH]` is omitted, `kanban_viewer` defaults to `BACKLOG.md` in the current directory (or opens the empty/welcome state in GUI if no file is present).

### Commands

| Command | Description |
| :--- | :--- |
| `init [PATH]` | Initialize a new Kanban board with the standard template |
| `print [--last \| -l \| PATH]` | Render the board as a table in the terminal |
| `check [--strict \| -s] [PATH...]` | Validate Kanban syntax in read-only mode |
| `recents` | List recorded recent boards in a terminal table |
| `add [-f PATH] <COLUMN> <TITLE> [--id ID] [--prop KEY=VALUE]...` | Add a new card to a column |
| `edit [-f PATH] <ID_OR_TITLE> [OPTIONS]` | Edit a card's title, column, ID, status, or properties |
| `move [-f PATH] <ID_OR_TITLE> <DEST_COLUMN>` | Move a card to another column |
| `reorder [-f PATH] <ID_OR_TITLE> <up\|down\|top\|bottom\|INDEX>` | Reorder a card within its column |
| `set-prop [-f PATH] <ID_OR_TITLE> <KEY> <VALUE>` | Create or update a `- **Key:** Value` property |
| `rm [-f PATH] <ID_OR_TITLE>` | Remove a card and its properties |
| `rename-board [-f PATH] <NEW_TITLE>` | Rename the board's main H1 title |
| `add-col [-f PATH] <NAME>` | Append a new empty column |
| `rename-col [-f PATH] <CURRENT_NAME> <NEW_NAME>` | Rename an existing column header |
| `rm-col [-f PATH] <NAME>` | Remove an empty column |
| `reorder-col [-f PATH] <NAME> <left\|right\|first\|last\|INDEX>` | Reorder a column |

Run `kanban_viewer --help` (or `kanban_viewer --lang es --help`) for full option details.

## GUI Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl + N` | Create a new Kanban board |
| `Ctrl + O` | Open a Markdown (`.md`) file |
| `Ctrl + R` | View recent boards & open in a new window |
| `Ctrl + ,` | Open / close Interface Settings (UI Scale, Zoom, Language, `[/]`) |
| `Ctrl + + / - / 0` | Increase, decrease, or reset board zoom (`70%–160%`) |
| `Alt + + / - / 0` | Increase, decrease, or reset UI scale (`80%–150%`) |
| `← / →` | Switch active column and scroll board |
| `↑ / ↓` | Scroll cards inside the active column |
| `Alt + Arrows` | Move or reorder selected card |
| `Alt + Home / End` | Move selected card to top or bottom of its column |
| `Ctrl + Z / Ctrl + Y` | Undo / redo last movement or edit in GUI |
| `F1` | Show / hide quick guide & shortcuts modal |

## Troubleshooting (Linux)

### Legacy AMD Radeon GPUs (`radeon` kernel driver)

On older AMD Radeon GPUs using the legacy `radeon` kernel driver, Slint's default hardware OpenGL renderer (`femtovg`) may trigger kernel command-stream rejections (`radeon: The kernel rejected CS, see dmesg for more information (-22)`).

**Verified workaround:** launch with Slint's native software renderer:

```bash
SLINT_BACKEND=winit-software kanban_viewer
```

Alternatively, force Mesa CPU rendering:

```bash
LIBGL_ALWAYS_SOFTWARE=1 kanban_viewer
```

## Development & Testing

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for architectural decisions and [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.

## Scope & Intended Use

`kanban_viewer` is designed for **solo developers and local-first workflows** (single active writer alongside your code editor or local scripts). Because plain Markdown boards store all columns in a single file, concurrent multi-user editing across Git branches or cloud-synced folders can cause merge conflicts; for multi-developer teams, dedicated issue trackers (such as GitHub Projects, GitLab Boards, or Linear) are a better fit.

## License

Copyright (c) 2026 Iván Zabala. Licensed under the [MIT License](LICENSE).

## Acknowledgments

Developed with AI-assisted pair programming and human architecture review.
