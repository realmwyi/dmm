//! Reading and editing gameinfo.gi (Valve KeyValues) without reformatting it.
use crate::Result;

const TAG: &str = "// DMM";

#[derive(Debug, PartialEq)]
enum Tok<'a> {
    Open,
    Close,
    Str(&'a str),
    /// A `[$CONDITION]` after a value.
    Cond,
}

fn tokens(text: &str) -> Vec<(Tok<'_>, usize, usize)> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let start = i;
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => {
                i += 1;
                out.push((Tok::Open, start, i));
            }
            b'}' => {
                i += 1;
                out.push((Tok::Close, start, i));
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                let end = i.min(b.len());
                i = (end + 1).min(b.len());
                out.push((Tok::Str(text.get(start + 1..end).unwrap_or("")), start, i));
            }
            b'[' => {
                while i < b.len() && b[i] != b']' && b[i] != b'\n' {
                    i += 1;
                }
                i = (i + 1).min(b.len());
                out.push((Tok::Cond, start, i));
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                while i < b.len() && !b[i].is_ascii_whitespace() && !b"{}\"".contains(&b[i]) {
                    i += 1;
                }
                out.push((Tok::Str(&text[start..i]), start, i));
            }
        }
    }
    out
}

/// One `key value` or `key { }` entry.
pub struct Entry {
    /// Lowercased keys from the root down to this entry.
    pub path: String,
    pub value: Option<String>,
    pub start: usize,
    pub end: usize,
}

pub fn entries(text: &str) -> Result<Vec<Entry>> {
    let bad = || "gameinfo.gi is damaged (unmatched braces)".to_string();
    let toks = tokens(text);
    let mut out: Vec<Entry> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut key: Option<(String, usize)> = None;
    for (tok, start, end) in toks {
        match tok {
            Tok::Str(s) => match key.take() {
                None => key = Some((s.to_ascii_lowercase(), start)),
                Some((k, at)) => {
                    let path = join(&out, &stack, &k);
                    out.push(Entry { path, value: Some(s.to_string()), start: at, end });
                }
            },
            Tok::Open => {
                let (k, at) = key.take().ok_or_else(bad)?;
                let path = join(&out, &stack, &k);
                stack.push(out.len());
                out.push(Entry { path, value: None, start: at, end });
            }
            Tok::Close => {
                let i = stack.pop().ok_or_else(bad)?;
                out[i].end = end;
                key = None;
            }
            Tok::Cond => {}
        }
    }
    if !stack.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

fn join(out: &[Entry], stack: &[usize], key: &str) -> String {
    match stack.last() {
        Some(&i) => format!("{}/{key}", out[i].path),
        None => key.to_string(),
    }
}

fn search_paths(all: &[Entry]) -> Result<&Entry> {
    all.iter()
        .find(|e| e.path == "gameinfo/filesystem/searchpaths" && e.value.is_none())
        .ok_or_else(|| "This doesn't look like Deadlock's gameinfo.gi".to_string())
}

fn mounts(all: &[Entry]) -> impl Iterator<Item = &Entry> {
    all.iter().filter(|e| e.path.starts_with("gameinfo/filesystem/searchpaths/") && e.value.is_some())
}

/// Every folder the game loads through a `Game` line, lowercased.
pub fn game_paths(text: &str) -> Vec<String> {
    let Ok(all) = entries(text) else { return Vec::new() };
    mounts(&all)
        .filter(|e| e.path.ends_with("/game"))
        .filter_map(|e| e.value.as_ref().map(|v| v.to_ascii_lowercase().replace('\\', "/")))
        .collect()
}

pub fn has_mods_line(text: &str) -> bool {
    game_paths(text).iter().any(|p| p.trim_end_matches('/') == "citadel/addons")
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Adds the citadel/addons search path. `None` when it is already there.
pub fn add_mods_line(text: &str) -> Result<Option<String>> {
    let all = entries(text)?;
    search_paths(&all)?;
    if has_mods_line(text) {
        return Ok(None);
    }
    let first = mounts(&all)
        .find(|e| e.path.ends_with("/game"))
        .ok_or("gameinfo.gi has no Game search path")?;
    let has = |role: &str| mounts(&all).any(|e| e.path.ends_with(role));
    let at = line_start(text, first.start);
    let indent: String = text[at..first.start].chars().take_while(|c| c.is_whitespace()).collect();
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines = format!("{indent}Game citadel/addons {TAG}{nl}");
    // Without explicit Mod and Write lines the engine would take the first
    // Game path for them and start writing into the mods folder.
    for (role, key) in [("/mod", "Mod"), ("/write", "Write")] {
        if !has(role) {
            lines.push_str(&format!("{indent}{key} citadel {TAG}{nl}"));
        }
    }
    // A one-line block has other text before the entry: insert right there.
    let at = if text[at..first.start].trim().is_empty() { at } else { first.start };
    let lines = if at == first.start { format!("{nl}{lines}") } else { lines };
    Ok(Some(format!("{}{lines}{}", &text[..at], &text[at..])))
}

/// Removes the lines this app added.
pub fn strip_ours(text: &str) -> String {
    text.split_inclusive('\n').filter(|l| !l.trim_end().ends_with(TAG)).collect()
}

/// Removes lines that mount another manager's profile folders.
pub fn strip_profile_mounts(text: &str) -> Result<String> {
    let all = entries(text)?;
    let mut cut: Vec<(usize, usize)> = mounts(&all)
        .filter(|e| e.value.as_deref().is_some_and(is_foreign_mount))
        .map(|e| {
            let end = text[e.end..].find('\n').map_or(text.len(), |i| e.end + i + 1);
            (line_start(text, e.start), end)
        })
        .collect();
    cut.sort();
    cut.dedup();
    let mut out = text.to_string();
    for (a, b) in cut.into_iter().rev() {
        out.replace_range(a..b, "");
    }
    Ok(out)
}

/// A mount under citadel/addons other than the folder itself.
pub fn is_foreign_mount(value: &str) -> bool {
    let v = value.to_ascii_lowercase().replace('\\', "/");
    let v = v.trim_end_matches('/');
    v.starts_with("citadel/addons") && v != "citadel/addons"
}

/// `config` with its search paths replaced by `stock`'s, so a downloaded config
/// can never change which folders the game loads.
pub fn with_search_paths_of(config: &str, stock: &str) -> Result<String> {
    let c = entries(config)?;
    let s = entries(stock)?;
    let (c, s) = (search_paths(&c)?, search_paths(&s)?);
    Ok(format!("{}{}{}", &config[..c.start], &stock[s.start..s.end], &config[c.end..]))
}

pub fn validate(text: &str) -> Result<()> {
    search_paths(&entries(text)?).map(|_| ())
}

/// Settings present in `stock` that `config` lacks, a sign it predates an update.
pub fn missing_keys(config: &str, stock: &str) -> Vec<String> {
    let (Ok(c), Ok(s)) = (entries(config), entries(stock)) else { return Vec::new() };
    let have: std::collections::HashSet<&str> = c.iter().map(|e| e.path.as_str()).collect();
    let mut out: Vec<String> = s
        .iter()
        .map(|e| e.path.as_str())
        .filter(|p| !p.contains("/convars") && !p.contains("/searchpaths") && !have.contains(p))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}
