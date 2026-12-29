//! Application state and key handling.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rc_application::{archive_children, Archiver, Disk, DiskTool, FileSystem, Link, Observer, Previewer, Stream};
use rc_domain::{
    association_for, expand_placeholders, ArchiveLocation, CommandLine, Entry, MenuItem, Panel, SortMode, ViewMode,
};
use rc_infrastructure::{quote, Settings};

use crate::command::{menu, Command, LEFT, MENU_TITLES, RIGHT};
use crate::disks::DiskOp;
use crate::theme::{Palette, Theme};
use crate::views::{Editor, Tree, Viewer};

/// What the application needs from the terminal it runs in.
pub trait Host: Observer {
    /// Shows the progress box for the operation that is starting.
    fn begin(&mut self, title: &str);
    /// Runs a shell command on the user screen, then returns to the panels.
    fn run_command(&mut self, cmd: &str, cwd: &Path) -> io::Result<()>;
    /// Ctrl+O: reveals the output behind the panels until a key is pressed.
    fn user_screen(&mut self);
    /// Leaves the panels while `work` runs, so that it can ask for a password.
    fn suspend(&mut self, work: &mut dyn FnMut());
    /// Talks to a serial line until Ctrl+].
    /// File transfers started from the terminal use paths relative to `dir`.
    fn terminal(&mut self, line: &mut dyn Stream, dir: &Path) -> io::Result<()>;
    /// Asks the terminal to make room for this many lines; many terminals refuse.
    fn resize_window(&mut self, rows: u16);
}

pub enum Screen {
    Panels,
    Viewer(Box<Viewer>),
    Editor(Box<Editor>),
}

/// What an input or confirmation dialog leads to.
#[derive(Clone)]
pub enum Action {
    Transfer {
        sources: Vec<PathBuf>,
        move_files: bool,
    },
    Unpack {
        from: ArchiveLocation,
        names: Vec<String>,
        move_files: bool,
    },
    Delete(Vec<PathBuf>),
    MkDir,
    NewFile,
    Select(bool),
    FindMask,
    FindText(String),
    Pack(Vec<String>),
    Split(PathBuf),
    Filter(usize),
    Quit,
    ViewerSearch,
    EditorSearch,
    ReplaceFrom,
    ReplaceTo(String),
    EditorSave,
    EditorDiscard,
    Run(Vec<String>),
    ArchiveAdd {
        base: PathBuf,
        names: Vec<String>,
        to: ArchiveLocation,
    },
    ArchiveDelete {
        from: ArchiveLocation,
        paths: Vec<String>,
    },
    Sync(Vec<(PathBuf, PathBuf)>),
    LinkConnect,
    LinkDisconnect,
    Print(Vec<u8>),
    ViewerProgram,
    EditorProgram,
    Terminal,
    DiskLabel(Disk),
    DiskFormatName(Disk),
    DiskFormat(Disk, String),
    DiskCopy(Disk, Disk),
    ArchiveMoveIn {
        sources: Vec<PathBuf>,
        base: PathBuf,
        names: Vec<String>,
        to: ArchiveLocation,
    },
}

#[derive(Clone)]
pub enum Pick {
    Drive(usize),
    History,
    Found(Vec<PathBuf>),
    UserMenu(Vec<MenuItem>, Option<PathBuf>),
    Colour,
    Disk(DiskOp, Vec<Disk>),
}

