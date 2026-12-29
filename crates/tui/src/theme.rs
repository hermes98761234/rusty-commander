//! Colour schemes: the drawing code uses the classic palette, the others remap it.

use ratatui::buffer::Buffer;
use ratatui::style::Color;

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

    pub fn apply(self, buf: &mut Buffer) {
        if self == Self::Classic {
            return;
        }
        for cell in &mut buf.content {
            cell.fg = self.map(cell.fg);
            cell.bg = self.map(cell.bg);
        }
    }
}
