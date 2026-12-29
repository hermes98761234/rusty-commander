//! Drawing, in the classic blue-and-cyan scheme.

use chrono::{DateTime, Local};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType, Clear, Widget};
use ratatui::Frame;
use rc_domain::{Entry, Panel, ViewMode};
use unicode_width::UnicodeWidthChar;

use crate::app::{file_name, App, Dialog, Screen};
use crate::command::{menu, MENU_TITLES};
use crate::theme::ELEMENTS;
use crate::views::{printable, Editor, Tree, Viewer};

const fn st(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

const PANEL: Style = st(Color::LightCyan, Color::Blue);
const DIR: Style = st(Color::White, Color::Blue).add_modifier(Modifier::BOLD);
const HEAD: Style = st(Color::LightYellow, Color::Blue);
const MARK: Style = st(Color::LightYellow, Color::Blue).add_modifier(Modifier::BOLD);
const CURSOR: Style = st(Color::Black, Color::Cyan);
const CURSOR_MARK: Style = st(Color::LightYellow, Color::Cyan).add_modifier(Modifier::BOLD);
const DIALOG: Style = st(Color::Black, Color::Gray);
const DIALOG_FIELD: Style = st(Color::Black, Color::Cyan);
const ERROR: Style = st(Color::White, Color::Red);
const BARE: Style = st(Color::Gray, Color::Black);

/// Cuts or pads to exactly `width` columns.
fn fit(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let c = if c.is_control() { '·' } else { c };
        let w = c.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(' ', width - used));
    out
}

/// Keeps the end of a long path visible.
fn tail(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n <= width {
        s.to_string()
    } else {
        format!("…{}", s.chars().skip(n + 1 - width.max(1)).collect::<String>())
    }
}

fn text(buf: &mut Buffer, x: u16, y: u16, width: u16, s: &str, style: Style) {
    let area = *buf.area();
    if y < area.bottom() && x < area.right() {
        buf.set_string(x, y, fit(s, width.min(area.right() - x) as usize), style);
    }
}

fn center(buf: &mut Buffer, area: Rect, y: u16, s: &str, style: Style) {
    let w = (s.chars().count() as u16).min(area.width);
    text(buf, area.x + (area.width - w) / 2, y, w, s, style);
}

fn frame_box(buf: &mut Buffer, area: Rect, title: &str, style: Style, kind: BorderType) {
    Clear.render(area, buf);
    Block::bordered().border_type(kind).style(style).render(area, buf);
    if !title.is_empty() {
        let title = format!(" {} ", tail(title, area.width.saturating_sub(4) as usize));
        center(buf, area, area.y, &title, style);
    }
}

fn scroll(cursor: usize, height: usize) -> usize {
    (cursor + 1).saturating_sub(height.max(1))
}

fn date(e: &Entry) -> (String, String) {
    e.modified.map_or_else(Default::default, |t| {
        let t: DateTime<Local> = t.into();
        (t.format("%y-%m-%d").to_string(), t.format("%H:%M").to_string())
    })
}

fn size_column(e: &Entry) -> String {
    if e.is_parent() {
        "►UP--DIR◄".into()
    } else if e.is_dir && e.size == 0 {
        "►SUB-DIR◄".into()
    } else if e.size >= 1_000_000_000 {
        format!("{}M", e.size >> 20)
    } else {
        e.size.to_string()
    }
}

fn entry_style(p: &Panel, index: usize, active: bool) -> Style {
    let e = &p.entries()[index];
    match (active && index == p.cursor, p.is_selected(&e.name)) {
        (true, true) => CURSOR_MARK,
        (true, false) => CURSOR,
        (false, true) => MARK,
        (false, false) if e.is_dir => DIR,
        (false, false) if e.hidden => st(Color::Cyan, Color::Blue),
        (false, false) if e.executable => st(Color::LightGreen, Color::Blue),
        _ => PANEL,
    }
}

/// The part of a panel that lists files: inside the border, below the header.
fn list_area(area: Rect, mini_status: bool) -> Rect {
    let bottom = if mini_status { 4 } else { 2 };
    Rect {
        x: area.x + 1,
        y: area.y + 2,
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(1 + bottom),
    }
}

