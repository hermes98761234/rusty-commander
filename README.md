# Rusty Commander

[![CI](https://github.com/hermes98761234/rusty-commander/actions/workflows/ci.yml/badge.svg)](https://github.com/hermes98761234/rusty-commander/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/hermes98761234/rusty-commander)](https://github.com/hermes98761234/rusty-commander/releases/latest)

A two-panel file manager in the spirit of **Norton Commander**, written in Rust for Linux, macOS and Windows.
One small binary, the classic blue screen, F1–F10 where you expect them.

![Two panels with selected files](docs/screenshots/panels.png)

## Install

Download a binary for your system from [Releases](https://github.com/hermes98761234/rusty-commander/releases/latest),
| System | x86-64 | ARM64 | ARM 32-bit |
|---|---|---|---|
| Linux (static) | `x86_64-unknown-linux-musl` | `aarch64-unknown-linux-musl` | `armv7-unknown-linux-musleabihf` |
| macOS | `x86_64-apple-darwin` | `aarch64-apple-darwin` | |
| Windows | `x86_64-pc-windows-msvc` | `aarch64-pc-windows-msvc` | |

or build it:

```sh
cargo install --git https://github.com/hermes98761234/rusty-commander rc-tui
rcmd [LEFT_DIR [RIGHT_DIR]]
```

The downloaded binaries are not code-signed, so macOS and Windows may warn on first start.

## Screenshots

All show demo data; the disk list is a sample one, not real hardware.

| | |
|---|---|
| ![Pull-down menu](docs/screenshots/menu.png) **F9** pull-down menus | ![Disk menu](docs/screenshots/diskmenu.png) Disk menu |
| ![Commander Link](docs/screenshots/link.png) Commander Link: the right panel is another machine | ![Picture viewer](docs/screenshots/picture.png) Picture viewer |
| ![Spreadsheet viewer](docs/screenshots/spreadsheet.png) Spreadsheet viewer | ![Database viewer](docs/screenshots/database.png) dBase viewer |
| ![Copy dialog](docs/screenshots/copy.png) **F5** copy | ![Overwrite question](docs/screenshots/conflict.png) Overwrite prompt |
| ![Delete confirmation](docs/screenshots/delete.png) **F8** delete | ![Editor with a marked block](docs/screenshots/editor.png) **F4** editor, marked block |
| ![Viewer](docs/screenshots/viewer.png) **F3** viewer | ![Hex viewer](docs/screenshots/hex.png) Hex mode |
| ![Quick view](docs/screenshots/quickview.png) **Ctrl+Q** quick view | ![Info panel](docs/screenshots/info.png) **Ctrl+L** info panel |
| ![Directory tree](docs/screenshots/tree.png) **Alt+F10** directory tree | ![System information](docs/screenshots/sysinfo.png) System information |
| ![Colour schemes](docs/screenshots/colours.png) Colour schemes | ![Green screen](docs/screenshots/green.png) Green screen |
| ![Serial terminal](docs/screenshots/terminal.png) Serial terminal | ![Colour editor](docs/screenshots/colour-editor.png) Colour editor |
| ![Paradox table](docs/screenshots/paradox.png) Paradox table | ![Removable disks](docs/screenshots/disks.png) Format diskette |
| ![Help](docs/screenshots/help.png) **F1** help | ![Command output](docs/screenshots/command.png) Command line and user screen |

## Features

| Area | What works |
|---|---|
| Panels | Brief, Full, Info, Tree and Quick view; sort by name, extension, time, size or unsorted; file filter; hidden files; swap, hide, half height, compare directories; change drive / volume |
| Selection | Ins / Ctrl+T, select and unselect by mask (`+` `-`), invert (`*`), quick search with Alt+letters |
| Files | View, edit, copy, rename/move, make directory, delete, attributes and timestamps, directory sizes, split and merge, print |
| Archives | Browse like a directory, see the table below |
| Viewers | Text, hex, CSV/TSV, dBase, XLS/XLSX/ODS, DOCX/ODT, PNG, JPEG, GIF, BMP, TIFF, WebP, PCX, Paradox, Lotus 1-2-3 (WK1), WordStar, WordPerfect (text); external viewer |
| Editor | Mark, copy, move, delete blocks; search and replace; undo; keeps CRLF line endings; external editor |
| Disk menu | Synchronise directories, format / copy / label a disk, Commander Link, disk cleanup |
| Command line | Runs in your shell, history, insert file name, Ctrl+O user screen |
| Tools | Find file by mask and content, directory tree, system information, serial terminal, user menu (F2), auto menus, extension file |
| Setup | Confirmations, key bar, mini status, clock, path prompt, four colour schemes and a colour editor, 25/50 lines (Alt+F9), saved setup |
| Mouse | Click, double click, right click to mark, wheel, menu bar, key bar |

### Archives

| Format | Open and extract | Create | Delete, add, edit inside |
|---|---|---|---|
| ZIP, JAR | yes, including passwords | yes | yes |
| TAR, TAR.GZ, TAR.BZ2, TAR.XZ | yes | yes | yes |
| 7z | yes, including passwords | yes | no |
| GZ, BZ2, XZ (one file) | yes | yes | no |
| RAR, LZH, CAB, ISO, CPIO | with `bsdtar` (part of Windows and macOS; `libarchive-tools` on Linux) | no | no |
| ARJ | with `7z` installed | no | no |
| ARC, PAK, ZOO | with `unar` installed | no | no |

F5 copies and F6 moves, both into and out of archives. A move deletes nothing unless every file arrived.

### Commander Link

The original joined two PCs with a serial or parallel cable. Rusty Commander does it over SSH: install `rcmd` on
both machines, choose **F9 → Disk → Commander Link** and enter `user@host`. The other machine's files appear in
a panel; copy, move, view, edit, delete, search and synchronise work across the link, and commands typed there run
on that machine (a POSIX shell is assumed). SSH provides the authentication and encryption, and nothing listens on
the network. Set `RCMD_SSH` to use another SSH program, or `RCMD_REMOTE` if the far command is not `rcmd --serve`.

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

Where the original relied on DOS or on hardware of its time, this does the nearest modern thing or nothing:

- **Terminal** talks to a serial port (`/dev/ttyUSB0 115200`, `COM3 9600`) and transfers files with XMODEM
  (PgUp sends, PgDn receives). It does not dial.
- **Format, copy and label disk** work on removable disks only, ask you to type `YES` before erasing, and on Linux
  need write access to the device (usually root) with the disk unmounted. Format makes FAT32/FAT16. On Windows,
  copy disk copies files, not sectors.
- **MCI Mail** closed years ago and cannot be recreated. **Files → Send by mail** instead opens a draft with the
  selected files attached in your mail program (`xdg-email`, Apple Mail, classic Outlook); you press Send there.
- **25/50 lines** (Alt+F9) draws the commander in 25 or up to 50 lines and asks the terminal to resize the
  window. Where it refuses, 50-line mode is limited to the height of the window.
- **Old formats:** password-protected Paradox tables are not opened, and memo text kept in `.MB` files is
  shown only in part. The Lotus 1-2-3, WordStar and WordPerfect viewers show cell values
  and plain text, without formatting, and have only been tested on small constructed samples.
- Copying keeps permissions and modification time, but not owner or extended attributes.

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
| `infrastructure` | Those traits on the real OS: files, archives, file decoders, the SSH link, printing | yes |
| `tui` | Terminal UI and composition root | terminal |

## Safety

- Copying a file onto itself, or a directory into itself, is refused.
- A move deletes a source only after it was copied; skipped files stay where they were.
- Delete removes symlinks and never follows them.
- Archive entries cannot write outside the destination, and names received over the link are checked.
- Copies and editor saves are written to a temporary file first, then renamed into place.

## Development

```sh
cargo test     # unit, file-system and key-press tests
cargo clippy --all-targets -- -D warnings
```

`cargo test` covers the domain, the adapters and the whole UI. The XMODEM tests use `sx`/`rx` from `lrzsz`, the
disk tests format image files (`dosfstools`), and the Paradox samples in `testdata/` are written by `pxlib`.
`tests-ssh/run.sh` runs Commander Link over real SSH to a container.

## Licence and trademarks

MIT. An independent project, not affiliated with or endorsed by the owners of the *Norton* trademark;
no code or assets from the original program are used.

