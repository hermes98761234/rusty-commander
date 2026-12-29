//! The whole application driven by key presses, on a real temporary directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use rc_application::{Observer, Overwrite};
use rc_infrastructure::{Archives, RoutedFs, Viewers};

use crate::app::{App, Dialog, Host, Screen};
use crate::command::{menu, Command};
use crate::ui;

#[derive(Default)]
struct FakeHost {
    ran: Vec<String>,
}

impl Observer for FakeHost {
    fn progress(&mut self, _: &Path, _: u64, _: u64) -> bool {
        true
    }
    fn conflict(&mut self, _: &Path) -> Overwrite {
        Overwrite::No
    }
}

impl Host for FakeHost {
    fn begin(&mut self, _: &str) {}
    fn run_command(&mut self, cmd: &str, _: &Path) -> io::Result<()> {
        self.ran.push(cmd.into());
        Ok(())
    }
    fn user_screen(&mut self) {}
    fn terminal(&mut self, _: &mut dyn rc_application::Stream, _: &std::path::Path) -> io::Result<()> {
        Ok(())
    }
    fn resize_window(&mut self, _: u16) {}
    fn suspend(&mut self, work: &mut dyn FnMut()) {
        work();
    }
}

struct Rig {
    app: App,
    host: FakeHost,
    screen: Terminal<TestBackend>,
    left: PathBuf,
    right: PathBuf,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let (left, right) = (dir.path().join("left"), dir.path().join("right"));
        fs::create_dir_all(left.join("docs")).unwrap();
        fs::create_dir_all(&right).unwrap();
        fs::write(left.join("a.txt"), "alpha\nbeta\n").unwrap();
        fs::write(left.join("b.bin"), [0u8, 1, 2]).unwrap();
        let app = App::new(
            Box::new(RoutedFs::default()),
            Box::new(Archives),
            Box::new(RoutedFs::default()),
            Box::new(Viewers),
            Box::new(FakeDisks::default()),
            dir.path().join("config"),
            [left.clone(), right.clone()],
        );
        let screen = Terminal::new(TestBackend::new(100, 30)).unwrap();
        Rig {
            app,
            host: FakeHost::default(),
            screen,
            left,
            right,
            _dir: dir,
        }
    }

    fn key_with(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.app.handle_key(KeyEvent::new(code, modifiers), &mut self.host);
        self.draw();
    }

    fn key(&mut self, code: KeyCode) {
        self.key_with(code, KeyModifiers::NONE);
    }

    fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    fn draw(&mut self) -> String {
        let frame = self.screen.draw(|f| ui::draw(f, &mut self.app)).unwrap();
        frame.buffer.content().iter().map(|c| c.symbol()).collect()
    }

    fn select(&mut self, name: &str) {
        assert!(self.app.panels[self.app.active].focus(name), "no {name}");
    }
}

#[test]
fn shows_both_panels_and_key_bar() {
    let mut r = Rig::new();
    let screen = r.draw();
    for expected in ["a.txt", "docs", "Help", "Delete", "PullDn", "►SUB-DIR◄"] {
        assert!(screen.contains(expected), "{expected}");
    }
}

#[test]
fn f7_f5_f6_f8_on_disk() {
    let mut r = Rig::new();
    r.key(KeyCode::F(7));
    r.type_text("new");
    r.key(KeyCode::Enter);
    assert!(r.left.join("new").is_dir());

    r.select("a.txt");
    r.key(KeyCode::F(5));
    r.key(KeyCode::Enter);
    assert!(r.right.join("a.txt").exists() && r.left.join("a.txt").exists());

    r.select("b.bin");
    r.key(KeyCode::F(6));
    r.key(KeyCode::Enter);
    assert!(r.right.join("b.bin").exists() && !r.left.join("b.bin").exists());

    r.select("a.txt");
    r.key(KeyCode::F(8));
    r.key(KeyCode::Esc);
    assert!(r.left.join("a.txt").exists(), "Esc cancels delete");
    r.key(KeyCode::F(8));
    r.key(KeyCode::Enter);
    assert!(!r.left.join("a.txt").exists());
}