/// The entry drawn at a screen position, for mouse clicks.
pub fn entry_at(app: &App, side: usize, x: u16, y: u16) -> Option<usize> {
    let p = &app.panels[side];
    let list = list_area(app.areas[side], app.options.mini_status);
    if !list.contains(Position::new(x, y)) {
        return None;
    }
    let (row, h) = ((y - list.y) as usize, list.height as usize);
    let index = match p.view {
        ViewMode::Full => scroll(p.cursor, h) + row,
        ViewMode::Brief => {
            let col = ((x - list.x) / (list.width / 3).max(1)).min(2) as usize;
            scroll(p.cursor / h.max(1), 3) * h + col * h + row
        }
        _ => return None,
    };
    (index < p.entries().len()).then_some(index)
}

fn draw_full(buf: &mut Buffer, list: Rect, p: &Panel, active: bool) {
    let (size_w, date_w, time_w) = (10u16, 8u16, 5u16);
    let wide = list.width >= 38;
    let name_w = list
        .width
        .saturating_sub(if wide { size_w + date_w + time_w + 3 } else { size_w + 1 });
    let columns: &[(&str, u16)] = if wide {
        &[("Name", name_w), ("Size", size_w), ("Date", date_w), ("Time", time_w)]
    } else {
        &[("Name", name_w), ("Size", size_w)]
    };
    let mut x = list.x;
    for (i, (title, w)) in columns.iter().enumerate() {
        center(buf, Rect::new(x, list.y - 1, *w, 1), list.y - 1, title, HEAD);
        x += w;
        if i + 1 < columns.len() {
            for y in list.y - 1..list.bottom() {
                text(buf, x, y, 1, "│", PANEL);
            }
            x += 1;
        }
    }
    let top = scroll(p.cursor, list.height as usize);
    for (row, (i, e)) in p
        .entries()
        .iter()
        .enumerate()
        .skip(top)
        .take(list.height as usize)
        .enumerate()
    {
        let y = list.y + row as u16;
        let style = entry_style(p, i, active);
        let (d, t) = date(e);
        let size = format!("{:>w$}", size_column(e), w = size_w as usize);
        let cells = [e.name.as_str(), &size, &d, &t];
        let mut x = list.x;
        for ((_, w), cell) in columns.iter().zip(cells) {
            text(buf, x, y, *w, cell, style);
            x += w;
            if x < list.right() {
                text(
                    buf,
                    x,
                    y,
                    1,
                    "│",
                    if style == CURSOR || style == CURSOR_MARK {
                        CURSOR
                    } else {
                        PANEL
                    },
                );
                x += 1;
            }
        }
    }
}

fn draw_brief(buf: &mut Buffer, list: Rect, p: &Panel, active: bool) {
    let h = list.height.max(1) as usize;
    let first = scroll(p.cursor / h, 3) * h;
    let w = list.width / 3;
    for col in 0..3u16 {
        let x = list.x + col * w;
        let w = if col == 2 { list.right() - x } else { w - 1 };
        center(buf, Rect::new(x, list.y - 1, w, 1), list.y - 1, "Name", HEAD);
        for row in 0..h {
            let i = first + col as usize * h + row;
            if let Some(e) = p.entries().get(i) {
                text(buf, x, list.y + row as u16, w, &e.name, entry_style(p, i, active));
            }
        }
        if col < 2 {
            for y in list.y - 1..list.bottom() {
                text(buf, x + w, y, 1, "│", PANEL);
            }
        }
    }
}

fn draw_tree(buf: &mut Buffer, area: Rect, tree: &Tree, active: bool, base: Style, cursor: Style) {
    let top = tree.cursor.saturating_sub(area.height as usize / 2);
    for (row, (i, n)) in tree
        .nodes
        .iter()
        .enumerate()
        .skip(top)
        .take(area.height as usize)
        .enumerate()
    {
        let mark = if n.open { "▾" } else { "▸" };
        let line = format!("{}{mark} {}", "  ".repeat(n.depth), file_name(&n.path));
        let style = if active && i == tree.cursor { cursor } else { base };
        text(buf, area.x, area.y + row as u16, area.width, &line, style);
    }
}

