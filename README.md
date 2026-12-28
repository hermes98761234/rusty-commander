# Rusty Commander

[![CI](https://github.com/hermes98761234/rusty-commander/actions/workflows/ci.yml/badge.svg)](https://github.com/hermes98761234/rusty-commander/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/hermes98761234/rusty-commander)](https://github.com/hermes98761234/rusty-commander/releases/latest)

A two-panel file manager in the spirit of **Norton Commander**, written in Rust for Linux, macOS and Windows.
One small binary, the classic blue screen, F1–F10 where you expect them.

![Two panels with selected files](docs/screenshots/panels.png)

## Install

Download a binary for your system from [Releases](https://github.com/hermes98761234/rusty-commander/releases/latest),
or build it:

```sh
cargo install --git https://github.com/hermes98761234/rusty-commander rc-tui
rcmd [LEFT_DIR [RIGHT_DIR]]
```

The downloaded binaries are not code-signed, so macOS and Windows may warn on first start.

## Screenshots

| | |
|---|---|
| ![Pull-down menu](docs/screenshots/menu.png) **F9** pull-down menus | ![Copy dialog](docs/screenshots/copy.png) **F5** copy |
| ![Overwrite question](docs/screenshots/conflict.png) Overwrite prompt | ![Delete confirmation](docs/screenshots/delete.png) **F8** delete |
| ![Viewer](docs/screenshots/viewer.png) **F3** viewer | ![Hex viewer](docs/screenshots/hex.png) Hex mode |
| ![Editor with a marked block](docs/screenshots/editor.png) **F4** editor, marked block | ![Quick view](docs/screenshots/quickview.png) **Ctrl+Q** quick view |
| ![Info panel](docs/screenshots/info.png) **Ctrl+L** info panel | ![Directory tree](docs/screenshots/tree.png) **Alt+F10** directory tree |
| ![Help](docs/screenshots/help.png) **F1** help | ![Command output](docs/screenshots/command.png) Command line and user screen |

## Features

| Area | What works |
|---|---|
| Panels | Brief, Full, Info, Tree and Quick view; sort by name, extension, time, size or unsorted; file filter; hidden files; swap, hide, compare directories; change drive / volume |
| Selection | Ins / Ctrl+T, select and unselect by mask (`+` `-`), invert (`*`), quick search with Alt+letters |
| Files | View, edit, copy, rename/move, make directory, delete, attributes and timestamps, directory sizes, split and merge |
| ZIP archives | Browse like a directory, view and extract files, pack, unpack |
| Viewer | Text and hex, wrap, search |
| Editor | Mark, copy, move, delete blocks; search and replace; undo; keeps CRLF line endings |
| Command line | Runs in your shell, history, insert file name, Ctrl+O user screen |
| Tools | Find file by mask and content, directory tree, user menu (F2), extension file, saved setup |
| Mouse | Click, double click, right click to mark, wheel, menu bar, key bar |

### Keys

| Key | Action | Key | Action |
|---|---|---|---|
| F1 | Help | F6 | Rename or move |
| F2 | User menu | F7 | Make directory |
| F3 | View | F8 | Delete |
| F4 | Edit | F9 | Pull-down menus |
| F5 | Copy | F10 | Quit |

Press **F1** in the program for the full list. If your terminal or desktop grabs a function key, press
**Esc** then a digit (`Esc 5` = F5, `Esc 0` = F10); every other command is also in the F9 menus.
On macOS, set the terminal to send Option as Meta for the Alt shortcuts.

### Differences from Norton Commander

Not included: Commander Link and other machine-to-machine transfer, the DOS disk utilities, viewers for
database, spreadsheet and picture formats, printing, archive formats other than ZIP, changing files inside an
archive, and colour configuration. ZIP extraction does not restore Unix permissions or timestamps, and ZIP
passwords are not supported. Copying keeps permissions and modification time, but not owner or extended
attributes.

## Configuration

Files live in the platform configuration directory (`~/.config/rcmd`, `~/Library/Application Support/rcmd`,
`%APPDATA%\rcmd`), or in `$RCMD_CONFIG_DIR`. Edit them from **F9 → Commands**.

`rcmd.mnu`, the F2 user menu. A `rcmd.mnu` in the current directory takes priority, and its commands are
shown for confirmation before they run.

```
g: Git status
    git status
z: Back up the current file
    cp !.! !.!.bak
```

`rcmd.ext`, what Enter does with a file (`!.!` name, `!` name without extension, `!\` directory, `!!` a `!`):

```
*.txt;*.md: nano !.!
*.mp4;*.mkv: mpv !.!
```

## Architecture

Domain-driven design, one crate per layer, so that the compiler enforces the direction of dependencies.

```mermaid
graph TD
    tui["rc-tui<br/>keys, mouse, drawing"] --> app["rc-application<br/>use cases + ports"]
    tui --> infra["rc-infrastructure<br/>file system, ZIP, shell, settings"]
    infra --> app
    app --> domain["rc-domain<br/>panel, selection, sorting, masks,<br/>editor buffer, command line"]
    infra --> domain
    tui --> domain
```

| Crate | Responsibility | I/O |
|---|---|---|
| `domain` | The commander's model and rules | none |
| `application` | Copy, move, delete, find, split, merge, written against the `FileSystem`, `Archiver` and `Observer` traits | through traits |
| `infrastructure` | Those traits on the real OS | yes |
| `tui` | Terminal UI and composition root | terminal |

## Safety

- Copying a file onto itself, or a directory into itself, is refused.
- A move deletes a source only after it was copied; skipped files stay where they were.
- Delete removes symlinks and never follows them.
- Copies and editor saves are written to a temporary file first, then renamed into place.

## Development

```sh
cargo test     # unit, file-system and key-press tests
cargo clippy --all-targets -- -D warnings
```

## Licence and trademarks

MIT. An independent project, not affiliated with or endorsed by the owners of the *Norton* trademark;
no code or assets from the original program are used.