#[test]
fn viewer_and_editor() {
    let mut r = Rig::new();
    r.select("a.txt");
    r.key(KeyCode::F(3));
    assert!(r.draw().contains("View: a.txt"));
    r.key(KeyCode::F(4));
    assert!(r.draw().contains("61 6C 70 68 61"));
    r.key(KeyCode::Esc);

    r.key(KeyCode::F(4));
    r.type_text("X");
    r.key(KeyCode::Esc);
    r.key(KeyCode::Esc);
    assert!(
        matches!(r.app.screen, Screen::Editor(_)),
        "Esc on the save prompt keeps editing"
    );
    r.key(KeyCode::F(2));
    r.key(KeyCode::Esc);
    assert!(matches!(r.app.screen, Screen::Panels));
    assert_eq!(fs::read_to_string(r.left.join("a.txt")).unwrap(), "Xalpha\nbeta\n");

    r.key(KeyCode::F(4));
    r.type_text("Y");
    r.key(KeyCode::F(10));
    r.key(KeyCode::Char('n'));
    assert!(matches!(r.app.screen, Screen::Panels));
    assert_eq!(fs::read_to_string(r.left.join("a.txt")).unwrap(), "Xalpha\nbeta\n");
}

#[test]
fn command_line_cd_and_enter() {
    let mut r = Rig::new();
    r.type_text("cd docs");
    r.key(KeyCode::Enter);
    assert_eq!(r.app.panels[0].path, r.left.join("docs"));
    r.key(KeyCode::Enter); // on ".."
    assert_eq!(r.app.panels[0].path, r.left);
    assert_eq!(r.app.panels[0].current().unwrap().name, "docs");
    r.type_text("echo hi");
    r.key(KeyCode::Enter);
    assert_eq!(r.host.ran, ["echo hi"]);
}

#[test]
fn pack_browse_and_extract_zip() {
    let mut r = Rig::new();
    r.select("a.txt");
    r.key_with(KeyCode::F(5), KeyModifiers::ALT);
    r.key(KeyCode::Enter);
    assert!(r.right.join("a.zip").exists());
    r.key(KeyCode::Tab);
    r.select("a.zip");
    r.key(KeyCode::Enter);
    assert!(r.app.panels[1].archive.is_some());
    assert!(r.app.panels[1].focus("a.txt"));
    r.key(KeyCode::F(8));
    assert!(matches!(r.app.dialog, Some(Dialog::Confirm { .. })));
    r.key(KeyCode::Esc);
    assert!(r.app.panels[1].focus("a.txt"), "Esc cancels the delete");
    r.key(KeyCode::F(3));
    assert!(r.draw().contains("alpha"));
    r.key(KeyCode::Esc);
    fs::remove_file(r.left.join("a.txt")).unwrap();
    r.key(KeyCode::F(5));
    r.key(KeyCode::Enter);
    assert_eq!(fs::read_to_string(r.left.join("a.txt")).unwrap(), "alpha\nbeta\n");
}

#[test]
fn every_menu_command_is_safe_to_run_and_draw() {
    for m in 0..crate::command::MENU_TITLES.len() {
        for (_, _, command) in menu(m).into_iter().flatten() {
            for name in ["..", "docs", "a.txt"] {
                let mut r = Rig::new();
                r.app.options.confirm_delete = true;
                r.select(name);
                r.app.execute(command, &mut r.host);
                r.draw();
                for _ in 0..3 {
                    r.key(KeyCode::Esc);
                }
                assert!(r.left.join("a.txt").exists() || command == Command::Swap);
            }
        }
    }
}

#[test]
fn survives_tiny_terminals_and_mashed_keys() {
    let mut r = Rig::new();
    let codes = [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::PageDown,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::Tab,
        KeyCode::Insert,
        KeyCode::Esc,
        KeyCode::F(9),
        KeyCode::F(1),
        KeyCode::Enter,
        KeyCode::F(3),
        KeyCode::F(4),
        KeyCode::Backspace,
    ];
    for (w, h) in [(1, 1), (40, 10), (41, 11), (80, 24), (200, 60)] {
        r.screen = Terminal::new(TestBackend::new(w, h)).unwrap();
        for i in 0..400 {
            r.key(codes[(i * 7 + i / 5) % codes.len()]);
        }
    }
}