fn draw_info(buf: &mut Buffer, inner: Rect, app: &mut App, side: usize) {
    let source = 1 - side;
    let p = &app.panels[source];
    let (files, bytes) = p
        .entries()
        .iter()
        .filter(|e| !e.is_dir)
        .fold((0, 0), |(n, s), e| (n + 1, s + e.size));
    let dirs = p.entries().iter().filter(|e| e.is_dir && !e.is_parent()).count();
    let (sel, sel_bytes) = p.selection_stats();
    let mut lines = vec![
        format!("Rusty Commander {}", env!("CARGO_PKG_VERSION")),
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        String::new(),
    ];
    if let Some((free, total)) = app.space[source] {
        lines.push(format!("{} bytes total on volume", thousands(total)));
        lines.push(format!("{} bytes free", thousands(free)));
        lines.push(String::new());
    }
    lines.push(format!("{} files use {} bytes", files, thousands(bytes)));
    lines.push(format!("{dirs} directories in"));
    lines.push(tail(&p.path.display().to_string(), inner.width as usize));
    if sel > 0 {
        lines.push(format!("{sel} selected, {} bytes", thousands(sel_bytes)));
    }
    let mut y = inner.y;
    for l in &lines {
        if y < inner.bottom() {
            center(buf, inner, y, l, PANEL);
            y += 1;
        }
    }
    if let Some((_, note)) = &mut app.quick[side] {
        y += 1;
        let rest = Rect::new(
            inner.x,
            y.min(inner.bottom()),
            inner.width,
            inner.bottom().saturating_sub(y),
        );
        draw_cached(buf, rest, note, truecolor());
    }
}

/// Draws the cached file (quick view) or directory note (info panel) into `area`.
fn draw_cached(buf: &mut Buffer, area: Rect, viewer: &mut Viewer, truecolor: bool) {
    if let Some((w, h, pixels)) = viewer.picture() {
        return draw_picture(buf, area, w, h, pixels, truecolor);
    }
    for (i, row) in viewer
        .rows(area.width as usize)
        .iter()
        .take(area.height as usize)
        .enumerate()
    {
        text(buf, area.x, area.y + i as u16, area.width, row, PANEL);
    }
}

/// Two picture rows per character cell, using the upper half block.
fn draw_picture(buf: &mut Buffer, area: Rect, w: u32, h: u32, pixels: &[[u8; 3]], truecolor: bool) {
    if w == 0 || h == 0 || area.width == 0 || area.height == 0 {
        return;
    }
    let scale = (area.width as f32 / w as f32).min(area.height as f32 * 2.0 / h as f32);
    let cols = ((w as f32 * scale) as u16).clamp(1, area.width);
    let rows = ((h as f32 * scale / 2.0).ceil() as u16).clamp(1, area.height);
    let color = |x: u16, y: u16| {
        let px = (x as u32 * w / cols as u32).min(w - 1);
        let py = (y as u32 * h / (rows as u32 * 2)).min(h - 1);
        let [r, g, b] = pixels[(py * w + px) as usize];
        if truecolor {
            Color::Rgb(r, g, b)
        } else {
            let level = |v: u8| (v as u16 * 5 / 255) as u8;
            Color::Indexed(16 + 36 * level(r) + 6 * level(g) + level(b))
        }
    };
    let left = area.x + (area.width - cols) / 2;
    for y in 0..rows {
        for x in 0..cols {
            buf[(left + x, area.y + y)]
                .set_symbol("▀")
                .set_style(st(color(x, y * 2), color(x, y * 2 + 1)));
        }
    }
}

fn truecolor() -> bool {
    cfg!(windows) || std::env::var("COLORTERM").is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"))
}

/// Reads what the quick view and info panels show, only when it changes.
fn refresh_side_panels(app: &mut App) {
    for side in 0..2 {
        let source = &app.panels[1 - side];
        let wanted = match app.panels[side].view {
            ViewMode::QuickView => source
                .current()
                .filter(|e| !e.is_dir && source.archive.is_none())
                .map(|e| vec![source.path.join(&e.name)]),
            ViewMode::Info => Some(
                ["dirinfo", "README.md", "README"]
                    .iter()
                    .map(|n| source.path.join(n))
                    .collect(),
            ),
            _ => None,
        };
        let Some(candidates) = wanted else {
            app.quick[side] = None;
            continue;
        };
        if app.quick[side].as_ref().is_some_and(|(p, _)| candidates.contains(p)) {
            continue;
        }
        app.quick[side] = candidates.into_iter().find_map(|path| {
            // Pictures and spreadsheets need the whole file to decode.
            let (data, truncated) = app.fs.read(&path, 4 << 20).ok()?;
            let name = file_name(&path);
            let preview = (!truncated).then(|| app.viewers.preview(&name, &data)).flatten();
            let mut viewer = Viewer::new(name, data, truncated);
            if let Some(Ok(p)) = preview {
                viewer.set_preview(p);
            }
            Some((path, viewer))
        });
    }
}

