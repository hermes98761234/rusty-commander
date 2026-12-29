//! Commands and dialogs: how the UI invokes the application's use cases.

use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rc_application::{
    archive_children, delete, dir_size, find_files, largest_files, merge, split, sync_plan, transfer, FindQuery,
    OpError, Transfer,
};
use rc_domain::{
    differing, expand_placeholders, parse_menu, table_lines, ArchiveLocation, Preview, TextBuffer, ViewMode,
};
use rc_infrastructure::{mail, open_serial, print, quote, Settings, TempDir};

use crate::app::{file_name, Action, App, Dialog, Host, Pick, Screen};
use crate::command::{Command, HELP, LEFT, MENU_TITLES, RIGHT};
use crate::disks::DiskOp;
use crate::theme::{Theme, ELEMENTS};
use crate::views::{Editor, Tree, Viewer};

const VIEW_LIMIT: usize = 16 << 20;
const EDIT_LIMIT: usize = 8 << 20;

const DEFAULT_MENU: &str = "\
# User menu (F2). `k: Title`, then indented commands.
# !.! = file name   ! = name without extension   !\\ = directory
l: List files
    ls -la
g: Git status
    git status
";

const DEFAULT_EXT: &str = "\
# Extension file: `mask: command`, first match runs on Enter.
# *.txt: nano !.!
# *.mp4;*.mkv: mpv !.!
";

impl App {
    /// Whether a menu item gets a check mark.
    pub fn is_checked(&self, command: Command) -> bool {
        use Command as C;
        let o = self.options;
        match command {
            C::SetView(side, v) => self.panels[side].view == v,
            C::SetSort(side, m) => self.panels[side].sort == m,
            C::ToggleHidden => self.panel().show_hidden,
            C::ToggleKeyBar => o.key_bar,
            C::ToggleMiniStatus => o.mini_status,
            C::ToggleClock => o.clock,
            C::ToggleConfirmDelete => o.confirm_delete,
            C::ToggleConfirmOverwrite => o.confirm_overwrite,
            C::ToggleConfirmExit => o.confirm_exit,
            C::ToggleAutoMenus => o.auto_menus,
            C::TogglePathPrompt => o.path_prompt,
            C::ToggleHalfHeight => o.half_height,
            _ => false,
        }
    }