#[test]
fn mouse_selects_and_opens() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut r = Rig::new();
    r.draw();
    let click = |r: &mut Rig, button, row| {
        let e = MouseEvent {
            kind: MouseEventKind::Down(button),
            column: 3,
            row,
            modifiers: KeyModifiers::NONE,
        };
        r.app.handle_mouse(e, &mut r.host);
    };
    // Rows: border, header, "..", "docs", "a.txt".
    click(&mut r, MouseButton::Right, 4);
    assert!(r.app.panels[0].is_selected("a.txt"));
    click(&mut r, MouseButton::Left, 3);
    click(&mut r, MouseButton::Left, 3);
    assert_eq!(r.app.panels[0].path, r.left.join("docs"));
}

#[test]
fn change_an_archive_in_place() {
    let mut r = Rig::new();
    r.select("a.txt");
    r.key_with(KeyCode::F(5), KeyModifiers::ALT);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Tab);
    r.select("a.zip");
    r.key(KeyCode::Enter);
    // Add a file from the other panel.
    r.key(KeyCode::Tab);
    r.select("b.bin");
    r.key(KeyCode::F(5));
    r.key(KeyCode::Enter);
    r.key(KeyCode::Tab);
    assert!(r.app.panels[1].focus("b.bin"), "added");
    r.key(KeyCode::F(8));
    r.key(KeyCode::Enter);
    assert!(!r.app.panels[1].focus("b.bin"), "deleted");
    r.key(KeyCode::F(7));
    r.type_text("folder");
    r.key(KeyCode::Enter);
    assert!(r.app.panels[1].focus("folder"));
    r.select("a.txt");
    r.key(KeyCode::F(4));
    r.type_text("Z");
    r.key(KeyCode::F(2));
    r.key(KeyCode::Esc);
    r.select("a.txt");
    r.key(KeyCode::F(3));
    assert!(r.draw().contains("Zalpha"), "edited inside the archive");
}

#[test]
fn table_viewer_colours_and_sync() {
    let mut r = Rig::new();
    fs::write(r.left.join("t.csv"), "name,qty\napple,3\n").unwrap();
    r.app.reload();
    r.select("t.csv");
    r.key(KeyCode::F(3));
    assert!(r.draw().contains("apple │ 3"));
    r.key(KeyCode::F(8));
    assert!(r.draw().contains("apple,3"));
    r.key(KeyCode::Esc);

    r.app.execute(Command::Colours, &mut r.host);
    r.key(KeyCode::Down);
    r.key(KeyCode::Enter);
    r.draw();
    let blue = r
        .screen
        .backend()
        .buffer()
        .content()
        .iter()
        .any(|c| c.bg == ratatui::style::Color::Blue);
    assert!(!blue);

    r.app.execute(Command::Sync, &mut r.host);
    r.key(KeyCode::Enter);
    assert!(r.right.join("t.csv").exists() && r.right.join("a.txt").exists());

    r.app.execute(Command::FormatDisk, &mut r.host);
    assert!(r.host.ran.is_empty(), "disk commands are never run unasked");
}

#[test]
fn move_into_and_out_of_an_archive() {
    let mut r = Rig::new();
    r.select("a.txt");
    r.key_with(KeyCode::F(5), KeyModifiers::ALT);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Tab);
    r.select("a.zip");
    r.key(KeyCode::Enter);
    r.key(KeyCode::Tab);
    r.select("b.bin");
    r.key(KeyCode::F(6));
    r.key(KeyCode::Enter);
    assert!(
        !r.left.join("b.bin").exists() && r.app.panels[1].focus("b.bin"),
        "moved in"
    );
    r.key(KeyCode::Tab);
    r.select("b.bin");
    r.key(KeyCode::F(6));
    r.key(KeyCode::Enter);
    assert!(
        r.left.join("b.bin").exists() && !r.app.panels[1].focus("b.bin"),
        "moved out"
    );
    // A skipped file keeps everything in the archive.
    fs::write(r.left.join("a.txt"), "local").unwrap();
    r.select("a.txt");
    r.key(KeyCode::F(6));
    r.key(KeyCode::Enter);
    assert!(r.app.panels[1].focus("a.txt"));
    assert_eq!(fs::read_to_string(r.left.join("a.txt")).unwrap(), "local");
}