fn draw_quick_view(buf: &mut Buffer, inner: Rect, app: &mut App, side: usize) {
    let p = &app.panels[1 - side];
    let Some(e) = p.current() else { return };
    let message = if e.is_dir {
        Some("Directory")
    } else if p.archive.is_some() {
        Some("Press F3 to view")
    } else if app.quick[side].is_none() {
        Some("Cannot read")
    } else {
        None
    };
    text(buf, inner.x, inner.y, inner.width, &e.name, HEAD);
    let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height.saturating_sub(1));
    match (message, &mut app.quick[side]) {
        (Some(m), _) => center(buf, inner, inner.y + 1, m, PANEL),
        (None, Some((_, viewer))) => draw_cached(buf, body, viewer, truecolor()),
        _ => {}
    }
}

fn draw_panel(buf: &mut Buffer, area: Rect, app: &mut App, side: usize) {
    let p = &app.panels[side];
    let active = app.active == side;
    frame_box(buf, area, "", PANEL, BorderType::Double);
    let title = match p.view {
        ViewMode::Info => "Info".to_string(),
        ViewMode::QuickView => "Quick view".to_string(),
        ViewMode::Tree => "Tree".to_string(),
        _ => match &p.archive {
            Some(a) => format!("{}:/{}", a.file.display(), a.inner),
            None => app.shown_path(&p.path),
        },
    };
    let mut title = tail(&title, area.width.saturating_sub(6) as usize);
    if !p.filter.is_empty() {
        title = format!("{title} [{}]", p.filter);
    }
    center(
        buf,
        area,
        area.y,
        &format!(" {title} "),
        if active { CURSOR } else { PANEL },
    );
    let inner = Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    );
    let list = list_area(area, app.options.mini_status);
    match p.view {
        ViewMode::Full => draw_full(buf, list, p, active),
        ViewMode::Brief => draw_brief(buf, list, p, active),
        ViewMode::Info => return draw_info(buf, inner, app, side),
        ViewMode::QuickView => return draw_quick_view(buf, inner, app, side),
        ViewMode::Tree => {
            if let Some(t) = &app.trees[side] {
                draw_tree(buf, inner, t, active, PANEL, CURSOR);
            }
            return;
        }
    }
    let (sel, bytes) = p.selection_stats();
    if app.options.mini_status && area.height > 6 {
        let y = list.bottom();
        text(buf, inner.x, y, inner.width, &"─".repeat(inner.width as usize), PANEL);
        if sel > 0 {
            center(
                buf,
                inner,
                y + 1,
                &format!("{} bytes in {sel} selected files", thousands(bytes)),
                MARK,
            );
        } else if let Some(e) = p.current() {
            let (d, t) = date(e);
            let mode = e.mode.map(|m| format!("{}  ", rwx(m))).unwrap_or_default();
            let right = format!(" {mode}{} {d} {t}", size_column(e));
            let w = inner.width.saturating_sub(right.chars().count() as u16);
            let name = if e.is_link {
                format!("{} →", e.name)
            } else {
                e.name.clone()
            };
            text(buf, inner.x, y + 1, w, &name, PANEL);
            text(buf, inner.x + w, y + 1, inner.width - w, &right, PANEL);
        }
    }
    if let Some((free, _)) = app.space[side] {
        let label = format!(" {} bytes free ", thousands(free));
        if label.len() + 2 < area.width as usize {
            center(buf, area, area.bottom() - 1, &label, PANEL);
        }
    }
}

