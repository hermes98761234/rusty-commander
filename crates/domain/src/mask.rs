/// DOS-style file masks: `*`, `?`, several masks separated by `;` or `,`.
/// Case-insensitive; `*.*` matches every name, as it did in NC.
pub fn matches_mask(masks: &str, name: &str) -> bool {
    let name: Vec<char> = name.to_lowercase().chars().collect();
    masks
        .split([';', ','])
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .any(|m| m == "*.*" || glob(&m.to_lowercase().chars().collect::<Vec<_>>(), &name))
}

// Iterative wildcard match with single-star backtracking: O(n*m), no recursion.
fn glob(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}