pub enum Dialog {
    Input {
        title: String,
        prompt: String,
        line: CommandLine,
        then: Action,
    },
    Confirm {
        title: String,
        text: String,
        then: Action,
    },
    Message {
        title: String,
        text: String,
        error: bool,
    },
    List {
        title: String,
        items: Vec<String>,
        sel: usize,
        then: Pick,
    },
    Tree(Tree),
    /// The colour editor.
    Colours {
        sel: usize,
    },
    Attributes {
        targets: Vec<PathBuf>,
        mode: Option<u32>,
        readonly: bool,
        touch: bool,
        sel: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    pub key_bar: bool,
    pub mini_status: bool,
    pub clock: bool,
    pub confirm_delete: bool,
    pub confirm_overwrite: bool,
    pub confirm_exit: bool,
    pub auto_menus: bool,
    pub path_prompt: bool,
    pub half_height: bool,
}

pub struct App {
    pub fs: Box<dyn FileSystem>,
    pub archiver: Box<dyn Archiver>,
    pub disks: Box<dyn DiskTool>,
    pub link: Box<dyn Link>,
    pub viewers: Box<dyn Previewer>,
    pub theme: Theme,
    pub palette: Palette,
    /// External viewer and editor commands; empty picks the system's.
    pub viewer_program: String,
    pub editor_program: String,
    /// (free, total) per panel, refreshed with the listing rather than on every frame.
    pub space: [Option<(u64, u64)>; 2],
    /// What the quick view or info panel on each side is showing.
    pub quick: [Option<(PathBuf, Viewer)>; 2],
    pub config: PathBuf,
    pub panels: [Panel; 2],
    pub trees: [Option<Tree>; 2],
    pub visible: [bool; 2],
    pub active: usize,
    pub cmd: CommandLine,
    pub screen: Screen,
    pub dialog: Option<Dialog>,
    /// Open pull-down menu: (menu, item).
    pub menu: Option<(usize, usize)>,
    pub options: Options,
    /// Screen height: 25 or 50 lines, or 0 for the whole window.
    pub rows: u16,
    pub quit: bool,
    /// Where the panels were last drawn, for the mouse.
    pub areas: [Rect; 2],
    pub key_bar_area: Rect,
    pub search: String,
    pending_esc: bool,
    last_click: Option<(Instant, usize, usize)>,
}

impl App {
    pub fn new(
        fs: Box<dyn FileSystem>,
        archiver: Box<dyn Archiver>,
        link: Box<dyn Link>,
        viewers: Box<dyn Previewer>,
        disks: Box<dyn DiskTool>,
        config: PathBuf,
        paths: [PathBuf; 2],
    ) -> App {
        let settings = Settings::load(&config);
        let mut panels = paths.map(Panel::new);
        for (i, p) in panels.iter_mut().enumerate() {
            let key = if i == LEFT { "left" } else { "right" };
            if let Some(v) = settings.get(&format!("{key}.view")) {
                p.view = ViewMode::ALL.into_iter().find(|m| m.label() == v).unwrap_or_default();
            }
            if let Some(v) = settings.get(&format!("{key}.sort")) {
                p.sort = SortMode::ALL.into_iter().find(|m| m.label() == v).unwrap_or_default();
            }
            p.show_hidden = settings.flag("show_hidden", true);
        }
        let mut app = App {
            rows: settings.get("rows").and_then(|v| v.parse().ok()).unwrap_or(0),
            fs,
            archiver,
            disks,
            link,
            viewers,
            theme: Theme::ALL
                .into_iter()
                .find(|t| Some(t.label()) == settings.get("colours"))
                .unwrap_or_default(),
            palette: {
                let mut p = Palette::default();
                for i in 0..p.0.len() {
                    p.decode(i, settings.get(&format!("colour.{i}")).unwrap_or_default());
                }
                p
            },
            viewer_program: settings.get("viewer").unwrap_or_default().to_string(),
            editor_program: settings.get("editor").unwrap_or_default().to_string(),
            space: [None, None],
            quick: [None, None],
            config,
            panels,
            trees: [None, None],
            visible: [true, true],
            active: LEFT,
            cmd: CommandLine::default(),
            screen: Screen::Panels,
            dialog: None,
            menu: None,
            options: Options {
                key_bar: settings.flag("key_bar", true),
                mini_status: settings.flag("mini_status", true),
                clock: settings.flag("clock", true),
                confirm_delete: settings.flag("confirm_delete", true),
                confirm_overwrite: settings.flag("confirm_overwrite", true),
                confirm_exit: settings.flag("confirm_exit", true),
                auto_menus: settings.flag("auto_menus", false),
                path_prompt: settings.flag("path_prompt", true),
                half_height: settings.flag("half_height", false),
            },
            quit: false,
            areas: [Rect::default(); 2],
            key_bar_area: Rect::default(),
            search: String::new(),
            pending_esc: false,
            last_click: None,
        };
        app.reload();
        for i in [LEFT, RIGHT] {
            if app.panels[i].view == ViewMode::Tree {
                app.trees[i] = Some(Tree::new(app.fs.as_ref(), &app.panels[i].path));
            }
        }
        if app.options.auto_menus {
            app.user_menu();
        }
        app
    }