/// `rwxr-xr-x`
fn rwx(mode: u32) -> String {
    (0..9)
        .map(|i| {
            if mode & (0o400 >> i) != 0 {
                b"rwxrwxrwx"[i] as char
            } else {
                '-'
            }
        })
        .collect()
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn draw_key_bar(buf: &mut Buffer, area: Rect, labels: [&str; 10]) {
    let w = area.width / 10;
    for (i, label) in labels.iter().enumerate() {
        let x = area.x + i as u16 * w;
        let cell = if i == 9 { area.right() - x } else { w };
        let n = (i + 1).to_string();
        text(buf, x, area.y, n.len() as u16, &n, BARE);
        text(
            buf,
            x + n.len() as u16,
            area.y,
            cell.saturating_sub(n.len() as u16 + 1),
            label,
            CURSOR,
        );
        text(buf, x + cell - 1, area.y, 1, " ", BARE);
    }
}

fn draw_panels(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let bar = u16::from(app.options.key_bar);
    let full_h = area.height.saturating_sub(1 + bar);
    // Half-height panels leave the lower part of the screen free, as in NC.
    let panels_h = if app.options.half_height {
        (full_h / 2).max(8).min(full_h)
    } else {
        full_h
    };
    refresh_side_panels(app);
    let half = area.width / 2;
    app.areas = [
        Rect::new(0, 0, half, panels_h),
        Rect::new(half, 0, area.width - half, panels_h),
    ];
    app.key_bar_area = Rect::new(0, area.height.saturating_sub(1), area.width, bar);
    let buf = f.buffer_mut();
    buf.set_style(area, BARE);
    for side in 0..2 {
        if app.visible[side] {
            draw_panel(buf, app.areas[side], app, side);
        }
    }
    if app.options.clock && app.visible[1] && app.menu.is_none() {
        let time = Local::now().format("%H:%M").to_string();
        text(buf, area.width.saturating_sub(6), 0, 5, &time, CURSOR);
    }
    let y = full_h;
    let shown = if app.options.path_prompt {
        app.shown_path(&app.panel().path)
    } else {
        String::new()
    };
    let prompt = format!("{}>", tail(&shown, area.width as usize / 2));
    let pw = (prompt.chars().count() as u16).min(area.width);
    text(buf, 0, y, pw, &prompt, BARE);
    let room = area.width - pw;
    let skip = scroll(app.cmd.cursor(), room.saturating_sub(1) as usize);
    let line: String = app.cmd.text().chars().skip(skip).collect();
    text(buf, pw, y, room, &line, BARE);
    if bar == 1 {
        draw_key_bar(
            buf,
            app.key_bar_area,
            [
                "Help", "Menu", "View", "Edit", "Copy", "RenMov", "Mkdir", "Delete", "PullDn", "Quit",
            ],
        );
    }
    if !app.search.is_empty() {
        let a = app.areas[app.active];
        let s = format!(" Search: {} ", app.search);
        text(
            buf,
            a.x + 2,
            a.bottom().saturating_sub(1),
            a.width.saturating_sub(4).min(s.len() as u16),
            &s,
            CURSOR,
        );
    }
    if app.dialog.is_none() && app.menu.is_none() {
        let x = pw + (app.cmd.cursor() - skip) as u16;
        f.set_cursor_position(Position::new(x.min(area.width.saturating_sub(1)), y));
    }
}

fn draw_menu(buf: &mut Buffer, app: &App, m: usize, item: usize) {
    let area = *buf.area();
    text(buf, 0, 0, area.width, "", CURSOR);
    for (i, title) in MENU_TITLES.iter().enumerate() {
        let style = if i == m { BARE } else { CURSOR };
        text(
            buf,
            2 + i as u16 * 12,
            0,
            title.len() as u16 + 2,
            &format!(" {title} "),
            style,
        );
    }
    let entries = menu(m);
    let w = 36.min(area.width);
    let x = (2 + m as u16 * 12).min(area.width - w);
    let h = (entries.len() as u16 + 2).min(area.height.saturating_sub(1));
    let rect = Rect::new(x, 1, w, h);
    frame_box(buf, rect, "", CURSOR, BorderType::Plain);
    let visible = h.saturating_sub(2) as usize;
    let top = scroll(item, visible);
    for (row, (i, entry)) in entries.iter().enumerate().skip(top).take(visible).enumerate() {
        let y = 2 + row as u16;
        match entry {
            None => text(buf, x + 1, y, w - 2, &"─".repeat(w as usize - 2), CURSOR),
            Some((label, key, command)) => {
                let check = if app.is_checked(*command) { "√" } else { " " };
                let gap = (w as usize - 4).saturating_sub(label.len() + key.len());
                let line = format!("{check}{label}{}{key} ", " ".repeat(gap));
                text(buf, x + 1, y, w - 2, &line, if i == item { BARE } else { CURSOR });
            }
        }
    }
}

fn popup(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h)
}

