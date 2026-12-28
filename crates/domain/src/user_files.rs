//! The user menu (`nc.mnu`) and extension associations (`nc.ext`) formats.

use crate::matches_mask;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub hotkey: char,
    pub title: String,
    pub commands: Vec<String>,
}

/// `k: Title` starts an item; indented lines below are its commands.
/// Lines starting with `#` are comments.
pub fn parse_menu(src: &str) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(item) = items.last_mut() {
                item.commands.push(trimmed.to_string());
            }
        } else if let Some((key, title)) = trimmed.split_once(':') {
            if let Some(hotkey) = key.trim().chars().next() {
                items.push(MenuItem {
                    hotkey,
                    title: title.trim().to_string(),
                    commands: Vec::new(),
                });
            }
        }
    }
    items
}

/// First `mask: command` line whose mask matches the file name.
pub fn association_for(src: &str, name: &str) -> Option<String> {
    src.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(':'))
        .find(|(mask, _)| matches_mask(mask, name))
        .map(|(_, cmd)| cmd.trim().to_string())
        .filter(|cmd| !cmd.is_empty())
}

/// NC placeholders: `!.!` file name, `!` name without extension,
/// `!\` current directory, `!!` a literal `!`. Values are inserted through `quote`.
pub fn expand_placeholders(cmd: &str, file: &str, dir: &str, quote: impl Fn(&str) -> String) -> String {
    let stem = match file.rfind('.') {
        Some(i) if i > 0 => &file[..i],
        _ => file,
    };
    let mut out = String::new();
    let mut rest = cmd;
    while let Some(i) = rest.find('!') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let (value, len) = if rest.starts_with("!.!") {
            (quote(file), 3)
        } else if rest.starts_with("!\\") {
            (quote(dir), 2)
        } else if rest.starts_with("!!") {
            ("!".to_string(), 2)
        } else {
            (quote(stem), 1)
        };
        out.push_str(&value);
        rest = &rest[len..];
    }
    out + rest
}