    pub fn panel(&self) -> &Panel {
        &self.panels[self.active]
    }

    pub fn other(&self) -> &Panel {
        &self.panels[1 - self.active]
    }

    pub fn error(&mut self, text: impl ToString) {
        self.dialog = Some(Dialog::Message {
            title: "Error".into(),
            text: text.to_string(),
            error: true,
        });
    }

    pub fn message(&mut self, title: &str, text: impl ToString) {
        self.dialog = Some(Dialog::Message {
            title: title.into(),
            text: text.to_string(),
            error: false,
        });
    }

    pub fn input(&mut self, title: &str, prompt: impl ToString, value: &str, then: Action) {
        let mut line = CommandLine::default();
        line.set(value);
        self.dialog = Some(Dialog::Input {
            title: title.into(),
            prompt: prompt.to_string(),
            line,
            then,
        });
    }

    pub fn list(&mut self, title: &str, items: Vec<String>, sel: usize, then: Pick) {
        self.dialog = Some(Dialog::List {
            title: title.into(),
            items,
            sel,
            then,
        });
    }

    // ---- directory listings -------------------------------------------------

    fn listing(&mut self, i: usize) -> Vec<Entry> {
        if let Some(a) = self.panels[i].archive.clone() {
            match self.archiver.list(&a.file) {
                Ok(items) => {
                    let mut entries = archive_children(&items, &a.inner);
                    entries.push(Entry::parent());
                    return entries;
                }
                Err(e) => {
                    self.panels[i].archive = None;
                    self.error(format!("{}: {e}", a.file.display()));
                }
            }
        }
        // A directory that vanished falls back to its nearest existing ancestor.
        while !self.fs.is_dir(&self.panels[i].path) && self.panels[i].path.pop() {}
        let path = self.panels[i].path.clone();
        let mut entries = self.fs.list(&path).unwrap_or_else(|e| {
            self.error(format!("{}: {e}", path.display()));
            Vec::new()
        });
        if path.parent().is_some() {
            entries.push(Entry::parent());
        }
        entries
    }

    pub fn reload_panel(&mut self, i: usize) {
        let entries = self.listing(i);
        self.panels[i].set_entries(entries);
        self.space[i] = self.fs.space(&self.panels[i].path);
        self.quick = [None, None];
    }

    pub fn reload(&mut self) {
        self.reload_panel(LEFT);
        self.reload_panel(RIGHT);
    }

    /// Changes a panel's directory, cursor on `focus` or at the top.
    pub fn chdir(&mut self, i: usize, path: PathBuf, focus: Option<&str>) {
        if let Err(e) = self.fs.list(&path) {
            return self.error(format!("{}: {e}", path.display()));
        }
        let p = &mut self.panels[i];
        p.path = path;
        p.archive = None;
        p.cursor = 0;
        p.clear_selection();
        p.set_entries(Vec::new());
        self.reload_panel(i);
        if let Some(name) = focus {
            self.panels[i].focus(name);
        }
    }

    fn open_archive(&mut self, file: PathBuf, inner: String, focus: Option<&str>) {
        let p = &mut self.panels[self.active];
        p.archive = Some(ArchiveLocation { file, inner });
        p.cursor = 0;
        p.clear_selection();
        p.set_entries(Vec::new());
        self.reload_panel(self.active);
        if let Some(name) = focus {
            self.panels[self.active].focus(name);
        }
    }

