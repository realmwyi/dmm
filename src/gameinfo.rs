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
    let mut i = if text.starts_with('\u{feff}') { 3 } else { 0 };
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

pub const ADDONS: &str = "citadel/addons";
/// Our own folder, used when another manager's files fill citadel/addons.
pub const OWN: &str = "citadel/addons/dmm-own";

pub fn has_mount(text: &str, mount: &str) -> bool {
    game_paths(text).iter().any(|p| p.trim_end_matches('/') == mount)
}

pub fn has_mods_line(text: &str) -> bool {
    has_mount(text, ADDONS)
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Adds the citadel/addons search path. `None` when it is already there.
pub fn add_mods_line(text: &str) -> Result<Option<String>> {
    add_mount(text, ADDONS)
}

pub fn add_mount(text: &str, mount: &str) -> Result<Option<String>> {
    let all = entries(text)?;
    search_paths(&all)?;
    if has_mount(text, mount) {
        return Ok(None);
    }
    let first = mounts(&all)
        .find(|e| e.path.ends_with("/game"))
        .ok_or("gameinfo.gi has no Game search path")?;
    let has = |role: &str| mounts(&all).any(|e| e.path.ends_with(role));
    let at = line_start(text, first.start);
    let indent: String = text[at..first.start].chars().take_while(|c| c.is_whitespace()).collect();
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines = format!("{indent}Game {mount} {TAG}{nl}");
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

/// Removes every mount below citadel/addons except `keep`.
pub fn strip_mounts(text: &str, keep: &str) -> Result<String> {
    let all = entries(text)?;
    let mut cut: Vec<(usize, usize)> = mounts(&all)
        .filter(|e| e.path.ends_with("/game") && e.value.as_deref().is_some_and(|v| is_addons_mount(v) && !same_mount(v, keep)))
        .map(|e| {
            let end = text[e.end..].find('\n').map_or(text.len(), |i| e.end + i + 1);
            let start = line_start(text, e.start);
            // Only take whole lines when nothing else is on them.
            let comment = text[e.end..end].trim();
            if text[start..e.start].trim().is_empty() && (comment.is_empty() || comment.starts_with("//")) {
                (start, end)
            } else {
                (e.start, e.end)
            }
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

fn same_mount(value: &str, mount: &str) -> bool {
    value.replace('\\', "/").trim_end_matches('/').eq_ignore_ascii_case(mount)
}

/// citadel/addons, a folder in it, or a sibling such as citadel/addons2.
pub fn is_addons_mount(value: &str) -> bool {
    value.to_ascii_lowercase().replace('\\', "/").starts_with(ADDONS)
}

/// The text without its search paths, which managers and this app change.
/// What remains tells whether a config is still in place.
pub fn without_search_paths(text: &str) -> String {
    match entries(text) {
        Ok(all) => match search_paths(&all) {
            Ok(sp) => format!("{}{}", &text[..sp.start], &text[sp.end..]),
            Err(_) => text.to_string(),
        },
        Err(_) => text.to_string(),
    }
}

/// Engine sections a performance config may tune. The rest describes the game
/// itself and must always come from the installed version.
const TUNABLE: &[&str] = &["rendersystem", "scenesystem", "worldrenderer", "particles", "engine2"];
/// Settings a config must not touch: cheats, game speed, and one known to
/// crash the game.
const DENIED: &[&str] = &["sv_cheats", "host_timescale", "timescale"];

fn tunable(path: &str) -> bool {
    let mut parts = path.split('/').skip(1);
    parts.next().is_some_and(|s| TUNABLE.contains(&s)) && !path.contains("/renderingpipeline")
}

fn convar(path: &str) -> Option<&str> {
    path.strip_prefix("gameinfo/convars/").filter(|n| !n.contains('/'))
}

/// The game build this file shipped with.
pub fn version(text: &str) -> Option<String> {
    entries(text).ok()?.into_iter().find(|e| e.path == "gameinfo/pgiversion")?.value
}

/// `stock` with the settings of `config` laid over it. Everything a config
/// doesn't tune stays as the installed game version wants it.
pub fn apply_config(stock: &str, config: &str) -> Result<String> {
    overlay(stock, config)?.ok_or_else(|| "This config changes nothing in your game version".into())
}

/// `None` when `stock` already has every setting of `config`.
pub fn overlay(stock: &str, config: &str) -> Result<Option<String>> {
    use std::collections::BTreeMap;
    let (s, c) = (entries(stock)?, entries(config)?);
    search_paths(&s)?;
    let mut vars: BTreeMap<&str, &Entry> = BTreeMap::new();
    let mut tuned: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &c {
        if let Some(name) = convar(&e.path) {
            if !DENIED.contains(&name) {
                vars.insert(name, e);
            }
        } else if let Some(v) = e.value.as_deref().filter(|_| tunable(&e.path)) {
            tuned.entry(&e.path).or_default().push(v);
        }
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for e in &s {
        if let Some(name) = convar(&e.path) {
            if let Some(new) = vars.get(name) {
                seen.insert(name.to_string());
                let text = &config[new.start..new.end];
                let same = if e.value.is_some() { e.value == new.value } else { stock[e.start..e.end].split_whitespace().eq(text.split_whitespace()) };
                if !same {
                    edits.push((e.start, e.end, text.to_string()));
                }
            }
        } else if let (Some(old), Some([new])) = (&e.value, tuned.get(e.path.as_str()).map(Vec::as_slice)) {
            // Repeated keys are lists; leave those alone.
            if old != new && s.iter().filter(|x| x.path == e.path).count() == 1 {
                let at = e.start + stock[e.start..e.end].rfind(old.as_str()).unwrap_or(0);
                if at > e.start {
                    edits.push((at, at + old.len(), new.to_string()));
                }
            }
        }
    }
    let extra: Vec<&str> = vars.iter().filter(|(n, _)| !seen.contains(**n)).map(|(_, e)| &config[e.start..e.end]).collect();
    if !extra.is_empty() {
        let nl = if stock.contains("\r\n") { "\r\n" } else { "\n" };
        let lines: String = extra.iter().map(|e| format!("\t\t{e}{nl}")).collect();
        match s.iter().find(|e| e.path == "gameinfo/convars" && e.value.is_none()) {
            Some(block) => edits.push((block.end - 1, block.end - 1, format!("{nl}{lines}\t"))),
            None => {
                let root = s.iter().find(|e| e.path == "gameinfo").ok_or("gameinfo.gi is damaged")?;
                edits.push((root.end - 1, root.end - 1, format!("{nl}\tConVars{nl}\t{{{nl}{lines}\t}}{nl}")));
            }
        }
    }
    // Settings the game leaves out, where it has the section for them.
    for (path, values) in &tuned {
        let Some((section, _)) = path.rsplit_once('/') else { continue };
        let mut blocks = s.iter().filter(|e| e.path == section && e.value.is_none());
        if let (Some(block), None, [_]) = (blocks.next(), blocks.next(), values.as_slice()) {
            if !s.iter().any(|e| e.path == *path) {
                if let Some(e) = c.iter().find(|e| e.path == *path) {
                    edits.push((block.end - 1, block.end - 1, format!("\t{}\n\t", &config[e.start..e.end])));
                }
            }
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_by_key(|e| e.0);
    let mut out = stock.to_string();
    for (a, b, new) in edits.into_iter().rev() {
        out.replace_range(a..b, &new);
    }
    validate(&out)?;
    Ok(Some(out))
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
        .filter(|p| tunable(p) && !have.contains(p))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Every setting that configs like to change, as a short number.
pub fn marks(text: &str) -> Vec<u32> {
    let Ok(all) = entries(text) else { return Vec::new() };
    all.iter()
        .filter(|e| e.path.starts_with("gameinfo/convars/") || tunable(&e.path))
        .filter_map(|e| Some((&e.path, e.value.as_ref()?)))
        .map(|(path, value)| {
            let sum = md5::compute(format!("{path}={}", value.trim().to_ascii_lowercase())).0;
            u32::from_le_bytes([sum[0], sum[1], sum[2], sum[3]])
        })
        .collect()
}

/// Whether the settings are someone's config rather than Valve's own. A game
/// patch brings a few settings the table lacks; configs bring dozens.
pub fn is_custom(text: &str) -> bool {
    static STOCK: &[u8] = include_bytes!("stock.bin");
    let known: std::collections::HashSet<[u8; 4]> = STOCK.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    marks(text).iter().filter(|m| !known.contains(&m.to_le_bytes())).count() >= 15
}
