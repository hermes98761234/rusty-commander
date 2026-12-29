//! Rusty Commander: composition root and terminal handling.

mod actions;
mod app;
mod command;
mod disks;
mod theme;
mod ui;
mod views;

#[cfg(test)]
mod tests;

use std::io::{self, stdout, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, size, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, SetSize,
};
use ratatui::layout::Rect;
use ratatui::{DefaultTerminal, TerminalOptions, Viewport};
use rc_application::{xmodem_receive, xmodem_send, Observer, Overwrite, Stream};
use rc_infrastructure::{config_dir, run_shell, serve, Archives, RoutedFs, Settings, SystemDisks, Viewers};

use app::{App, Host};

fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)
}

fn leave() -> io::Result<()> {
    execute!(stdout(), DisableMouseCapture, LeaveAlternateScreen)?;
    disable_raw_mode()
}

fn wait_for_key() {
    while let Ok(ev) = event::read() {
        if matches!(ev, Event::Key(k) if k.kind == KeyEventKind::Press) {
            break;
        }
    }
}

/// Gives the screen `rows` lines of the window (0: all of it). The viewport is fixed so that
/// 25-line mode works even where the terminal does not let programs resize it.
fn fit(terminal: &mut DefaultTerminal, rows: u16) -> io::Result<()> {
    let (columns, height) = size()?;
    let height = if rows == 0 { height } else { height.min(rows) };
    let want = Rect::new(0, 0, columns, height);
    if terminal.get_frame().area() != want {
        execute!(stdout(), Clear(ClearType::All))?;
        terminal.resize(want)?;
        terminal.clear()?;
    }
    Ok(())
}

struct TerminalHost<'a> {
    terminal: &'a mut DefaultTerminal,
    rows: u16,
    /// The screen under the progress box.
    backdrop: Buffer,
    title: String,
    last_draw: Option<Instant>,
}

impl TerminalHost<'_> {
    fn popup(&mut self, lines: &[String], error: bool) {
        let TerminalHost {
            terminal,
            backdrop,
            title,
            rows,
            ..
        } = self;
        let _ = fit(terminal, *rows);
        let _ = terminal.draw(|f| {
            if f.area() == backdrop.area {
                *f.buffer_mut() = backdrop.clone();
            }
            ui::draw_progress(f, title, lines, error);
        });
    }
}

impl Observer for TerminalHost<'_> {
    fn password(&mut self, archive: &Path) -> Option<String> {
        let mut typed = String::new();
        loop {
            let lines = [
                format!("Password for {}", archive.display()),
                "*".repeat(typed.chars().count()),
                "Enter = OK   Esc = cancel".into(),
            ];
            self.popup(&lines, false);
            match event::read() {
                Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                    KeyCode::Enter => return Some(typed),
                    KeyCode::Esc => return None,
                    KeyCode::Backspace => {
                        typed.pop();
                    }
                    KeyCode::Char(c) => typed.push(c),
                    _ => {}
                },
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }

    fn progress(&mut self, path: &Path, done: u64, total: u64) -> bool {
        while event::poll(Duration::ZERO).unwrap_or(false) {
            if matches!(event::read(), Ok(Event::Key(k)) if k.code == KeyCode::Esc) {
                return false;
            }
        }
        if self.last_draw.is_none_or(|t| t.elapsed() > Duration::from_millis(80)) {
            self.last_draw = Some(Instant::now());
            let percent = (done.saturating_mul(100)).checked_div(total).unwrap_or(0).min(100) as usize;
            let bar = format!("{}{} {percent}%", "█".repeat(percent / 3), "░".repeat(33 - percent / 3));
            self.popup(&[path.display().to_string(), bar, "Esc = cancel".into()], false);
        }
        true
    }

    fn conflict(&mut self, path: &Path) -> Overwrite {
        let lines = [
            "File already exists:".into(),
            path.display().to_string(),
            "[Y]es  [N]o  [A]ll  [S]kip all  [Esc] cancel".into(),
        ];
        self.popup(&lines, true);
        loop {
            match event::read() {
                Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                    KeyCode::Char('y' | 'Y') => return Overwrite::Yes,
                    KeyCode::Char('n' | 'N') => return Overwrite::No,
                    KeyCode::Char('a' | 'A') => return Overwrite::All,
                    KeyCode::Char('s' | 'S') => return Overwrite::SkipAll,
                    KeyCode::Esc => return Overwrite::Cancel,
                    _ => {}
                },
                Ok(Event::Resize(..)) => self.popup(&lines, true),
                Ok(_) => {}
                Err(_) => return Overwrite::Cancel,
            }
        }
    }
}