    pub fn go_up(&mut self) {
        let a = self.active;
        if let Some(loc) = self.panels[a].archive.clone() {
            if loc.inner.is_empty() {
                let name = file_name(&loc.file);
                let dir = self.panels[a].path.clone();
                return self.chdir(a, dir, Some(&name));
            }
            let (parent, name) = loc.inner.rsplit_once('/').unwrap_or(("", &loc.inner));
            let name = name.to_string();
            return self.open_archive(loc.file.clone(), parent.to_string(), Some(&name));
        }
        let path = self.panels[a].path.clone();
        if let Some(parent) = path.parent() {
            self.chdir(a, parent.to_path_buf(), Some(&file_name(&path)));
        }
    }

    // ---- Enter and the command line -----------------------------------------

    fn open_current(&mut self, host: &mut dyn Host) {
        let Some(e) = self.panel().current().cloned() else {
            return;
        };
        if e.is_parent() {
            return self.go_up();
        }
        let a = self.active;
        if let Some(loc) = self.panels[a].archive.clone() {
            if e.is_dir {
                let inner = if loc.inner.is_empty() {
                    e.name
                } else {
                    format!("{}/{}", loc.inner, e.name)
                };
                self.open_archive(loc.file, inner, None);
            } else {
                self.execute(Command::View, host);
            }
            return;
        }
        let dir = self.panels[a].path.clone();
        let path = dir.join(&e.name);
        if e.is_dir {
            return self.chdir(a, path, None);
        }
        let associations = std::fs::read_to_string(self.config.join("rcmd.ext")).unwrap_or_default();
        if let Some(cmd) = association_for(&associations, &e.name) {
            let cmd = expand_placeholders(&cmd, &e.name, &dir.to_string_lossy(), quote);
            self.run_command(&cmd, host);
        } else if self.archiver.handles(&e.name) {
            if self.remote_dir(&dir).is_some() {
                self.error("Copy the archive to this machine before opening it.");
            } else {
                self.open_archive(path, String::new(), None);
            }
        } else if e.executable {
            let cmd = if cfg!(windows) {
                quote(&e.name)
            } else {
                quote(&format!("./{}", e.name))
            };
            self.run_command(&cmd, host);
        } else {
            self.execute(Command::View, host);
        }
    }

    pub fn run_command(&mut self, cmd: &str, host: &mut dyn Host) {
        let cmd = cmd.trim();
        self.cmd.remember(cmd);
        let dir = self.panel().path.clone();
        // `cd` and drive letters change the panel; a child shell could not.
        if cmd == "exit" {
            return self.execute(Command::Quit, host);
        }
        if cfg!(windows) && cmd.len() == 2 && cmd.ends_with(':') {
            return self.chdir(self.active, PathBuf::from(format!("{cmd}\\")), None);
        }
        if cmd == "cd" || cmd.starts_with("cd ") {
            let arg = cmd[2..].trim().trim_matches(['"', '\'']);
            let home = dirs_home();
            let target = match arg {
                "" | "~" => home,
                ".." => return self.go_up(),
                // An absolute path typed on a linked panel stays on that machine.
                a if a.starts_with('/') && self.remote_dir(&dir).is_some() => {
                    self.link.root().join(a.trim_start_matches('/'))
                }
                a => match a.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => dir.join(a),
                },
            };
            // Resolve inner `..` without turning Windows paths into `\\?\` form.
            let target = normalize(&target);
            return self.chdir(self.active, target, None);
        }
        let (line, cwd) = match (self.remote_dir(&dir), self.link.host()) {
            // ponytail: assumes a POSIX shell on the other side.
            (Some(there), Some(name)) => {
                let script = format!("cd '{}' && {cmd}", there.replace('\'', r"'\''"));
                let ssh = std::env::var("RCMD_SSH").unwrap_or_else(|_| "ssh".into());
                (format!("{} -t -- {name} {}", quote(&ssh), quote(&script)), dirs_home())
            }
            _ => (cmd.to_string(), dir),
        };
        if let Err(e) = host.run_command(&line, &cwd) {
            self.error(e);
        }
        self.reload();
    }

