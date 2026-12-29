//! Viewers for databases, spreadsheets, word processor files and pictures.

use std::io::{Cursor, Read};

use calamine::Reader;
use rc_application::Previewer;
use rc_domain::Preview;

const ROWS: usize = 5000;
/// Pictures are reduced to this before they reach the screen.
const SIDE: u32 = 320;

pub struct Viewers;

impl Previewer for Viewers {
    fn preview(&self, name: &str, data: &[u8]) -> Option<Result<Preview, String>> {
        let ext = name.rsplit_once('.')?.1.to_lowercase();
        Some(match ext.as_str() {
            "csv" => Ok(Preview::Table(delimited(data, b','))),
            "tsv" => Ok(Preview::Table(delimited(data, b'\t'))),
            "dbf" => dbf(data),
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => spreadsheet(data),
            "docx" => office_text(data, "word/document.xml", "</w:p>"),
            "odt" => office_text(data, "content.xml", "</text:p>"),
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp" => picture(data),
            "pcx" => paintbrush(data),
            "wk1" | "wks" => lotus(data),
            "ws" => Ok(Preview::Text(wordstar(data))),
            "wp" | "wp5" | "wpd" => wordperfect(data),
            _ => return None,
        })
    }
}

fn text_of(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn delimited(data: &[u8], separator: u8) -> Vec<Vec<String>> {
    let text = String::from_utf8_lossy(data);
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if rows.len() >= ROWS {
            break;
        }
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            c if !quoted && c == separator as char => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// dBase III/IV: a 32-byte header, 32-byte field descriptors, fixed-width records.
fn dbf(data: &[u8]) -> Result<Preview, String> {
    let bad = || "not a dBase file".to_string();
    let header = data.get(..32).ok_or_else(bad)?;
    let records = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let header_len = u16::from_le_bytes([header[8], header[9]]) as usize;
    let record_len = u16::from_le_bytes([header[10], header[11]]) as usize;
    let mut fields = Vec::new();
    let mut at = 32;
    while at + 32 <= header_len && data.get(at).is_some_and(|&b| b != 0x0d) {
        let f = data.get(at..at + 32).ok_or_else(bad)?;
        let name = f[..11].split(|&b| b == 0).next().unwrap_or_default();
        fields.push((String::from_utf8_lossy(name).into_owned(), f[16] as usize));
        at += 32;
    }
    if fields.is_empty() || record_len == 0 {
        return Err(bad());
    }
    let mut rows = vec![fields.iter().map(|f| f.0.clone()).collect::<Vec<_>>()];
    let body = data.get(header_len..).ok_or_else(bad)?;
    for record in body.chunks_exact(record_len).take(records.min(ROWS)) {
        // A '*' in the first byte marks a deleted record.
        if record[0] == b'*' {
            continue;
        }
        let mut at = 1;
        rows.push(
            fields
                .iter()
                .map(|&(_, len)| {
                    let cell = record.get(at..at + len).unwrap_or_default();
                    at += len;
                    String::from_utf8_lossy(cell).trim().to_string()
                })
                .collect(),
        );
    }
    Ok(Preview::Table(rows))
}

fn spreadsheet(data: &[u8]) -> Result<Preview, String> {
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(data)).map_err(text_of)?;
    let range = book
        .worksheet_range_at(0)
        .ok_or("the workbook has no sheets")?
        .map_err(text_of)?;
    let rows = range
        .rows()
        .take(ROWS)
        .map(|r| r.iter().map(ToString::to_string).collect())
        .collect();
    Ok(Preview::Table(rows))
}

/// The text of a zipped XML document: tags removed, paragraphs kept.
fn office_text(data: &[u8], member: &str, paragraph: &str) -> Result<Preview, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(text_of)?;
    let mut xml = String::new();
    zip.by_name(member)
        .map_err(text_of)?
        .take(8 << 20)
        .read_to_string(&mut xml)
        .map_err(text_of)?;
    let xml = xml.replace(paragraph, &format!("\n{paragraph}"));
    let mut out = String::new();
    let mut tag = false;
    for c in xml.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    Ok(Preview::Text(out.replace("&amp;", "&")))
}

fn picture(data: &[u8]) -> Result<Preview, String> {
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(text_of)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let small = reader.decode().map_err(text_of)?.thumbnail(SIDE, SIDE).to_rgb8();
    let (width, height) = small.dimensions();
    Ok(Preview::Image {
        width,
        height,
        pixels: small.pixels().map(|p| p.0).collect(),
    })
}

