//! What a crash leaves behind: a short log, without the Windows user name, and
//! a marker file that tells the next start whether the last one ended well.
//! Nothing here reads or changes the library, and nothing is ever sent.
use crate::{util, Result};
use std::cell::RefCell;
use std::fs;
use std::path::Path;

const LOGS: usize = 5;

thread_local! {
    /// What this thread is doing, innermost last, and with which file.
    static DOING: RefCell<Vec<(String, Option<String>)>> = const { RefCell::new(Vec::new()) };
}

/// Says what this thread is doing until it is dropped.
#[must_use]
pub struct Doing(());

pub fn doing(what: &str, file: Option<&str>) -> Doing {
    let _ = DOING.try_with(|d| d.borrow_mut().push((what.to_string(), file.map(str::to_string))));
    Doing(())
}

/// The same for a file by its path; only its name is kept.
pub fn doing_file(what: &str, path: &Path) -> Doing {
    doing(what, path.file_name().map(|n| n.to_string_lossy()).as_deref())
}

impl Drop for Doing {
    fn drop(&mut self) {
        let _ = DOING.try_with(|d| d.borrow_mut().pop());
    }
}

/// What the calling thread is doing right now.
pub fn current() -> Option<(String, Option<String>)> {
    DOING.try_with(|d| d.try_borrow().ok()?.last().cloned()).ok().flatten()
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Report {
    pub version: String,
    pub windows: String,
    pub doing: Option<String>,
    pub file: Option<String>,
    pub error: String,
}

/// One line, of a length that fits on screen.
fn line(s: &str, max: usize) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect::<String>().trim().to_string()
}

impl Report {
    /// The log, which is also what "Copy details" copies.
    pub fn text(&self) -> String {
        let mut out = format!("DMM {}\nWindows: {}\n", line(&self.version, 40), line(&self.windows, 80));
        if let Some(d) = &self.doing {
            out += &format!("Doing: {}\n", line(d, 80));
        }
        if let Some(f) = &self.file {
            out += &format!("File: {}\n", line(f, 120));
        }
        out + &format!("Error: {}\n", line(&self.error, 1000))
    }

    pub fn parse(text: &str) -> Report {
        let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(|v| line(v, 1000)).filter(|v| !v.is_empty());
        Report { version: get("DMM ").unwrap_or_default(), windows: get("Windows: ").unwrap_or_default(), doing: get("Doing: "), file: get("File: "), error: get("Error: ").unwrap_or_default() }
    }

    /// What happened, in plain words. A cause only where one fits.
    pub fn explain(&self) -> String {
        let Some(what) = &self.doing else { return "Something went wrong.".into() };
        let applying = what == "applying changes";
        let mut out = format!("It was {what}");
        if let Some(f) = &self.file {
            out += &format!("{} {f}", if applying { " to" } else { "" });
        }
        out.push('.');
        if matches!(what.as_str(), "unpacking" | "reading") {
            out += " The file may be damaged.";
        } else if applying {
            out += " Your mods folder will be repaired when DMM opens again.";
        }
        out
    }
}

/// Hides the user name in paths: known names wherever they are a folder, and
/// whatever comes after a "Users" folder.
pub fn hide_user(text: &str, names: &[String]) -> String {
    const HIDDEN: &str = "<user>";
    let sep = |c: Option<char>| matches!(c, Some('/' | '\\'));
    let mut text = text.to_string();
    for name in names.iter().filter(|n| !n.trim().is_empty()) {
        let (mut out, mut rest) = (String::new(), text.as_str());
        while let Some(c) = rest.chars().next() {
            let here = rest.get(..name.len()).filter(|h| h.to_lowercase() == name.to_lowercase());
            let ends = here.is_some_and(|h| !rest[h.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-'));
            if sep(out.chars().last()) && ends {
                out += HIDDEN;
                rest = &rest[name.len()..];
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        text = out;
    }
    let (mut out, mut rest) = (String::new(), text.as_str());
    while let Some(i) = rest.to_ascii_lowercase().find("users") {
        let (before, after) = (&rest[..i], &rest[i + 5..]);
        let name = after.trim_start_matches(['/', '\\']);
        out += before;
        let folder = sep(out.chars().last());
        out += &rest[i..rest.len() - name.len()];
        if folder && name.len() < after.len() && !name.starts_with(HIDDEN) {
            let end = name.find(|c: char| "/\\:\"'<>|?*\n".contains(c)).unwrap_or(name.len());
            if end > 0 {
                out += HIDDEN;
            }
            rest = &name[end..];
        } else {
            rest = name;
        }
    }
    out + rest
}

/// Writes a log and keeps only the last few. Returns its file name.
pub fn save(data: &Path, text: &str) -> Result<String> {
    let dir = data.join("crashes");
    fs::create_dir_all(&dir).map_err(util::io("create", &dir))?;
    // To the millisecond, so names sort by age even if one follows another.
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let name = format!("crash-{:012}{:03}-{}.txt", at.as_secs(), at.subsec_millis(), std::process::id());
    let path = dir.join(&name);
    fs::write(&path, text).map_err(util::io("write", &path))?;
    let mut old: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_log(&p.file_name().unwrap_or_default().to_string_lossy())).collect();
    old.sort();
    for extra in old.iter().take(old.len().saturating_sub(LOGS)) {
        let _ = fs::remove_file(extra);
    }
    Ok(name)
}

fn is_log(name: &str) -> bool {
    name.strip_prefix("crash-").and_then(|n| n.strip_suffix(".txt")).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit() || c == '-'))
}

/// Reads a log by its name alone, so nothing else can be shown.
pub fn read(data: &Path, name: &str) -> Option<Report> {
    let text = is_log(name).then(|| fs::read_to_string(data.join("crashes").join(name)).ok())??;
    Some(Report::parse(&text))
}

/// Notes that the app is running. True if the last run never ended properly
/// although Windows, started at `boot` (Unix seconds), kept running.
pub fn mark_running(data: &Path, boot: u64) -> bool {
    let path = data.join("running");
    let before = fs::read_to_string(&path).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let _ = fs::create_dir_all(data);
    let _ = fs::write(&path, boot.to_string());
    // The clock drifts a little. A restart or power cut moves it much further.
    before.is_some_and(|b| b.abs_diff(boot) <= 120)
}

pub fn mark_closed(data: &Path) {
    let _ = fs::remove_file(data.join("running"));
}

/// Crashes here on purpose, in test builds only, when `DMM_CRASH` names it.
#[inline]
pub fn test_point(_name: &str) {
    #[cfg(feature = "crash-test")]
    if std::env::var("DMM_CRASH").is_ok_and(|v| v == _name) {
        if _name == "abort" {
            std::process::abort();
        }
        panic!("test crash: {_name} in C:\\Users\\Some One\\file.txt");
    }
}
