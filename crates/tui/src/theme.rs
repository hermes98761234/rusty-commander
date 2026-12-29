//! Colour schemes: the drawing code uses the classic palette, the others remap it.

use ratatui::buffer::Buffer;
use ratatui::style::Color;

pub const COLOURS: [Color; 16] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

/// The screen elements the colour editor offers, with their classic (text, background).
pub const ELEMENTS: [(&str, Color, Color); 8] = [
    ("Panel files", Color::LightCyan, Color::Blue),
    ("Directories", Color::White, Color::Blue),
    ("Headers and marked files", Color::LightYellow, Color::Blue),
    ("Cursor, menus, key bar", Color::Black, Color::Cyan),
    ("Marked file under cursor", Color::LightYellow, Color::Cyan),
    ("Dialogs", Color::Black, Color::Gray),
    ("Warnings", Color::White, Color::Red),
    ("Command line", Color::Gray, Color::Black),
];

/// The user's own colours, per element.
#[derive(Clone, Copy, Default)]
pub struct Palette(pub [Option<(Color, Color)>; 8]);

impl Palette {
    pub fn get(&self, i: usize) -> (Color, Color) {
        self.0[i].unwrap_or((ELEMENTS[i].1, ELEMENTS[i].2))
    }

    /// Steps the text or background colour of an element.
    pub fn cycle(&mut self, i: usize, background: bool, step: usize) {
        let (mut fg, mut bg) = self.get(i);
        let c = if background { &mut bg } else { &mut fg };
        let at = COLOURS.iter().position(|x| x == c).unwrap_or(0);
        *c = COLOURS[(at + step) % COLOURS.len()];
        self.0[i] = Some((fg, bg));
    }

    /// `3,4`: indexes of text and background in `COLOURS`.
    pub fn encode(&self, i: usize) -> Option<String> {
        let at = |c| COLOURS.iter().position(|x| *x == c).unwrap_or(0);
        self.0[i].map(|(f, b)| format!("{},{}", at(f), at(b)))
    }

    pub fn decode(&mut self, i: usize, text: &str) {
        let colour = |s: &str| s.parse::<usize>().ok().and_then(|n| COLOURS.get(n).copied());
        if let Some((f, b)) = text.split_once(',') {
            self.0[i] = colour(f).zip(colour(b));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    Classic,
    Black,
    Monochrome,
    Green,
}

impl Theme {
    pub const ALL: [Theme; 4] = [Self::Classic, Self::Black, Self::Monochrome, Self::Green];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic blue",
            Self::Black => "Black",
            Self::Monochrome => "Black and white",
            Self::Green => "Green screen",
        }
    }

    /// RGB and indexed colours (pictures) are left alone.
    fn map(self, c: Color) -> Color {
        use Color::*;
        match self {
            Self::Classic => c,
            Self::Black => match c {
                Blue => Black,
                other => other,
            },
            Self::Monochrome => match c {
                Blue | Black => Black,
                Cyan | Gray | Red => Gray,
                DarkGray => DarkGray,
                LightCyan | LightGreen => Gray,
                LightYellow | Yellow | White => White,
                other => other,
            },
            Self::Green => match c {
                Blue | Black => Black,
                Cyan | Gray => Green,
                LightCyan => Green,
                LightYellow | White | LightGreen => LightGreen,
                Red => DarkGray,
                other => other,
            },
        }
    }

    /// The user's colour for an element wins over the scheme.
    pub fn apply(self, palette: &Palette, buf: &mut Buffer) {
        if self == Self::Classic && palette.0.iter().all(Option::is_none) {
            return;
        }
        for cell in &mut buf.content {
            let own = ELEMENTS
                .iter()
                .position(|e| (e.1, e.2) == (cell.fg, cell.bg))
                .and_then(|i| palette.0[i]);
            (cell.fg, cell.bg) = own.unwrap_or_else(|| (self.map(cell.fg), self.map(cell.bg)));
        }
    }
}
