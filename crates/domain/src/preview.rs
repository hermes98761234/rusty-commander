//! What a file viewer produces for formats other than plain text.

#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Table(Vec<Vec<String>>),
    Text(String),
    Image {
        width: u32,
        height: u32,
        pixels: Vec<[u8; 3]>,
    },
}

const CELL_LIMIT: usize = 40;

/// Aligns a table into text lines, with a rule under the first row.
pub fn table_lines(rows: &[Vec<String>]) -> Vec<String> {
    let clean = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(CELL_LIMIT)
            .collect::<String>()
    };
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            let w = clean(cell).chars().count();
            match widths.get_mut(i) {
                Some(old) => *old = (*old).max(w),
                None => widths.push(w),
            }
        }
    }
    let mut out = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        let cells: Vec<String> = widths
            .iter()
            .enumerate()
            .map(|(i, &w)| format!("{:<w$}", clean(row.get(i).map_or("", String::as_str))))
            .collect();
        out.push(cells.join(" │ "));
        if n == 0 {
            out.push(widths.iter().map(|&w| "─".repeat(w)).collect::<Vec<_>>().join("─┼─"));
        }
    }
    out
}