impl Host for TerminalHost<'_> {
    fn terminal(&mut self, line: &mut dyn Stream, dir: &Path) -> io::Result<()> {
        execute!(stdout(), DisableMouseCapture, LeaveAlternateScreen)?;
        let result = session(line, dir);
        execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)?;
        self.terminal.clear()?;
        result
    }

    fn resize_window(&mut self, rows: u16) {
        // Terminals that do not allow programs to resize them ignore this.
        if let Ok((columns, _)) = size() {
            let _ = execute!(stdout(), SetSize(columns, rows));
        }
    }

    fn suspend(&mut self, work: &mut dyn FnMut()) {
        let _ = leave();
        work();
        let _ = enter();
        let _ = self.terminal.clear();
    }

    fn begin(&mut self, title: &str) {
        self.title = title.to_string();
        self.last_draw = None;
    }

    fn run_command(&mut self, cmd: &str, cwd: &Path) -> io::Result<()> {
        leave()?;
        println!("{}> {cmd}", cwd.display());
        let status = run_shell(cmd, cwd);
        if let Ok(s) = &status {
            if !s.success() {
                println!("[{s}]");
            }
        }
        print!("\nPress any key to return...");
        stdout().flush()?;
        enable_raw_mode()?;
        wait_for_key();
        println!("\r");
        enter()?;
        self.terminal.clear()?;
        status.map(drop)
    }

    fn user_screen(&mut self) {
        let _ = execute!(stdout(), LeaveAlternateScreen);
        wait_for_key();
        let _ = execute!(stdout(), EnterAlternateScreen);
        let _ = self.terminal.clear();
    }
}

/// The serial terminal: keys go to the line, its bytes go to the screen.
/// PgUp sends a file and PgDn receives one, both by XMODEM.
fn session(line: &mut dyn Stream, dir: &Path) -> io::Result<()> {
    print!("Connected. PgUp sends a file, PgDn receives one (XMODEM). Ctrl+] returns.\r\n");
    let mut out = stdout();
    let mut buffer = [0u8; 1024];
    loop {
        match line.read(&mut buffer) {
            Ok(0) => {}
            Ok(n) => out.write_all(&buffer[..n])?,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
            Err(e) => return Err(e),
        }
        out.flush()?;
        if !event::poll(Duration::from_millis(5))? {
            continue;
        }
        let Event::Key(key) = event::read()? else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let bytes: Vec<u8> = match key.code {
            // Terminals report Ctrl+] as itself or as Ctrl+5.
            KeyCode::Char(']' | '5') if ctrl => return Ok(()),
            KeyCode::Char(c) if ctrl && c.is_ascii_alphabetic() => vec![c.to_ascii_lowercase() as u8 - b'a' + 1],
            KeyCode::Char(c) => c.to_string().into_bytes(),
            KeyCode::Enter => vec![b'\r'],
            KeyCode::Backspace => vec![8],
            KeyCode::Tab => vec![b'\t'],
            KeyCode::Esc => vec![27],
            KeyCode::Up => b"\x1b[A".to_vec(),
            KeyCode::Down => b"\x1b[B".to_vec(),
            KeyCode::Right => b"\x1b[C".to_vec(),
            KeyCode::Left => b"\x1b[D".to_vec(),
            KeyCode::PageUp | KeyCode::PageDown => {
                xmodem(line, dir, key.code == KeyCode::PageUp)?;
                continue;
            }
            _ => continue,
        };
        line.write_all(&bytes)?;
    }
}

/// Reads a line on the plain terminal screen; `None` on Esc.
fn ask(prompt: &str) -> io::Result<Option<String>> {
    let mut out = stdout();
    let mut typed = String::new();
    write!(out, "\r\n{prompt}")?;
    loop {
        out.flush()?;
        let Event::Key(key) = event::read()? else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Esc => return Ok(None),
            KeyCode::Enter => return Ok((!typed.is_empty()).then_some(typed)),
            KeyCode::Backspace if typed.pop().is_some() => write!(out, "\x08 \x08")?,
            KeyCode::Char(c) => {
                typed.push(c);
                write!(out, "{c}")?;
            }
            _ => {}
        }
    }
}