#[test]
fn colour_editor_recolours_one_element() {
    let mut r = Rig::new();
    r.app.execute(Command::EditColours, &mut r.host);
    r.key(KeyCode::PageDown);
    r.key(KeyCode::Enter);
    r.draw();
    let cells = r.screen.backend().buffer().content();
    let magenta = ratatui::style::Color::Magenta;
    assert!(cells.iter().any(|c| c.bg == magenta), "panel background changed");
    assert!(r.app.palette.encode(0).is_some() && r.app.palette.encode(1).is_none());
}

/// Two removable disks; records what was done to them.
#[derive(Clone, Default)]
struct FakeDisks(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

impl rc_application::DiskTool for FakeDisks {
    fn disks(&self) -> io::Result<Vec<rc_application::Disk>> {
        let disk = |device: &str, whole| rc_application::Disk {
            device: device.into(),
            size: 1000,
            model: "Stick".into(),
            filesystem: "vfat".into(),
            mounted: false,
            whole,
        };
        Ok(vec![
            disk("/dev/sdx", true),
            disk("/dev/sdx1", false),
            disk("/dev/sdy", true),
        ])
    }
    fn format(&self, d: &rc_application::Disk, label: &str) -> io::Result<()> {
        self.0.borrow_mut().push(format!("format {} {label}", d.device));
        Ok(())
    }
    fn label(&self, d: &rc_application::Disk, label: &str) -> io::Result<()> {
        self.0.borrow_mut().push(format!("label {} {label}", d.device));
        Ok(())
    }
    fn copy(
        &self,
        a: &rc_application::Disk,
        b: &rc_application::Disk,
        _: &mut dyn FnMut(u64) -> bool,
    ) -> io::Result<()> {
        self.0.borrow_mut().push(format!("copy {} {}", a.device, b.device));
        Ok(())
    }
}

#[test]
fn disks_are_erased_only_after_typing_yes() {
    let mut r = Rig::new();
    let disks = FakeDisks::default();
    r.app.disks = Box::new(disks.clone());
    let text = |r: &mut Rig, s: &str| s.chars().for_each(|c| r.key(KeyCode::Char(c)));
    // Plain Enter at the confirmation does nothing.
    r.app.execute(Command::FormatDisk, &mut r.host);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Enter);
    assert!(disks.0.borrow().is_empty());
    r.app.execute(Command::FormatDisk, &mut r.host);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Enter);
    text(&mut r, "YES");
    r.key(KeyCode::Enter);
    r.key(KeyCode::Esc);
    // The destination list leaves out the source and its partitions, so only sdy remains.
    r.app.execute(Command::CopyDisk, &mut r.host);
    r.key(KeyCode::Enter);
    r.key(KeyCode::Enter);
    text(&mut r, "YES");
    r.key(KeyCode::Enter);
    assert_eq!(*disks.0.borrow(), ["format /dev/sdx DISK", "copy /dev/sdx /dev/sdy"]);
}

#[test]
fn line_count_toggles_and_folders_are_not_mailed() {
    let mut r = Rig::new();
    r.app.execute(Command::Lines, &mut r.host);
    assert_eq!(r.app.rows, 25);
    r.app.execute(Command::Lines, &mut r.host);
    assert_eq!(r.app.rows, 50);
    r.select("docs");
    r.app.execute(Command::Mail, &mut r.host);
    assert!(matches!(r.app.dialog, Some(Dialog::Message { error: true, .. })));
}