    pub fn execute(&mut self, command: Command, host: &mut dyn Host) {
        use Command as C;
        let a = self.active;
        match command {
            C::Help => self.message("Help", HELP),
            C::Menu => self.menu = Some((if a == LEFT { 0 } else { MENU_TITLES.len() - 1 }, 0)),
            C::Quit => {
                if self.options.confirm_exit {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Quit".into(),
                        text: "Do you want to quit Rusty Commander?".into(),
                        then: Action::Quit,
                    });
                } else {
                    self.quit = true;
                }
            }
            C::View => self.view(host),
            C::Edit => {
                if let Some(loc) = self.panel().archive.clone() {
                    return self.edit_in_archive(loc, host);
                }
                if let Some(e) = self.panel().current().filter(|e| !e.is_dir) {
                    let path = self.panel().path.join(&e.name);
                    self.edit(path);
                }
            }
            C::NewFile => {
                if !self.not_in_archive() {
                    self.input("Edit new file", "File name:", "", Action::NewFile);
                }
            }
            C::Copy => self.ask_transfer(false),
            C::Move => self.ask_transfer(true),
            C::MkDir => {
                if self.panel().archive.is_none() || !self.read_only_archive() {
                    self.input("Make directory", "Create the directory:", "", Action::MkDir);
                }
            }
            C::Delete => {
                if let Some(from) = self.panel().archive.clone() {
                    if self.read_only_archive() {
                        return;
                    }
                    let paths: Vec<String> = self
                        .panel()
                        .targets()
                        .iter()
                        .map(|e| join_inner(&from.inner, &e.name))
                        .collect();
                    if !paths.is_empty() {
                        self.dialog = Some(Dialog::Confirm {
                            title: "Delete".into(),
                            text: format!("Delete {} item(s) from the archive?", paths.len()),
                            then: Action::ArchiveDelete { from, paths },
                        });
                    }
                    return;
                }
                let targets = self.target_paths();
                if targets.is_empty() {
                    return;
                }
                if self.options.confirm_delete {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Delete".into(),
                        text: format!(
                            "Delete {}?\nDirectories are deleted with everything inside.",
                            describe(&targets)
                        ),
                        then: Action::Delete(targets),
                    });
                } else {
                    self.perform(Action::Delete(targets), String::new(), host);
                }
            }
            C::UserMenu => self.user_menu(),
            C::Drive(side) => {
                let items = self.fs.volumes().iter().map(|p| p.display().to_string()).collect();
                self.list("Change drive", items, 0, Pick::Drive(side));
            }
            C::Find => self.input("Find file", "File mask:", "*.*", Action::FindMask),
            C::History => {
                let items = self.cmd.history().to_vec();
                if items.is_empty() {
                    self.message("History", "No commands yet.");
                } else {
                    let last = items.len() - 1;
                    self.list("History", items, last, Pick::History);
                }
            }
            C::Tree => self.dialog = Some(Dialog::Tree(Tree::new(self.fs.as_ref(), &self.panel().path))),
            C::Pack => {
                if self.not_in_archive() {
                    return;
                }
                let names: Vec<String> = self.panel().targets().into_iter().map(|e| e.name).collect();
                let Some(first) = names.first() else { return };
                let stem = first.rsplit_once('.').map_or(first.as_str(), |s| s.0);
                let stem = if stem.is_empty() { first } else { stem };
                let target = self.other().path.join(format!("{stem}.zip"));
                self.input(
                    "Pack",
                    "Pack to (.zip .tar.gz .tar.xz .7z ...):",
                    &target.to_string_lossy(),
                    Action::Pack(names),
                );
            }
            C::Unpack => {
                let loc = if let Some(loc) = self.panel().archive.clone() {
                    Some((loc, self.panel().targets().into_iter().map(|e| e.name).collect()))
                } else {
                    let zip = self
                        .panel()
                        .current()
                        .filter(|e| !e.is_dir && self.archiver.handles(&e.name));
                    let zip = zip.map(|e| self.panel().path.join(&e.name));
                    zip.and_then(|file| {
                        let items = self.archiver.list(&file).map_err(|e| self.error(e)).ok()?;
                        let names = archive_children(&items, "").into_iter().map(|e| e.name).collect();
                        Some((
                            ArchiveLocation {
                                file,
                                inner: String::new(),
                            },
                            names,
                        ))
                    })
                };
                if let Some((from, names)) = loc {
                    let dest = self.other().path.to_string_lossy().into_owned();
                    self.input(
                        "Unpack",
                        "Extract to:",
                        &dest,
                        Action::Unpack {
                            from,
                            names,
                            move_files: false,
                        },
                    );
                }
            }
            C::Split => {
                if self.not_in_archive() {
                    return;
                }
                if let Some(e) = self.panel().current().filter(|e| !e.is_dir) {
                    let path = self.panel().path.join(&e.name);
                    self.input(
                        "Split",
                        "Part size in KB (written to the other panel):",
                        "1440",
                        Action::Split(path),
                    );
                }
            }
            C::Merge => {
                if self.not_in_archive() {
                    return;
                }
                if let Some(e) = self.panel().current().filter(|e| !e.is_dir) {
                    let first = self.panel().path.join(&e.name);
                    let dest = self.other().path.clone();
                    host.begin("Merging");
                    let result = merge(self.fs.as_ref(), &first, &dest, host);
                    self.finish(result.map(|n| format!("{n} parts merged.")));
                }
            }
            C::Attributes => {
                if self.not_in_archive() {
                    return;
                }
                let targets = self.target_paths();
                if let Some(first) = targets.first().and_then(|p| self.fs.stat(p)) {
                    self.dialog = Some(Dialog::Attributes {
                        targets,
                        mode: first.mode,
                        readonly: first.readonly,
                        touch: false,
                        sel: 0,
                    });
                }
            }
            C::SelectGroup => self.input("Select", "Select files:", "*.*", Action::Select(true)),
            C::UnselectGroup => self.input("Unselect", "Unselect files:", "*.*", Action::Select(false)),
            C::Invert => self.panels[a].invert_selection(),
            C::Swap => {
                self.panels.swap(LEFT, RIGHT);
                self.trees.swap(LEFT, RIGHT);
            }
            C::UserScreen => host.user_screen(),
            C::ToggleInactive => self.visible[1 - a] = !self.visible[1 - a],
            C::TogglePanel(side) => {
                self.visible[side] = !self.visible[side];
                if !self.visible[self.active] && self.visible[1 - self.active] {
                    self.active = 1 - self.active;
                }
            }
            C::Compare => {
                let left = self.panels[LEFT].entries().to_vec();
                let right = self.panels[RIGHT].entries().to_vec();
                let l = differing(&left, &right);
                let r = differing(&right, &left);
                if l.is_empty() && r.is_empty() {
                    self.message("Compare", "The directories have the same files.");
                }
                self.panels[LEFT].set_selection(l);
                self.panels[RIGHT].set_selection(r);
            }
            C::DirSizes => {
                if self.panel().archive.is_some() {
                    return;
                }
                let dirs: Vec<_> = self
                    .panel()
                    .entries()
                    .iter()
                    .filter(|e| e.is_dir && !e.is_parent())
                    .map(|e| e.name.clone())
                    .collect();
                host.begin("Counting directory sizes (Esc stops)");
                for name in dirs {
                    let path = self.panel().path.join(&name);
                    let Some((bytes, _)) = dir_size(self.fs.as_ref(), &path, host) else {
                        break;
                    };
                    self.panels[a].set_dir_size(&name, bytes);
                }
            }
            C::EditMenu => self.edit_config("rcmd.mnu", DEFAULT_MENU),
            C::EditExtensions => self.edit_config("rcmd.ext", DEFAULT_EXT),
            C::Filter(side) => {
                let current = self.panels[side].filter.clone();
                self.input(
                    "Filter",
                    "Show only files matching (empty = all):",
                    &current,
                    Action::Filter(side),
                );
            }
            C::SetView(side, view) => {
                self.visible[side] = true;
                self.panels[side].view = view;
                self.trees[side] =
                    (view == ViewMode::Tree).then(|| Tree::new(self.fs.as_ref(), &self.panels[side].path));
            }
            C::SetSort(side, sort) => {
                self.panels[side].sort = sort;
                self.reload_panel(side);
            }
            C::Reread => self.reload(),
            C::ToggleHidden => {
                let show = !self.panel().show_hidden;
                for p in &mut self.panels {
                    p.show_hidden = show;
                }
                self.reload();
            }
            C::ToggleKeyBar => self.options.key_bar = !self.options.key_bar,
            C::ToggleMiniStatus => self.options.mini_status = !self.options.mini_status,
            C::ToggleClock => self.options.clock = !self.options.clock,
            C::ToggleConfirmDelete => self.options.confirm_delete = !self.options.confirm_delete,
            C::ToggleConfirmOverwrite => self.options.confirm_overwrite = !self.options.confirm_overwrite,
            C::ToggleConfirmExit => self.options.confirm_exit = !self.options.confirm_exit,
            C::SaveSetup => self.save_setup(),
            C::Sync => self.ask_sync(host),
            C::FormatDisk => self.pick_disk(DiskOp::Format),
            C::CopyDisk => self.pick_disk(DiskOp::CopyFrom),
            C::LabelDisk => self.pick_disk(DiskOp::Label),
            C::Terminal => {
                let device = if cfg!(windows) { "COM1" } else { "/dev/ttyUSB0" };
                let prompt = "Serial device and speed (Ctrl+] leaves the terminal):";
                self.input("Terminal", prompt, &format!("{device} 115200"), Action::Terminal);
            }
            C::EditColours => self.dialog = Some(Dialog::Colours { sel: 0 }),
            C::Lines => {
                self.rows = if self.rows == 25 { 50 } else { 25 };
                host.resize_window(self.rows);
            }
            C::Mail => self.send_by_mail(),
            C::Link => match self.link.host() {
                Some(name) => {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Commander Link".into(),
                        text: format!("Disconnect from {name}?"),
                        then: Action::LinkDisconnect,
                    })
                }
                None => self.input(
                    "Commander Link",
                    "Link over SSH to (user@host):",
                    "",
                    Action::LinkConnect,
                ),
            },
            C::Cleanup => {
                let dir = self.panel().path.clone();
                host.begin("Looking for large files (Esc stops)");
                let found = largest_files(self.fs.as_ref(), &dir, 100, host);
                if found.is_empty() {
                    return self.message("Disk cleanup", "No files here.");
                }
                let items = found
                    .iter()
                    .map(|(size, p)| format!("{size:>14}  {}", p.strip_prefix(&dir).unwrap_or(p).display()))
                    .collect();
                let paths = found.into_iter().map(|f| f.1).collect();
                self.list(
                    "Largest files: Enter goes there, F8 deletes",
                    items,
                    0,
                    Pick::Found(paths),
                );
            }
            C::SystemInfo => self.system_info(),
            C::Print => self.ask_print(host),
            C::ExternalView => self.external(true, host),
            C::ExternalEdit => self.external(false, host),
            C::Colours => {
                let items = Theme::ALL.iter().map(|t| t.label().to_string()).collect();
                let current = Theme::ALL.iter().position(|t| *t == self.theme).unwrap_or(0);
                self.list("Colours", items, current, Pick::Colour);
            }
            C::ToggleAutoMenus => self.options.auto_menus = !self.options.auto_menus,
            C::TogglePathPrompt => self.options.path_prompt = !self.options.path_prompt,
            C::ToggleHalfHeight => self.options.half_height = !self.options.half_height,
            C::SetViewerProgram => {
                let now = self.viewer_program.clone();
                self.input(
                    "External viewer",
                    "Command for Alt+F3 (empty = system):",
                    &now,
                    Action::ViewerProgram,
                );
            }
            C::SetEditorProgram => {
                let now = self.editor_program.clone();
                self.input(
                    "External editor",
                    "Command for Alt+F4 (empty = system):",
                    &now,
                    Action::EditorProgram,
                );
            }
        }
    }

    fn save_setup(&mut self) {
        let mut s = Settings::default();
        for (key, p) in ["left", "right"].into_iter().zip(&self.panels) {
            s.set(&format!("{key}.view"), p.view.label());
            s.set(&format!("{key}.sort"), p.sort.label());
        }
        s.set("right.path", self.panels[RIGHT].path.display());
        s.set("show_hidden", self.panels[LEFT].show_hidden);
        let o = self.options;
        s.set("key_bar", o.key_bar);
        s.set("mini_status", o.mini_status);
        s.set("clock", o.clock);
        s.set("confirm_delete", o.confirm_delete);
        s.set("confirm_overwrite", o.confirm_overwrite);
        s.set("confirm_exit", o.confirm_exit);
        s.set("auto_menus", o.auto_menus);
        s.set("path_prompt", o.path_prompt);
        s.set("half_height", o.half_height);
        s.set("rows", self.rows.to_string());
        s.set("colours", self.theme.label());
        for i in 0..ELEMENTS.len() {
            if let Some(v) = self.palette.encode(i) {
                s.set(&format!("colour.{i}"), v);
            }
        }
        s.set("viewer", &self.viewer_program);
        s.set("editor", &self.editor_program);
        match s.save(&self.config) {
            Ok(()) => self.message("Save setup", "Setup saved."),
            Err(e) => self.error(e),
        }
    }

    /// Reports and returns true when the panel is inside an archive that cannot be changed
    /// this way. Writable formats allow delete, add, make directory and edit.
    fn read_only_archive(&mut self) -> bool {
        let Some(a) = self.panel().archive.clone() else {
            return false;
        };
        let locked = !self.archiver.writable(&file_name(&a.file));
        if locked {
            self.error("This archive format cannot be changed. Copy the files out with F5.");
        }
        locked
    }

    /// For operations that have no meaning inside any archive.
    fn not_in_archive(&mut self) -> bool {
        let inside = self.panel().archive.is_some();
        if inside {
            self.error("Not available inside an archive. Copy the files out with F5.");
        }
        inside
    }

    fn target_paths(&self) -> Vec<PathBuf> {
        let p = self.panel();
        p.targets().iter().map(|e| p.path.join(&e.name)).collect()
    }

    fn ask_transfer(&mut self, move_files: bool) {
        if let Some(from) = self.panel().archive.clone() {
            if move_files && self.read_only_archive() {
                return;
            }
            let names = self.panel().targets().into_iter().map(|e| e.name).collect::<Vec<_>>();
            if !names.is_empty() {
                let dest = self.other().path.to_string_lossy().into_owned();
                let title = if move_files { "Move out of archive" } else { "Copy" };
                self.input(
                    title,
                    "Extract to:",
                    &dest,
                    Action::Unpack {
                        from,
                        names,
                        move_files,
                    },
                );
            }
            return;
        }
        let sources = self.target_paths();
        if sources.is_empty() {
            return;
        }
        if let Some(to) = self.other().archive.clone() {
            let base = self.panel().path.clone();
            if !self.archiver.writable(&file_name(&to.file)) || self.remote_dir(&base).is_some() {
                return self.error("Only local files can go into ZIP and TAR archives.");
            }
            let names: Vec<String> = self.panel().targets().into_iter().map(|e| e.name).collect();
            if move_files {
                // Sources are deleted afterwards, so everything in them must really get stored.
                if sources.iter().any(|s| to.file.starts_with(s)) || !sources.iter().all(|s| self.only_plain(s)) {
                    return self
                        .error("These contain links, special files or the archive itself: copy them instead.");
                }
                self.dialog = Some(Dialog::Confirm {
                    title: "Move".into(),
                    text: format!("Move {} into {}?", describe(&sources), file_name(&to.file)),
                    then: Action::ArchiveMoveIn {
                        sources,
                        base,
                        names,
                        to,
                    },
                });
                return;
            }
            self.dialog = Some(Dialog::Confirm {
                title: "Copy".into(),
                text: format!(
                    "Add {} to {}?\nFiles of the same name are replaced.",
                    describe(&sources),
                    file_name(&to.file)
                ),
                then: Action::ArchiveAdd { base, names, to },
            });
            return;
        }
        // Same directory in both panels: offer the name itself, for rename / duplicate.
        let dest = if sources.len() == 1 && self.other().path == self.panel().path {
            file_name(&sources[0])
        } else {
            self.other().path.to_string_lossy().into_owned()
        };
        let title = if move_files { "Rename or move" } else { "Copy" };
        let prompt = format!("{title} {} to:", describe(&sources));
        self.input(title, prompt, &dest, Action::Transfer { sources, move_files });
    }

    /// Shows the outcome of an operation and refreshes both panels.
    fn finish(&mut self, result: Result<String, OpError>) {
        self.reload();
        match result {
            Ok(text) if text.is_empty() => {}
            Ok(text) => self.message("Done", text),
            Err(e) => self.error(e),
        }
    }

    fn view(&mut self, host: &mut dyn Host) {
        let Some(e) = self.panel().current().filter(|e| !e.is_parent()).cloned() else {
            return;
        };
        if e.is_dir {
            // F3 on a directory reports its size, as NC did.
            if self.panel().archive.is_none() {
                let path = self.panel().path.join(&e.name);
                host.begin("Counting (Esc stops)");
                if let Some((bytes, files)) = dir_size(self.fs.as_ref(), &path, host) {
                    self.panels[self.active].set_dir_size(&e.name, bytes);
                    self.message("Directory size", format!("{}\n{files} files, {bytes} bytes", e.name));
                }
            }
            return;
        }
        let Some((path, _temp)) = self.local_copy(&e.name, host) else {
            return;
        };
        match self.fs.read(&path, VIEW_LIMIT) {
            Ok((data, truncated)) => {
                let preview = (!truncated).then(|| self.viewers.preview(&e.name, &data)).flatten();
                let mut viewer = Viewer::new(e.name, data, truncated);
                match preview {
                    Some(Ok(p)) => viewer.set_preview(p),
                    Some(Err(why)) => viewer.title = format!("{} (shown raw: {why})", viewer.title),
                    None => {}
                }
                self.screen = Screen::Viewer(Box::new(viewer));
            }
            Err(err) => self.error(format!("{}: {err}", e.name)),
        }
    }

    /// The path of a panel entry, extracted to a private directory when it is in an archive.
    fn local_copy(&mut self, name: &str, host: &mut dyn Host) -> Option<(PathBuf, Option<TempDir>)> {
        let Some(loc) = self.panel().archive.clone() else {
            return Some((self.panel().path.join(name), None));
        };
        let temp = TempDir::new().map_err(|e| self.error(e)).ok()?;
        host.begin("Extracting");
        let names = [name.to_string()];
        self.archiver
            .extract(&loc.file, &loc.inner, &names, temp.path(), host)
            .map_err(|e| self.error(e))
            .ok()?;
        Some((temp.path().join(name), Some(temp)))
    }

    fn edit_in_archive(&mut self, loc: ArchiveLocation, host: &mut dyn Host) {
        if self.read_only_archive() {
            return;
        }
        let Some(e) = self.panel().current().filter(|e| !e.is_dir).cloned() else {
            return;
        };
        let Some((path, Some(temp))) = self.local_copy(&e.name, host) else {
            return;
        };
        self.edit(path);
        if let Screen::Editor(editor) = &mut self.screen {
            editor.back = Some((loc, temp));
        }
    }

    /// True when a tree holds only regular files and directories.
    fn only_plain(&self, path: &Path) -> bool {
        match self.fs.stat(path) {
            Some(e) if e.is_link => false,
            Some(e) if e.is_dir => self
                .fs
                .list(path)
                .is_ok_and(|l| l.iter().all(|c| self.only_plain(&path.join(&c.name)))),
            Some(_) => std::fs::metadata(path).map_or(true, |m| m.is_file()),
            None => false,
        }
    }

    fn ask_sync(&mut self, host: &mut dyn Host) {
        let (a, b) = (self.panels[LEFT].path.clone(), self.panels[RIGHT].path.clone());
        if self.panels.iter().any(|p| p.archive.is_some()) || self.fs.same(&a, &b) {
            return self.error("Show two different directories in the panels first.");
        }
        if a.starts_with(&b) || b.starts_with(&a) {
            return self.error("One directory is inside the other.");
        }
        host.begin("Comparing (Esc stops)");
        let Some(plan) = sync_plan(self.fs.as_ref(), &a, &b, host) else {
            return;
        };
        if plan.is_empty() {
            return self.message("Synchronise", "Both directories are up to date.");
        }
        let to_right = plan.iter().filter(|(_, to)| to.starts_with(&b)).count();
        self.dialog = Some(Dialog::Confirm {
            title: "Synchronise".into(),
            text: format!(
                "Copy {to_right} file(s) to the right and {} to the left?\nOlder versions are overwritten; nothing is deleted.",
                plan.len() - to_right
            ),
            then: Action::Sync(plan),
        });
    }

    fn system_info(&mut self) {
        let mut text = format!(
            "Rusty Commander {}\nSystem: {} {}\nProcessors: {}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::thread::available_parallelism().map_or(1, usize::from),
        );
        if let Some(host) = self.link.host() {
            text += &format!("Linked to: {host}\n");
        }
        text += "\nVolume: MB free of MB total\n";
        for v in self.fs.volumes().into_iter().take(12) {
            if let Some((free, total)) = self.fs.space(&v).filter(|s| s.1 > 0) {
                text += &format!("{}: {} of {}\n", v.display(), free >> 20, total >> 20);
            }
        }
        self.message("System information", text.trim_end());
    }

    fn send_by_mail(&mut self) {
        if self.not_in_archive() {
            return;
        }
        let dir = self.panel().path.clone();
        if self.remote_dir(&dir).is_some() {
            return self.error("Copy the files to this machine first.");
        }
        let targets = self.panel().targets();
        if targets.is_empty() {
            return;
        }
        if targets.iter().any(|e| e.is_dir) {
            return self.error("A folder cannot be attached. Pack it first (Alt+F5).");
        }
        let files: Vec<PathBuf> = targets.iter().map(|e| dir.join(&e.name)).collect();
        match mail(&files) {
            Ok(()) => self.message("Mail", "A draft was opened in your mail program."),
            Err(e) => self.error(e),
        }
    }

    fn ask_print(&mut self, host: &mut dyn Host) {
        let Some(e) = self.panel().current().filter(|e| !e.is_dir).cloned() else {
            return;
        };
        let Some((path, _temp)) = self.local_copy(&e.name, host) else {
            return;
        };
        match self.fs.read(&path, VIEW_LIMIT) {
            Ok((_, true)) => self.error("File is too large to print (16 MB)."),
            Ok((data, false)) => {
                let data = match self.viewers.preview(&e.name, &data) {
                    Some(Ok(Preview::Table(rows))) => table_lines(&rows).join("\n").into_bytes(),
                    Some(Ok(Preview::Text(t))) => t.into_bytes(),
                    Some(Ok(Preview::Image { .. })) => return self.error("Pictures cannot be printed."),
                    _ => data,
                };
                self.confirm_print(&e.name, data);
            }
            Err(err) => self.error(format!("{}: {err}", e.name)),
        }
    }

    fn confirm_print(&mut self, name: &str, data: Vec<u8>) {
        self.dialog = Some(Dialog::Confirm {
            title: "Print".into(),
            text: format!("Send \"{name}\" to the default printer?"),
            then: Action::Print(data),
        });
    }

    /// Alt+F3 / Alt+F4.
    fn external(&mut self, view: bool, host: &mut dyn Host) {
        let Some(e) = self.panel().current().filter(|e| !e.is_dir).cloned() else {
            return;
        };
        if self.not_in_archive() {
            return;
        }
        if self.remote_dir(&self.panel().path).is_some() && self.link.host().is_none() {
            return;
        }
        let (own, variable, fallback) = if view {
            (
                &self.viewer_program,
                "PAGER",
                if cfg!(windows) { "more" } else { "less" },
            )
        } else {
            (
                &self.editor_program,
                "EDITOR",
                if cfg!(windows) { "notepad" } else { "vi" },
            )
        };
        let program = Some(own.clone())
            .filter(|p| !p.is_empty())
            .or_else(|| std::env::var(variable).ok().filter(|p| !p.is_empty()))
            .unwrap_or_else(|| fallback.to_string());
        // `more` reads a redirected file; everything else takes it as an argument.
        let line = if program == "more" {
            format!("more < {}", quote(&e.name))
        } else {
            format!("{program} {}", quote(&e.name))
        };
        self.run_command(&line, host);
    }

    pub fn edit(&mut self, path: PathBuf) {
        let text = if self.fs.stat(&path).is_none() {
            String::new()
        } else {
            match self.fs.read(&path, EDIT_LIMIT) {
                Ok((_, true)) => return self.error("File is too large for the editor (8 MB)."),
                Ok((data, false)) => match String::from_utf8(data) {
                    Ok(t) => t,
                    // Saving a lossy decode would corrupt the file.
                    Err(_) => return self.error("Not a UTF-8 text file; view it with F3."),
                },
                Err(e) => return self.error(format!("{}: {e}", path.display())),
            }
        };
        let buffer = TextBuffer::new(&text);
        self.screen = Screen::Editor(Box::new(Editor {
            path,
            buffer,
            top: 0,
            left: 0,
            needle: String::new(),
            back: None,
            height: 1,
        }));
    }

    fn edit_config(&mut self, name: &str, template: &str) {
        let path = self.config.join(name);
        if !path.exists() {
            if let Err(e) = std::fs::create_dir_all(&self.config).and_then(|()| std::fs::write(&path, template)) {
                return self.error(e);
            }
        }
        self.edit(path);
    }

    pub fn user_menu(&mut self) {
        // A menu in the panel's directory wins over the global one, as `nc.mnu` did.
        let local = self.panel().path.join("rcmd.mnu");
        let global = std::fs::read_to_string(self.config.join("rcmd.mnu"));
        let (text, source) = match std::fs::read_to_string(&local) {
            Ok(t) => (t, Some(local)),
            Err(_) => (global.unwrap_or_else(|_| DEFAULT_MENU.into()), None),
        };
        let items = parse_menu(&text);
        if items.is_empty() {
            return self.message("User menu", "The menu is empty. Edit it: F9, Commands, Edit user menu.");
        }
        let lines = items.iter().map(|i| format!("{}  {}", i.hotkey, i.title)).collect();
        let title = if source.is_some() {
            "Local user menu"
        } else {
            "User menu"
        };
        self.list(title, lines, 0, Pick::UserMenu(items, source));
    }

    fn pick(&mut self, pick: Pick, index: usize, item: String, host: &mut dyn Host) {
        match pick {
            Pick::Drive(side) => self.chdir(side, PathBuf::from(item), None),
            Pick::History => self.cmd.set(&item),
            Pick::Disk(op, found) => {
                if let Some(disk) = found.get(index) {
                    self.disk_picked(op, disk.clone());
                }
            }
            Pick::Colour => self.theme = Theme::ALL.get(index).copied().unwrap_or_default(),
            Pick::Found(paths) => {
                if let Some(p) = paths.get(index) {
                    let dir = p.parent().unwrap_or(Path::new("/")).to_path_buf();
                    self.chdir(self.active, dir, Some(&file_name(p)));
                }
            }
            Pick::UserMenu(items, source) => {
                let Some(entry) = items.get(index) else { return };
                let file = self.panel().current().map_or(String::new(), |e| e.name.clone());
                let dir = self.panel().path.to_string_lossy().into_owned();
                let commands: Vec<String> = entry
                    .commands
                    .iter()
                    .map(|c| expand_placeholders(c, &file, &dir, quote))
                    .collect();
                // A menu found in a directory may come from someone else: show before running.
                match source {
                    Some(path) => {
                        self.dialog = Some(Dialog::Confirm {
                            title: "Run local menu commands?".into(),
                            text: format!("From {}:\n\n{}", path.display(), commands.join("\n")),
                            then: Action::Run(commands),
                        })
                    }
                    None => self.perform(Action::Run(commands), String::new(), host),
                }
            }
        }
    }

    /// Carries out an accepted dialog; `value` is the text of an input box.
    fn perform(&mut self, action: Action, value: String, host: &mut dyn Host) {
        let dir = self.panel().path.clone();
        match action {
            Action::Quit => self.quit = true,
            Action::ArchiveAdd { base, names, to } => {
                host.begin("Adding to archive");
                let result = self.archiver.add(&to.file, &to.inner, &base, &names, host);
                if result.is_ok() {
                    self.panels[self.active].clear_selection();
                }
                self.finish(result.map(|_| String::new()).map_err(|e| OpError::Io(to.file, e)));
            }
            Action::ArchiveDelete { from, paths } => {
                host.begin("Rewriting archive");
                let result = self.archiver.remove(&from.file, &paths, host);
                self.panels[self.active].clear_selection();
                self.finish(result.map(|()| String::new()).map_err(|e| OpError::Io(from.file, e)));
            }
            Action::Sync(plan) => {
                host.begin("Synchronising");
                let mut result = Ok(String::new());
                for (from, to) in plan {
                    if let Some(parent) = to.parent() {
                        if let Err(e) = self.fs.create_dir(parent) {
                            result = Err(OpError::Io(parent.into(), e));
                            break;
                        }
                    }
                    let sources = [from];
                    let request = Transfer {
                        sources: &sources,
                        dest: &to,
                        move_files: false,
                        confirm_overwrite: false,
                    };
                    if let Err(e) = transfer(self.fs.as_ref(), request, host) {
                        result = Err(e);
                        break;
                    }
                }
                self.finish(result);
            }
            Action::LinkConnect => {
                let name = value.trim().to_string();
                if name.is_empty() {
                    return;
                }
                let mut outcome = Ok(());
                let link = &self.link;
                host.suspend(&mut || {
                    println!("Linking to {name} ...");
                    outcome = link.connect(&name);
                });
                match outcome {
                    Ok(()) => {
                        let other = 1 - self.active;
                        self.visible[other] = true;
                        self.panels[other].view = ViewMode::Full;
                        self.chdir(other, self.link.root(), None);
                    }
                    Err(e) => self.error(e),
                }
            }
            Action::LinkDisconnect => {
                let root = self.link.root();
                let home = std::env::current_dir().unwrap_or_default();
                for i in [LEFT, RIGHT] {
                    if self.panels[i].path.starts_with(&root) {
                        self.chdir(i, home.clone(), None);
                    }
                }
                self.link.disconnect();
                self.reload();
            }
            Action::Print(data) => match print(&data) {
                Ok(()) => self.message("Print", "Sent to the printer."),
                Err(e) => self.error(e),
            },
            Action::Terminal => match open_serial(&value) {
                Ok(mut line) => {
                    if let Err(e) = host.terminal(line.as_mut(), &self.panel().path) {
                        self.error(e);
                    }
                    // A transfer may have added files.
                    self.reload();
                }
                Err(e) => self.error(e),
            },
            Action::ArchiveMoveIn {
                sources,
                base,
                names,
                to,
            } => {
                host.begin("Moving into archive");
                let result = match self.archiver.add(&to.file, &to.inner, &base, &names, host) {
                    Ok(_) => delete(self.fs.as_ref(), &sources, host).map(|_| String::new()),
                    Err(e) => Err(OpError::Io(to.file, e)),
                };
                self.panels[self.active].clear_selection();
                self.finish(result);
            }
            action @ (Action::DiskLabel(_)
            | Action::DiskFormatName(_)
            | Action::DiskFormat(..)
            | Action::DiskCopy(..)) => self.disk_action(action, &value, host),
            Action::ViewerProgram => self.viewer_program = value.trim().to_string(),
            Action::EditorProgram => self.editor_program = value.trim().to_string(),
            Action::Transfer { sources, move_files } => {
                if value.is_empty() {
                    return;
                }
                let dest = dir.join(&value);
                host.begin(if move_files { "Moving" } else { "Copying" });
                let request = Transfer {
                    sources: &sources,
                    dest: &dest,
                    move_files,
                    confirm_overwrite: self.options.confirm_overwrite,
                };
                let result = transfer(self.fs.as_ref(), request, host);
                if result.is_ok() {
                    self.panels[self.active].clear_selection();
                }
                self.finish(result.map(|r| match r.skipped {
                    0 => String::new(),
                    n => format!("{} done, {n} skipped.", r.done),
                }));
            }
            Action::Unpack {
                from,
                names,
                move_files,
            } => {
                if value.is_empty() {
                    return;
                }
                let dest = dir.join(&value);
                host.begin("Extracting");
                let result = self.archiver.extract(&from.file, &from.inner, &names, &dest, host);
                let result = result.and_then(|written| {
                    if !move_files {
                        return Ok(String::new());
                    }
                    // Delete from the archive only if every file under the names arrived.
                    let paths: Vec<String> = names.iter().map(|n| join_inner(&from.inner, n)).collect();
                    let expected = self
                        .archiver
                        .list(&from.file)?
                        .iter()
                        .filter(|i| !i.is_dir)
                        .filter(|i| {
                            paths
                                .iter()
                                .any(|p| i.path == *p || i.path.starts_with(&format!("{p}/")))
                        })
                        .count();
                    if written < expected {
                        return Ok("Some files were skipped, so the archive was left unchanged.".to_string());
                    }
                    self.archiver.remove(&from.file, &paths, host)?;
                    Ok(String::new())
                });
                self.finish(result.map_err(|e| OpError::Io(from.file, e)));
            }
            Action::Delete(targets) => {
                host.begin("Deleting");
                let result = delete(self.fs.as_ref(), &targets, host);
                self.finish(result.map(|_| String::new()));
            }
            Action::MkDir => {
                if value.is_empty() {
                    return;
                }
                if let Some(to) = self.panel().archive.clone() {
                    if value.contains(['/', '\\']) || value == ".." {
                        return self.error("Enter a plain name.");
                    }
                    let made = TempDir::new().and_then(|t| {
                        std::fs::create_dir(t.path().join(&value))?;
                        self.archiver
                            .add(&to.file, &to.inner, t.path(), std::slice::from_ref(&value), host)
                    });
                    return self.finish(made.map(|_| String::new()).map_err(|e| OpError::Io(to.file, e)));
                }
                let result = self.fs.create_dir(&dir.join(&value));
                self.reload();
                match result {
                    Ok(()) => {
                        self.panels[self.active].focus(&value);
                    }
                    Err(e) => self.error(e),
                }
            }
            Action::NewFile => {
                if !value.is_empty() {
                    self.edit(dir.join(value));
                }
            }
            Action::Select(on) => self.panels[self.active].select_mask(&value, on),
            Action::Filter(side) => {
                self.panels[side].filter = value;
                self.reload_panel(side);
            }
            Action::FindMask => self.input(
                "Find file",
                "Containing text (empty = any):",
                "",
                Action::FindText(value),
            ),
            Action::FindText(mask) => {
                host.begin("Searching (Esc stops)");
                let hits = find_files(self.fs.as_ref(), &dir, &FindQuery { mask, text: value }, host);
                if hits.is_empty() {
                    return self.message("Find file", "No files found.");
                }
                let items = hits
                    .iter()
                    .map(|p| p.strip_prefix(&dir).unwrap_or(p).display().to_string())
                    .collect();
                self.list("Found files", items, 0, Pick::Found(hits));
            }
            Action::Pack(names) => {
                let target = dir.join(&value);
                host.begin("Packing");
                let result = self.archiver.pack(&target, &dir, &names, host);
                self.finish(result.map(|_| String::new()).map_err(|e| OpError::Io(target, e)));
            }
            Action::Split(file) => {
                let Some(size) = value.trim().parse::<u64>().ok().and_then(|k| k.checked_mul(1024)) else {
                    return self.error("Enter the size as a number of kilobytes.");
                };
                let dest = self.other().path.clone();
                host.begin("Splitting");
                let result = split(self.fs.as_ref(), &file, &dest, size, host);
                self.finish(result.map(|n| format!("{n} parts written.")));
            }
            Action::Run(commands) => {
                for c in commands {
                    self.run_command(&c, host);
                }
            }
            Action::ViewerSearch => {
                if let Screen::Viewer(v) = &mut self.screen {
                    v.needle = value;
                    if !v.search(false) {
                        self.message("Search", "Text not found.");
                    }
                }
            }
            Action::EditorSearch => {
                if let Screen::Editor(e) = &mut self.screen {
                    e.needle = value;
                    if !e.buffer.find(&e.needle) {
                        self.message("Search", "Text not found.");
                    }
                }
            }
            Action::ReplaceFrom => self.input("Replace", "Replace with:", "", Action::ReplaceTo(value)),
            Action::ReplaceTo(from) => {
                if let Screen::Editor(e) = &mut self.screen {
                    let n = e.buffer.replace_all(&from, &value);
                    self.message("Replace", format!("{n} replaced. Ctrl+Z undoes."));
                }
            }
            Action::EditorSave => {
                if self.save_editor() {
                    self.screen = Screen::Panels;
                    self.reload();
                }
            }
            Action::EditorDiscard => {
                self.screen = Screen::Panels;
                self.reload();
            }
        }
    }

    pub fn save_editor(&mut self) -> bool {
        let Screen::Editor(e) = &mut self.screen else {
            return false;
        };
        match self.fs.write(&e.path, e.buffer.contents().as_bytes()) {
            Ok(()) => {
                if let Some((loc, temp)) = &e.back {
                    let names = [file_name(&e.path)];
                    let added = self
                        .archiver
                        .add(&loc.file, &loc.inner, temp.path(), &names, &mut Silent);
                    if let Err(err) = added {
                        self.error(format!("Not saved into the archive: {err}"));
                        return false;
                    }
                }
                e.buffer.modified = false;
                true
            }
            Err(err) => {
                self.error(err);
                false
            }
        }
    }

    pub fn dialog_key(&mut self, key: KeyEvent, host: &mut dyn Host) {
        let Some(dialog) = self.dialog.take() else { return };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match dialog {
            Dialog::Message { title, text, error } => {
                if !matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::F(10)) {
                    self.dialog = Some(Dialog::Message { title, text, error });
                }
            }
            Dialog::Confirm { title, text, then } => match key.code {
                KeyCode::Enter | KeyCode::Char('y' | 'Y') => self.perform(then, String::new(), host),
                // In the editor's "save?" box, No leaves without saving.
                KeyCode::Char('n' | 'N') if matches!(then, Action::EditorSave) => {
                    self.perform(Action::EditorDiscard, String::new(), host)
                }
                KeyCode::Esc | KeyCode::Char('n' | 'N') | KeyCode::F(10) => {}
                _ => self.dialog = Some(Dialog::Confirm { title, text, then }),
            },
            Dialog::Input {
                title,
                prompt,
                mut line,
                then,
            } => {
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Enter => return self.perform(then, line.text(), host),
                    KeyCode::Backspace => line.backspace(),
                    KeyCode::Delete => line.delete(),
                    KeyCode::Left => line.move_cursor(-1),
                    KeyCode::Right => line.move_cursor(1),
                    KeyCode::Home => line.move_cursor(isize::MIN / 2),
                    KeyCode::End => line.move_cursor(isize::MAX / 2),
                    KeyCode::Char('y') if ctrl => line.clear(),
                    KeyCode::Char(c) if !ctrl => line.insert(&c.to_string()),
                    _ => {}
                }
                self.dialog = Some(Dialog::Input {
                    title,
                    prompt,
                    line,
                    then,
                });
            }
            Dialog::List {
                title,
                items,
                mut sel,
                then,
            } => {
                let last = items.len().saturating_sub(1);
                match key.code {
                    KeyCode::Esc | KeyCode::F(10) => return,
                    KeyCode::Enter => {
                        let item = items.get(sel).cloned().unwrap_or_default();
                        return self.pick(then, sel, item, host);
                    }
                    KeyCode::Up => sel = sel.saturating_sub(1),
                    KeyCode::Down => sel = (sel + 1).min(last),
                    KeyCode::PageUp => sel = sel.saturating_sub(10),
                    KeyCode::PageDown => sel = (sel + 10).min(last),
                    KeyCode::Home => sel = 0,
                    KeyCode::End => sel = last,
                    KeyCode::Char(c) => {
                        if let Pick::UserMenu(menu, _) = &then {
                            if let Some(i) = menu.iter().position(|m| m.hotkey == c) {
                                let item = items[i].clone();
                                return self.pick(then, i, item, host);
                            }
                        }
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::List {
                    title,
                    items,
                    sel,
                    then,
                });
            }
            Dialog::Tree(mut tree) => {
                match key.code {
                    KeyCode::Esc | KeyCode::F(10) => return,
                    KeyCode::Enter => return self.chdir(self.active, tree.current().to_path_buf(), None),
                    KeyCode::Up => tree.move_cursor(-1),
                    KeyCode::Down => tree.move_cursor(1),
                    KeyCode::PageUp => tree.move_cursor(-10),
                    KeyCode::PageDown => tree.move_cursor(10),
                    KeyCode::Right => tree.open(self.fs.as_ref(), tree.cursor),
                    KeyCode::Left => tree.close(),
                    _ => {}
                }
                self.dialog = Some(Dialog::Tree(tree));
            }
            Dialog::Colours { mut sel } => {
                let n = ELEMENTS.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Enter | KeyCode::F(10) => return,
                    KeyCode::Up => sel = (sel + n - 1) % n,
                    KeyCode::Down => sel = (sel + 1) % n,
                    KeyCode::Right => self.palette.cycle(sel, false, 1),
                    KeyCode::Left => self.palette.cycle(sel, false, 15),
                    KeyCode::PageDown => self.palette.cycle(sel, true, 1),
                    KeyCode::PageUp => self.palette.cycle(sel, true, 15),
                    KeyCode::Delete => self.palette.0[sel] = None,
                    _ => {}
                }
                self.dialog = Some(Dialog::Colours { sel });
            }
            Dialog::Attributes {
                targets,
                mut mode,
                mut readonly,
                mut touch,
                mut sel,
            } => {
                // Rows: nine permission bits (or read-only), then "set time to now".
                let rows = if mode.is_some() { 10 } else { 2 };
                match key.code {
                    KeyCode::Esc | KeyCode::F(10) => return,
                    KeyCode::Up => sel = (sel + rows - 1) % rows,
                    KeyCode::Down | KeyCode::Tab => sel = (sel + 1) % rows,
                    KeyCode::Char(' ') => {
                        if sel == rows - 1 {
                            touch = !touch;
                        } else if let Some(m) = &mut mode {
                            *m ^= 0o400 >> sel;
                        } else {
                            readonly = !readonly;
                        }
                    }
                    KeyCode::Enter => {
                        let now = touch.then(std::time::SystemTime::now);
                        let ro = mode.is_none() && readonly;
                        let failed = targets.iter().find_map(|p| {
                            self.fs
                                .set_attributes(p, ro, mode, now)
                                .err()
                                .map(|e| format!("{}: {e}", p.display()))
                        });
                        self.reload();
                        if let Some(e) = failed {
                            self.error(e);
                        }
                        return;
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Attributes {
                    targets,
                    mode,
                    readonly,
                    touch,
                    sel,
                });
            }
        }
    }

    pub fn viewer_key(&mut self, key: KeyEvent) {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let Screen::Viewer(v) = &mut self.screen else { return };
        let page = 20;
        let last = v.row_count().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::F(3) | KeyCode::F(10) | KeyCode::Char('q') => self.screen = Screen::Panels,
            KeyCode::F(2) => (v.wrap, v.top, v.left) = (!v.wrap, 0, 0),
            KeyCode::F(4) => (v.hex, v.formatted, v.top, v.left) = (!v.hex || v.formatted, false, 0, 0),
            KeyCode::F(8) if v.preview.is_some() => {
                (v.formatted, v.hex, v.top, v.left) = (!v.formatted, false, 0, 0)
            }
            KeyCode::F(9) => {
                if v.picture().is_some() {
                    return self.error("Pictures cannot be printed.");
                }
                let (title, data) = (v.title.clone(), v.rows(200).join("\n").into_bytes());
                self.confirm_print(&title, data);
            }
            KeyCode::F(7) if !shift => {
                let needle = v.needle.clone();
                self.input("Search", "Search for:", &needle, Action::ViewerSearch);
            }
            KeyCode::F(19) | KeyCode::F(7) | KeyCode::Char('n') => {
                if !v.needle.is_empty() && !v.search(true) {
                    self.message("Search", "Text not found.");
                }
            }
            KeyCode::Up => v.top = v.top.saturating_sub(1),
            KeyCode::Down => v.top = (v.top + 1).min(last),
            KeyCode::PageUp => v.top = v.top.saturating_sub(page),
            KeyCode::PageDown | KeyCode::Char(' ') => v.top = (v.top + page).min(last),
            KeyCode::Home => (v.top, v.left) = (0, 0),
            KeyCode::End => v.top = last.saturating_sub(page),
            KeyCode::Left => v.left = v.left.saturating_sub(8),
            KeyCode::Right if !v.wrap => v.left += 8,
            _ => {}
        }
    }

    pub fn editor_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let Screen::Editor(e) = &mut self.screen else { return };
        let page = e.height.max(1);
        let b = &mut e.buffer;
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => {
                if b.modified {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Editor".into(),
                        text: "Save changes?  Y = save, N = discard, Esc = keep editing".into(),
                        then: Action::EditorSave,
                    });
                } else {
                    self.screen = Screen::Panels;
                    self.reload();
                }
            }
            KeyCode::F(2) => {
                self.save_editor();
            }
            KeyCode::F(3) => {
                b.block = match b.block {
                    (Some(s), None) => (Some(s), Some(b.row)),
                    _ => (Some(b.row), None),
                }
            }
            KeyCode::F(4) => self.input("Replace", "Search for:", "", Action::ReplaceFrom),
            KeyCode::F(5) => b.copy_block(),
            KeyCode::F(6) => b.move_block(),
            KeyCode::F(8) => b.delete_block(),
            KeyCode::F(7) if !shift => {
                let needle = e.needle.clone();
                self.input("Search", "Search for:", &needle, Action::EditorSearch);
            }
            KeyCode::F(7) | KeyCode::F(19) => {
                if !e.needle.is_empty() && !b.find(&e.needle) {
                    self.message("Search", "Text not found.");
                }
            }
            KeyCode::Up => b.move_to(b.row.saturating_sub(1), b.col),
            KeyCode::Down => b.move_to(b.row + 1, b.col),
            KeyCode::Left => b.left(),
            KeyCode::Right => b.right(),
            KeyCode::PageUp if ctrl => b.move_to(0, 0),
            KeyCode::PageDown if ctrl => b.move_to(usize::MAX, usize::MAX),
            KeyCode::PageUp => b.move_to(b.row.saturating_sub(page), b.col),
            KeyCode::PageDown => b.move_to(b.row + page, b.col),
            KeyCode::Home if ctrl => b.move_to(0, 0),
            KeyCode::End if ctrl => b.move_to(usize::MAX, usize::MAX),
            KeyCode::Home => b.move_to(b.row, 0),
            KeyCode::End => b.move_to(b.row, usize::MAX),
            KeyCode::Insert => b.overwrite = !b.overwrite,
            KeyCode::Enter => b.newline(),
            KeyCode::Backspace => b.backspace(),
            KeyCode::Delete => b.delete(),
            KeyCode::Tab => b.insert('\t'),
            KeyCode::Char('y') if ctrl => b.delete_line(),
            KeyCode::Char('z') if ctrl => b.undo(),
            KeyCode::Char(c) if !ctrl => b.insert(c),
            _ => {}
        }
    }
}

fn describe(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("\"{}\"", file_name(one)),
        many => format!("{} items", many.len()),
    }
}

fn join_inner(inner: &str, name: &str) -> String {
    if inner.is_empty() {
        name.to_string()
    } else {
        format!("{inner}/{name}")
    }
}

/// Saving a file back into its archive has nothing to ask or show.
struct Silent;

impl rc_application::Observer for Silent {
    fn progress(&mut self, _: &Path, _: u64, _: u64) -> bool {
        true
    }
    fn conflict(&mut self, _: &Path) -> rc_application::Overwrite {
        rc_application::Overwrite::Yes
    }
}