fn paintbrush(data: &[u8]) -> Result<Preview, String> {
    let mut pcx = pcx::Reader::new(Cursor::new(data)).map_err(text_of)?;
    let (width, height) = (pcx.width() as usize, pcx.height() as usize);
    if width * height > 16 << 20 {
        return Err("picture is too large".into());
    }
    let mut pixels = vec![[0u8; 3]; width * height];
    if pcx.is_paletted() {
        let mut indexed = vec![0u8; width * height];
        for row in indexed.chunks_mut(width.max(1)) {
            pcx.next_row_paletted(row).map_err(text_of)?;
        }
        let mut palette = [0u8; 768];
        pcx.read_palette(&mut palette).map_err(text_of)?;
        for (p, i) in pixels.iter_mut().zip(indexed) {
            let at = i as usize * 3;
            *p = [palette[at], palette[at + 1], palette[at + 2]];
        }
    } else {
        let (mut r, mut g, mut b) = (vec![0; width], vec![0; width], vec![0; width]);
        for row in pixels.chunks_mut(width.max(1)) {
            pcx.next_row_rgb_separate(&mut r, &mut g, &mut b).map_err(text_of)?;
            for (x, p) in row.iter_mut().enumerate() {
                *p = [r[x], g[x], b[x]];
            }
        }
    }
    let full = image::RgbImage::from_raw(width as u32, height as u32, pixels.concat()).ok_or("bad picture")?;
    let small = image::DynamicImage::ImageRgb8(full).thumbnail(SIDE, SIDE).to_rgb8();
    let (width, height) = small.dimensions();
    Ok(Preview::Image {
        width,
        height,
        pixels: small.pixels().map(|p| p.0).collect(),
    })
}

/// Lotus 1-2-3 release 1 and 2: a stream of (opcode, length, body) records.
fn lotus(data: &[u8]) -> Result<Preview, String> {
    if data.get(..4) != Some(&[0, 0, 2, 0]) {
        return Err("not a Lotus 1-2-3 worksheet".into());
    }
    let mut cells = std::collections::BTreeMap::new();
    let mut at = 0;
    while let Some(head) = data.get(at..at + 4) {
        let op = u16::from_le_bytes([head[0], head[1]]);
        let len = u16::from_le_bytes([head[2], head[3]]) as usize;
        let Some(body) = data.get(at + 4..at + 4 + len) else {
            break;
        };
        at += 4 + len;
        if op == 1 {
            break;
        }
        // Cell records: format byte, column, row, value.
        let Some(value) = body.get(5..) else { continue };
        let text = match op {
            0x0d if value.len() >= 2 => i16::from_le_bytes([value[0], value[1]]).to_string(),
            0x0e | 0x10 if value.len() >= 8 => {
                f64::from_le_bytes(value[..8].try_into().unwrap_or_default()).to_string()
            }
            // A label starts with its alignment character and ends with NUL.
            0x0f => String::from_utf8_lossy(value.get(1..).unwrap_or_default())
                .trim_end_matches('\0')
                .to_string(),
            _ => continue,
        };
        let column = u16::from_le_bytes([body[1], body[2]]) as usize;
        let row = u16::from_le_bytes([body[3], body[4]]) as usize;
        if row < ROWS && column < 256 {
            cells.insert((row, column), text);
        }
    }
    let width = cells.keys().map(|k| k.1 + 1).max().ok_or("the worksheet is empty")?;
    let height = cells.keys().map(|k| k.0 + 1).max().unwrap_or(0);
    let row = |r| {
        (0..width)
            .map(|c| cells.get(&(r, c)).cloned().unwrap_or_default())
            .collect()
    };
    Ok(Preview::Table((0..height).map(row).collect()))
}

/// WordStar marks word ends with the high bit and formats with control codes.
fn wordstar(data: &[u8]) -> String {
    data.iter()
        .take_while(|&&b| b != 0x1a)
        .map(|&b| (b & 0x7f) as char)
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect()
}

/// WordPerfect 5 and later: the text starts at the offset in the header; formatting
/// functions are bracketed by their code byte at both ends.
fn wordperfect(data: &[u8]) -> Result<Preview, String> {
    if data.get(..4) != Some(b"\xffWPC") {
        return Err("not a WordPerfect 5 or later document".into());
    }
    let start = data
        .get(4..8)
        .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()) as usize);
    let mut bytes = data.get(start..).ok_or("damaged document")?.iter().copied();
    let mut out = String::new();
    while let Some(b) = bytes.next() {
        match b {
            0x0a | 0x0d => out.push('\n'),
            0x0b | 0x0c | 0x80 | 0x8c => out.push(' '),
            0x20..=0x7e => out.push(b as char),
            0xc0..=0xfe => {
                // Skip to the closing copy of the function code.
                bytes.by_ref().find(|&c| c == b);
            }
            _ => {}
        }
    }
    Ok(Preview::Text(out))
}