    /// A directory as the user knows it: `host:/path` across the link.
    pub fn shown_path(&self, dir: &Path) -> String {
        match (self.remote_dir(dir), self.link.host()) {
            (Some(there), Some(host)) => format!("{host}:{there}"),
            _ => dir.display().to_string(),
        }
    }

    /// The directory on the linked machine that `dir` stands for.
    pub fn remote_dir(&self, dir: &Path) -> Option<String> {
        let rest = dir.strip_prefix(self.link.root()).ok()?;
        Some(format!("/{}", rest.to_string_lossy().replace('\\', "/")))
    }

    // ---- input ---------------------------------------------------------------

    pub fn handle_key(&mut self, key: KeyEvent, host: &mut dyn Host) {
        let mut key = key;
        // Esc then a digit stands in for an F key, as in other commanders.
        if std::mem::take(&mut self.pending_esc) {
            if let KeyCode::Char(c @ '0'..='9') = key.code {
                let n = if c == '0' { 10 } else { c as u8 - b'0' };
                key = KeyEvent::new(KeyCode::F(n), KeyModifiers::NONE);
            }
        }
        if self.dialog.is_some() {
            return self.dialog_key(key, host);
        }
        if self.menu.is_some() {
            return self.menu_key(key, host);
        }
        match self.screen {
            Screen::Viewer(_) => self.viewer_key(key),
            Screen::Editor(_) => self.editor_key(key),
            Screen::Panels => self.panel_key(key, host),
        }
    }

    fn menu_key(&mut self, key: KeyEvent, host: &mut dyn Host) {
        let Some((mut m, mut item)) = self.menu else { return };
        let entries = menu(m);
        let step = |mut i: usize, d: usize| loop {
            i = (i + d) % entries.len();
            if entries[i].is_some() {
                break i;
            }
        };
        match key.code {
            KeyCode::Esc | KeyCode::F(9) | KeyCode::F(10) => {
                self.menu = None;
                return;
            }
            KeyCode::Left => (m, item) = ((m + MENU_TITLES.len() - 1) % MENU_TITLES.len(), 0),
            KeyCode::Right => (m, item) = ((m + 1) % MENU_TITLES.len(), 0),
            KeyCode::Up => item = step(item, entries.len() - 1),
            KeyCode::Down => item = step(item, 1),
            KeyCode::Home => item = 0,
            KeyCode::End => item = entries.len() - 1,
            KeyCode::Char(c) => {
                if let Some(i) = MENU_TITLES.iter().position(|t| t.starts_with(c.to_ascii_uppercase())) {
                    (m, item) = (i, 0);
                }
            }
            KeyCode::Enter => {
                self.menu = None;
                if let Some((_, _, cmd)) = entries[item] {
                    self.execute(cmd, host);
                }
                return;
            }
            _ => {}
        }
        self.menu = Some((m, item));
    }