fn xmodem(line: &mut dyn Stream, dir: &Path, send: bool) -> io::Result<()> {
    let prompt = if send {
        "File to send: "
    } else {
        "Save received file as: "
    };
    let Some(name) = ask(prompt)? else { return Ok(()) };
    let path = dir.join(name);
    print!("\r\nTransferring; Esc cancels.\r\n");
    let mut progress = |done: u64| {
        print!("\r{done} bytes");
        let _ = stdout().flush();
        let esc = event::poll(Duration::ZERO).unwrap_or(false)
            && matches!(event::read(), Ok(Event::Key(k)) if k.code == KeyCode::Esc);
        !esc
    };
    let result = if send {
        std::fs::File::open(&path).and_then(|mut f| xmodem_send(line, &mut f, &mut progress))
    } else {
        // Never overwrites, and leaves no half-received file behind.
        std::fs::File::create_new(&path).and_then(|mut f| {
            xmodem_receive(line, &mut f, &mut progress).inspect_err(|_| {
                let _ = std::fs::remove_file(&path);
            })
        })
    };
    match result {
        Ok(n) => print!("\r\nDone: {n} bytes.\r\n"),
        Err(e) => print!("\r\nTransfer failed: {e}\r\n"),
    }
    stdout().flush()
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    while !app.quit {
        fit(terminal, app.rows)?;
        let backdrop = terminal.draw(|f| ui::draw(f, app))?.buffer.clone();
        // Wake up once a second so the clock stays current.
        if !event::poll(Duration::from_secs(1))? {
            continue;
        }
        let ev = event::read()?;
        let mut host = TerminalHost {
            terminal,
            rows: app.rows,
            backdrop,
            title: String::new(),
            last_draw: None,
        };
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.handle_key(k, &mut host),
            Event::Mouse(m) => app.handle_mouse(m, &mut host),
            _ => {}
        }
    }
    Ok(())
}

const USAGE: &str = "Usage: rcmd [LEFT_DIR [RIGHT_DIR]]
A two-panel file manager in the spirit of Norton Commander. Press F1 inside for keys.
  -h, --help       show this help
  -V, --version    show the version
      --serve      answer a Commander Link on stdin/stdout (used over ssh)";

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match args.first().map(String::as_str) {
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some("-V" | "--version") => {
            println!("rcmd {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--serve") => return serve(io::stdin().lock(), io::stdout().lock()),
        _ => {}
    }
    // Ctrl+C belongs to the commands run from the command line, not to the commander.
    // (Children get the default action back; in raw mode Ctrl+C is an ordinary key.)
    ctrlc::set_handler(|| {}).map_err(io::Error::other)?;
    let config = config_dir();
    let cwd = std::env::current_dir()?;
    let resolve = |a: &String| -> io::Result<PathBuf> {
        let p = std::path::absolute(a)?;
        if p.is_dir() {
            Ok(p)
        } else {
            Err(io::Error::other(format!("not a directory: {a}")))
        }
    };
    let left = args.first().map(resolve).transpose()?.unwrap_or_else(|| cwd.clone());
    let saved = Settings::load(&config)
        .get("right.path")
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    let right = args.get(1).map(resolve).transpose()?.or(saved).unwrap_or(cwd);
    let files = RoutedFs::default();
    let mut app = App::new(
        Box::new(files.clone()),
        Box::new(Archives),
        Box::new(files),
        Box::new(Viewers),
        Box::new(SystemDisks),
        config,
        [left, right],
    );

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = leave();
        hook(info);
    }));
    enter()?;
    let (columns, height) = size()?;
    let viewport = Viewport::Fixed(Rect::new(0, 0, columns, height));
    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut terminal = ratatui::Terminal::with_options(backend, TerminalOptions { viewport })?;
    terminal.clear()?;
    let result = run(&mut terminal, &mut app);
    leave()?;
    terminal.show_cursor()?;
    result
}
