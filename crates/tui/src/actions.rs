//! Commands and dialogs: how the UI invokes the application's use cases.

use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rc_application::{delete, dir_size, find_files, merge, split, transfer, FindQuery, OpError, Transfer};
use rc_domain::{differing, expand_placeholders, parse_menu, ArchiveLocation, TextBuffer, ViewMode};
use rc_infrastructure::{quote, Settings};

use crate::app::{file_name, Action, App, Dialog, Host, Pick, Screen};
use crate::command::{Command, HELP, LEFT, RIGHT};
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
            _ => false,
        }
    }

    pub fn execute(&mut self, command: Command, host: &mut dyn Host) {
        use Command as C;
        let a = self.active;
        match command {
            C::Help => self.message("Help", HELP),
            C::Menu => self.menu = Some((if a == LEFT { 0 } else { 4 }, 0)),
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
                if self.read_only_archive() {
                    return;
                }
                if let Some(e) = self.panel().current().filter(|e| !e.is_dir) {
                    let path = self.panel().path.join(&e.name);
                    self.edit(path);
                }
            }
            C::NewFile => {
                if !self.read_only_archive() {
                    self.input("Edit new file", "File name:", "", Action::NewFile);
                }
            }
            C::Copy => self.ask_transfer(false),
            C::Move => self.ask_transfer(true),
            C::MkDir => {
                if !self.read_only_archive() {
                    self.input("Make directory", "Create the directory:", "", Action::MkDir);
                }
            }
            C::Delete => {
                if self.read_only_archive() {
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
                if self.read_only_archive() {
                    return;
                }
                let names: Vec<String> = self.panel().targets().into_iter().map(|e| e.name).collect();
                let Some(first) = names.first() else { return };
                let stem = first.rsplit_once('.').map_or(first.as_str(), |s| s.0);
                let stem = if stem.is_empty() { first } else { stem };
                let target = self.other().path.join(format!("{stem}.zip"));
                self.input(
                    "Pack",
                    "Pack to ZIP archive:",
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
                        .filter(|e| e.extension().eq_ignore_ascii_case("zip"));
                    let zip = zip.map(|e| self.panel().path.join(&e.name));
                    zip.and_then(|file| {
                        let items = self.archiver.list(&file).map_err(|e| self.error(e)).ok()?;
                        let names = rc_application::archive_children(&items, "")
                            .into_iter()
                            .map(|e| e.name)
                            .collect();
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
                    self.input("Unpack", "Extract to:", &dest, Action::Unpack { from, names });
                }
            }
            C::Split => {
                if self.read_only_archive() {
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
                if self.read_only_archive() {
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
                if self.read_only_archive() {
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
        match s.save(&self.config) {
            Ok(()) => self.message("Save setup", "Setup saved."),
            Err(e) => self.error(e),
        }
    }

    fn read_only_archive(&mut self) -> bool {
        let inside = self.panel().archive.is_some();
        if inside {
            self.error("Archives are read-only. Copy the files out with F5.");
        }
        inside
    }

    fn target_paths(&self) -> Vec<PathBuf> {
        let p = self.panel();
        p.targets().iter().map(|e| p.path.join(&e.name)).collect()
    }

    fn ask_transfer(&mut self, move_files: bool) {
        if let Some(from) = self.panel().archive.clone() {
            if move_files {
                self.read_only_archive();
                return;
            }
            let names = self.panel().targets().into_iter().map(|e| e.name).collect::<Vec<_>>();
            if !names.is_empty() {
                let dest = self.other().path.to_string_lossy().into_owned();
                self.input("Copy", "Extract to:", &dest, Action::Unpack { from, names });
            }
            return;
        }
        let sources = self.target_paths();
        if sources.is_empty() {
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
        let (path, temp) = match self.panel().archive.clone() {
            None => (self.panel().path.join(&e.name), None),
            Some(loc) => {
                let temp = match private_temp_dir() {
                    Ok(t) => t,
                    Err(e) => return self.error(e),
                };
                host.begin("Extracting");
                let names = [e.name.clone()];
                if let Err(err) = self.archiver.extract(&loc.file, &loc.inner, &names, &temp, host) {
                    let _ = std::fs::remove_dir_all(&temp);
                    return self.error(err);
                }
                (temp.join(&e.name), Some(temp))
            }
        };
        match self.fs.read(&path, VIEW_LIMIT) {
            Ok((data, truncated)) => self.screen = Screen::Viewer(Box::new(Viewer::new(e.name, data, truncated))),
            Err(err) => self.error(format!("{}: {err}", e.name)),
        }
        if let Some(t) = temp {
            let _ = std::fs::remove_dir_all(t);
        }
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

    fn user_menu(&mut self) {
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
            Action::Unpack { from, names } => {
                if value.is_empty() {
                    return;
                }
                let dest = dir.join(&value);
                host.begin("Extracting");
                let result = self.archiver.extract(&from.file, &from.inner, &names, &dest, host);
                self.finish(result.map(|_| String::new()).map_err(|e| OpError::Io(from.file, e)));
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
            KeyCode::F(4) => (v.hex, v.top, v.left) = (!v.hex, 0, 0),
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

fn private_temp_dir() -> std::io::Result<PathBuf> {
    let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("rcmd-{}-{nanos}", std::process::id()));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    // Fails if the path exists, so nobody else can have planted it.
    builder.create(&dir)?;
    Ok(dir)
}