fn draw_dialog(f: &mut Frame, dialog: &Dialog) {
    let area = f.area();
    match dialog {
        Dialog::Message {
            title,
            text: body,
            error,
        } => {
            let lines: Vec<&str> = body.lines().collect();
            let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u16;
            let w = (longest + 6).max(36).min(area.width);
            let style = if *error { ERROR } else { DIALOG };
            // Long one-line errors wrap instead of being cut.
            let room = w.saturating_sub(4).max(1) as usize;
            let wrapped: Vec<String> = lines
                .iter()
                .flat_map(|l| {
                    let c: Vec<char> = l.chars().collect();
                    if c.is_empty() {
                        vec![String::new()]
                    } else {
                        c.chunks(room).map(|c| c.iter().collect()).collect()
                    }
                })
                .collect();
            let r = popup(area, w, wrapped.len() as u16 + 4);
            frame_box(f.buffer_mut(), r, title, style, BorderType::Double);
            for (i, l) in wrapped.iter().take(r.height.saturating_sub(3) as usize).enumerate() {
                text(
                    f.buffer_mut(),
                    r.x + 2,
                    r.y + 1 + i as u16,
                    r.width.saturating_sub(4),
                    l,
                    style,
                );
            }
            center(f.buffer_mut(), r, r.bottom().saturating_sub(2), "[ OK ]", DIALOG_FIELD);
        }
        Dialog::Confirm {
            title,
            text: body,
            then: _,
        } => {
            let lines: Vec<&str> = body.lines().collect();
            let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u16;
            let r = popup(area, (longest + 6).max(40), lines.len() as u16 + 4);
            frame_box(f.buffer_mut(), r, title, ERROR, BorderType::Double);
            for (i, l) in lines.iter().take(r.height.saturating_sub(3) as usize).enumerate() {
                center(f.buffer_mut(), r, r.y + 1 + i as u16, l, ERROR);
            }
            center(
                f.buffer_mut(),
                r,
                r.bottom().saturating_sub(2),
                "[ Yes (Enter) ]   [ No (Esc) ]",
                ERROR,
            );
        }
        Dialog::Input {
            title,
            prompt,
            line,
            then: _,
        } => {
            let r = popup(area, (area.width * 2 / 3).max(50), 6);
            frame_box(f.buffer_mut(), r, title, DIALOG, BorderType::Double);
            text(
                f.buffer_mut(),
                r.x + 2,
                r.y + 1,
                r.width.saturating_sub(4),
                prompt,
                DIALOG,
            );
            let room = r.width.saturating_sub(4);
            let skip = scroll(line.cursor(), room as usize);
            let shown: String = line.text().chars().skip(skip).collect();
            text(f.buffer_mut(), r.x + 2, r.y + 2, room, &shown, DIALOG_FIELD);
            center(f.buffer_mut(), r, r.y + 4, "Enter = OK   Esc = Cancel", DIALOG);
            f.set_cursor_position(Position::new(r.x + 2 + (line.cursor() - skip) as u16, r.y + 2));
        }
        Dialog::List {
            title,
            items,
            sel,
            then: _,
        } => {
            let longest = items.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u16;
            let r = popup(
                area,
                (longest + 6).max(30),
                (items.len() as u16 + 2).min(area.height.saturating_sub(4)),
            );
            frame_box(f.buffer_mut(), r, title, DIALOG, BorderType::Double);
            let h = r.height.saturating_sub(2) as usize;
            let top = scroll(*sel, h);
            for (row, (i, l)) in items.iter().enumerate().skip(top).take(h).enumerate() {
                let style = if i == *sel { DIALOG_FIELD } else { DIALOG };
                text(
                    f.buffer_mut(),
                    r.x + 1,
                    r.y + 1 + row as u16,
                    r.width - 2,
                    &format!(" {l}"),
                    style,
                );
            }
        }
        Dialog::Tree(tree) => {
            let r = popup(area, area.width * 2 / 3, area.height.saturating_sub(4));
            frame_box(f.buffer_mut(), r, "Directory tree", DIALOG, BorderType::Double);
            let inner = Rect::new(r.x + 2, r.y + 1, r.width.saturating_sub(4), r.height.saturating_sub(2));
            draw_tree(f.buffer_mut(), inner, tree, true, DIALOG, DIALOG_FIELD);
        }
        Dialog::Colours { .. } => {}
        Dialog::Attributes {
            targets,
            mode,
            readonly,
            touch,
            sel,
        } => {
            let mut rows: Vec<(bool, &str)> = match mode {
                Some(m) => [
                    "Owner read",
                    "Owner write",
                    "Owner execute",
                    "Group read",
                    "Group write",
                    "Group execute",
                    "Others read",
                    "Others write",
                    "Others execute",
                ]
                .iter()
                .enumerate()
                .map(|(i, l)| (m & (0o400 >> i) != 0, *l))
                .collect(),
                None => vec![(*readonly, "Read only")],
            };
            rows.push((*touch, "Set date and time to now"));
            let r = popup(area, 44, rows.len() as u16 + 5);
            frame_box(f.buffer_mut(), r, "File attributes", DIALOG, BorderType::Double);
            let what = match targets.as_slice() {
                [one] => file_name(one),
                many => format!("{} items", many.len()),
            };
            center(f.buffer_mut(), r, r.y + 1, &what, DIALOG);
            for (i, (on, label)) in rows.iter().enumerate() {
                let style = if i == *sel { DIALOG_FIELD } else { DIALOG };
                let line = format!("[{}] {label}", if *on { 'x' } else { ' ' });
                text(
                    f.buffer_mut(),
                    r.x + 3,
                    r.y + 2 + i as u16,
                    r.width.saturating_sub(6),
                    &line,
                    style,
                );
            }
            center(
                f.buffer_mut(),
                r,
                r.bottom().saturating_sub(2),
                "Space = toggle   Enter = set",
                DIALOG,
            );
        }
    }
}