    fn panel_key(&mut self, key: KeyEvent, host: &mut dyn Host) {
        use Command as C;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let a = self.active;

        if !(alt && matches!(key.code, KeyCode::Char(_))) {
            self.search.clear();
        }
        if let KeyCode::F(n) = key.code {
            let cmd = match (n, ctrl, alt, shift) {
                (1, false, true, _) => C::Drive(LEFT),
                (2, false, true, _) => C::Drive(RIGHT),
                (3, false, true, _) => C::ExternalView,
                (4, false, true, _) => C::ExternalEdit,
                (5, false, true, _) => C::Pack,
                (6, false, true, _) => C::Unpack,
                (7, false, true, _) => C::Find,
                (8, false, true, _) => C::History,
                (10, false, true, _) => C::Tree,
                (1, true, ..) => C::TogglePanel(LEFT),
                (2, true, ..) => C::TogglePanel(RIGHT),
                (3..=7, true, ..) => C::SetSort(a, SortMode::ALL[n as usize - 3]),
                (4, _, _, true) | (16, ..) => C::NewFile,
                (9, false, true, _) => C::Lines,
                (9, _, _, true) | (21, ..) => C::SaveSetup,
                (1, ..) => C::Help,
                (2, ..) => C::UserMenu,
                (3, ..) => C::View,
                (4, ..) => C::Edit,
                (5, ..) => C::Copy,
                (6, ..) => C::Move,
                (7, ..) => C::MkDir,
                (8, ..) => C::Delete,
                (9, ..) => C::Menu,
                (10, ..) => C::Quit,
                _ => return,
            };
            return self.execute(cmd, host);
        }
        if ctrl {
            let cmd = match key.code {
                KeyCode::Char('o') => C::UserScreen,
                KeyCode::Char('p') => C::ToggleInactive,
                KeyCode::Char('u') => C::Swap,
                KeyCode::Char('b') => C::ToggleKeyBar,
                KeyCode::Char('r') => C::Reread,
                KeyCode::Char('h') => C::ToggleHidden,
                KeyCode::Char('s') => C::DirSizes,
                KeyCode::Char('a') => C::Attributes,
                KeyCode::Char('q' | 'l') => {
                    let want = if key.code == KeyCode::Char('q') {
                        ViewMode::QuickView
                    } else {
                        ViewMode::Info
                    };
                    let other = 1 - a;
                    let view = if self.panels[other].view == want {
                        ViewMode::Full
                    } else {
                        want
                    };
                    C::SetView(other, view)
                }
                KeyCode::Char('t') => return self.toggle_and_advance(),
                KeyCode::Char('e') => return self.cmd.recall(-1),
                KeyCode::Char('x') => return self.cmd.recall(1),
                KeyCode::Char('j') | KeyCode::Enter => return self.insert_name(),
                KeyCode::Char('\\' | '4') => {
                    let root = self.panel().path.ancestors().last().map(Path::to_path_buf);
                    if let Some(root) = root {
                        self.chdir(a, root, None);
                    }
                    return;
                }
                KeyCode::PageUp => return self.go_up(),
                KeyCode::PageDown => return self.open_current(host),
                _ => return,
            };
            return self.execute(cmd, host);
        }
        if alt {
            match key.code {
                KeyCode::Char(c) => {
                    let mut next = self.search.clone();
                    next.push(c);
                    if self.panels[a].quick_search(&next) {
                        self.search = next;
                    }
                }
                KeyCode::Enter => self.insert_name(),
                _ => {}
            }
            return;
        }
        if self.panel().view == ViewMode::Tree && self.cmd.is_empty() && self.tree_panel_key(key.code) {
            return;
        }
        let rows = self.areas[a]
            .height
            .saturating_sub(if self.options.mini_status { 5 } else { 3 })
            .max(1) as isize;
        let brief = self.panel().view == ViewMode::Brief;
        let typing = !self.cmd.is_empty();
        match key.code {
            KeyCode::Up => self.panels[a].move_cursor(-1),
            KeyCode::Down => self.panels[a].move_cursor(1),
            KeyCode::Left if typing => self.cmd.move_cursor(-1),
            KeyCode::Right if typing => self.cmd.move_cursor(1),
            KeyCode::Left => self.panels[a].move_cursor(if brief { -rows } else { -rows + 1 }),
            KeyCode::Right => self.panels[a].move_cursor(if brief { rows } else { rows - 1 }),
            KeyCode::PageUp => self.panels[a].move_cursor(-rows),
            KeyCode::PageDown => self.panels[a].move_cursor(rows),
            KeyCode::Home => self.panels[a].move_cursor(isize::MIN / 2),
            KeyCode::End => self.panels[a].move_cursor(isize::MAX / 2),
            KeyCode::Tab | KeyCode::BackTab => {
                if self.visible[1 - a] {
                    self.active = 1 - a;
                }
            }
            KeyCode::Insert => self.toggle_and_advance(),
            KeyCode::Enter if typing => {
                let line = self.cmd.submit();
                self.run_command(&line, host);
            }
            KeyCode::Enter => self.open_current(host),
            KeyCode::Esc => {
                self.cmd.clear();
                self.pending_esc = true;
            }
            KeyCode::Backspace => self.cmd.backspace(),
            KeyCode::Delete => self.cmd.delete(),
            KeyCode::Char('+') if !typing => self.execute(C::SelectGroup, host),
            KeyCode::Char('-') if !typing => self.execute(C::UnselectGroup, host),
            KeyCode::Char('*') if !typing => self.execute(C::Invert, host),
            KeyCode::Char(c) => self.cmd.insert(&c.to_string()),
            _ => {}
        }
    }

    fn toggle_and_advance(&mut self) {
        let p = &mut self.panels[self.active];
        p.toggle_current();
        p.move_cursor(1);
    }

    fn insert_name(&mut self) {
        if let Some(e) = self.panel().current() {
            let name = format!("{} ", quote(&e.name));
            self.cmd.insert(&name);
        }
    }

    /// In a Tree panel the cursor steers the other panel, as in NC.
    fn tree_panel_key(&mut self, code: KeyCode) -> bool {
        let a = self.active;
        let Some(tree) = self.trees[a].as_mut() else {
            return false;
        };
        match code {
            KeyCode::Up => tree.move_cursor(-1),
            KeyCode::Down => tree.move_cursor(1),
            KeyCode::PageUp => tree.move_cursor(-10),
            KeyCode::PageDown => tree.move_cursor(10),
            KeyCode::Home => tree.cursor = 0,
            KeyCode::End => tree.cursor = tree.nodes.len() - 1,
            KeyCode::Right => tree.open(self.fs.as_ref(), tree.cursor),
            KeyCode::Left => tree.close(),
            KeyCode::Enter => {
                let path = tree.current().to_path_buf();
                self.panels[a].view = ViewMode::Full;
                self.chdir(a, path, None);
                return true;
            }
            _ => return false,
        }
        let path = tree.current().to_path_buf();
        self.panels[a].path = path.clone();
        self.panels[a].archive = None;
        self.reload_panel(a);
        self.chdir(1 - a, path, None);
        true
    }

    pub fn handle_mouse(&mut self, m: MouseEvent, host: &mut dyn Host) {
        if self.dialog.is_some() || !matches!(self.screen, Screen::Panels) {
            let code = match m.kind {
                MouseEventKind::ScrollUp => KeyCode::Up,
                MouseEventKind::ScrollDown => KeyCode::Down,
                _ => return,
            };
            return self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), host);
        }
        let at = (m.column, m.row).into();
        match m.kind {
            MouseEventKind::ScrollUp => self.panels[self.active].move_cursor(-3),
            MouseEventKind::ScrollDown => self.panels[self.active].move_cursor(3),
            MouseEventKind::Down(button) => {
                if m.row == 0 {
                    let title = (m.column.saturating_sub(2) / 12) as usize;
                    self.menu = Some((title.min(MENU_TITLES.len() - 1), 0));
                    return;
                }
                self.menu = None;
                if self.key_bar_area.contains(at) {
                    let n = (m.column as u32 * 10 / self.key_bar_area.width.max(1) as u32) as u8 + 1;
                    return self.handle_key(KeyEvent::new(KeyCode::F(n.min(10)), KeyModifiers::NONE), host);
                }
                let Some(i) = (0..2).find(|&i| self.visible[i] && self.areas[i].contains(at)) else {
                    return;
                };
                self.active = i;
                let Some(index) = crate::ui::entry_at(self, i, m.column, m.row) else {
                    return;
                };
                self.panels[i].cursor = index;
                if button == MouseButton::Right {
                    self.panels[i].toggle_current();
                } else if button == MouseButton::Left {
                    let double = self
                        .last_click
                        .is_some_and(|(t, p, n)| p == i && n == index && t.elapsed().as_millis() < 500);
                    self.last_click = (!double).then(|| (Instant::now(), i, index));
                    if double {
                        self.open_current(host);
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn dirs_home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}