/// Drawn after the colour remap, so that each sample shows its own element's colours.
fn draw_colours(f: &mut Frame, app: &App, sel: usize) {
    let r = popup(f.area(), 46, ELEMENTS.len() as u16 + 5);
    let buf = f.buffer_mut();
    frame_box(buf, r, "Colours", DIALOG, BorderType::Double);
    for (i, (label, _, _)) in ELEMENTS.iter().enumerate() {
        let (fg, bg) = app.palette.get(i);
        let y = r.y + 1 + i as u16;
        text(buf, r.x + 2, y, 2, if i == sel { "► " } else { "  " }, DIALOG);
        text(
            buf,
            r.x + 4,
            y,
            r.width.saturating_sub(6),
            &format!(" {label} "),
            st(fg, bg),
        );
    }
    center(
        buf,
        r,
        r.bottom().saturating_sub(3),
        "←→ text  PgUp/PgDn background",
        DIALOG,
    );
    center(buf, r, r.bottom().saturating_sub(2), "Del default   Enter done", DIALOG);
}

fn draw_viewer(f: &mut Frame, v: &mut Viewer) {
    let area = f.area();
    let body = Rect::new(0, 1, area.width, area.height.saturating_sub(2));
    let buf = f.buffer_mut();
    buf.set_style(area, PANEL);
    if let Some((w, h, pixels)) = v.picture() {
        draw_picture(buf, body, w, h, pixels, truecolor());
    }
    let (width, top, left) = (body.width as usize, v.top, v.left);
    let rows = v.rows(width);
    let total = rows.len();
    for (i, row) in rows.iter().skip(top).take(body.height as usize).enumerate() {
        let shown: String = row.chars().skip(left).collect();
        text(buf, 0, body.y + i as u16, body.width, &shown, PANEL);
    }
    let percent = ((top + body.height as usize).min(total) * 100)
        .checked_div(total)
        .unwrap_or(100);
    let note = if v.truncated { " (first 16 MB)" } else { "" };
    let head = match v.picture() {
        Some((w, h, _)) => format!(" View: {}   picture, shown at up to {w}x{h}", v.title),
        None => format!(" View: {}{note}   line {}/{total}   {percent}%", v.title, top + 1),
    };
    text(buf, 0, 0, area.width, &head, CURSOR);
    let wrap = if v.wrap { "Unwrap" } else { "Wrap" };
    let hex = if v.hex { "Text" } else { "Hex" };
    let format = match (&v.preview, v.formatted) {
        (None, _) => "",
        (Some(_), true) => "Raw",
        (Some(_), false) => "Format",
    };
    draw_key_bar(
        buf,
        Rect::new(0, area.height - 1, area.width, 1),
        ["", wrap, "Quit", hex, "", "", "Search", format, "Print", "Quit"],
    );
}

fn draw_editor(f: &mut Frame, e: &mut Editor, show_cursor: bool) {
    let area = f.area();
    let body = Rect::new(0, 1, area.width, area.height.saturating_sub(2));
    e.height = body.height as usize;
    let b = &e.buffer;
    // Column on screen, with tabs expanded.
    let column = printable(&b.lines()[b.row][..b.col].iter().collect::<String>())
        .chars()
        .count();
    e.top = e.top.min(b.row).max((b.row + 1).saturating_sub(e.height));
    e.left = e.left.min(column).max((column + 1).saturating_sub(body.width as usize));
    let buf = f.buffer_mut();
    buf.set_style(area, PANEL);
    let block = b.block_range().or(b.block.0.map(|s| (s, s)));
    for (i, line) in b.lines().iter().enumerate().skip(e.top).take(e.height) {
        let shown: String = printable(&line.iter().collect::<String>())
            .chars()
            .skip(e.left)
            .collect();
        let style = if block.is_some_and(|(a, z)| (a..=z).contains(&i)) {
            CURSOR
        } else {
            PANEL
        };
        text(buf, 0, body.y + (i - e.top) as u16, body.width, &shown, style);
    }
    let head = format!(
        " Edit: {}{}   line {}/{} col {}{}",
        tail(&e.path.display().to_string(), area.width as usize / 2),
        if b.modified { " *" } else { "" },
        b.row + 1,
        b.lines().len(),
        column + 1,
        if b.overwrite { "  OVR" } else { "" },
    );
    text(buf, 0, 0, area.width, &head, CURSOR);
    draw_key_bar(
        buf,
        Rect::new(0, area.height - 1, area.width, 1),
        [
            "", "Save", "Mark", "Replac", "Copy", "Move", "Search", "Delete", "", "Quit",
        ],
    );
    if show_cursor {
        f.set_cursor_position(Position::new((column - e.left) as u16, body.y + (b.row - e.top) as u16));
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    if f.area().width < 40 || f.area().height < 10 {
        let area = f.area();
        center(f.buffer_mut(), area, area.height / 2, "Terminal too small", BARE);
        return;
    }
    let show_cursor = app.dialog.is_none();
    match &mut app.screen {
        Screen::Panels => draw_panels(f, app),
        Screen::Viewer(v) => draw_viewer(f, v),
        Screen::Editor(e) => draw_editor(f, e, show_cursor),
    }
    if let Some((m, item)) = app.menu {
        draw_menu(f.buffer_mut(), app, m, item);
    }
    if let Some(d) = &app.dialog {
        draw_dialog(f, d);
    }
    app.theme.apply(&app.palette, f.buffer_mut());
    if let Some(Dialog::Colours { sel }) = app.dialog {
        draw_colours(f, app, sel);
    }
}

/// The box shown while a long operation runs, or when it needs an answer.
pub fn draw_progress(f: &mut Frame, title: &str, lines: &[String], style_error: bool) {
    let area = f.area();
    let style = if style_error { ERROR } else { DIALOG };
    let r = popup(area, (area.width * 2 / 3).max(50), lines.len() as u16 + 4);
    frame_box(f.buffer_mut(), r, title, style, BorderType::Double);
    for (i, l) in lines.iter().enumerate() {
        let room = r.width.saturating_sub(4);
        text(
            f.buffer_mut(),
            r.x + 2,
            r.y + 2 + i as u16,
            room,
            &tail(l, room as usize),
            style,
        );
    }
}
