use crate::Result;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Turns an I/O error into one short line.
pub fn io(what: &str, path: &Path) -> impl FnOnce(std::io::Error) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let what = what.to_string();
    move |e| {
        let why = match e.kind() {
            std::io::ErrorKind::PermissionDenied => "access denied".to_string(),
            std::io::ErrorKind::NotFound => "not found".to_string(),
            std::io::ErrorKind::StorageFull => "disk full".to_string(),
            _ => e.to_string(),
        };
        format!("Couldn't {what} {name}: {why}")
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Writes beside the target, flushes, then renames over it, so a power cut
/// leaves either the old file or the new one.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = tmp_name(path);
    let run = || -> std::io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        // Guides tell people to mark gameinfo.gi read-only; keep it that way.
        let locked = fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
        if locked {
            set_readonly(path, false)?;
        }
        let done = fs::rename(&tmp, path);
        if locked {
            set_readonly(path, true)?;
        }
        done
    };
    run().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io("save", path)(e)
    })
}

#[allow(clippy::permissions_set_readonly_false)]
fn set_readonly(path: &Path, on: bool) -> std::io::Result<()> {
    let mut p = fs::metadata(path)?.permissions();
    p.set_readonly(on);
    fs::set_permissions(path, p)
}

/// Text that may hold stray non-UTF-8 bytes or start with a byte-order mark.
pub fn read_text(path: &Path) -> Result<String> {
    let bytes = fs::read(path).map_err(io("read", path))?;
    Ok(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string())
}

/// Deletes a file, write-protected or not.
pub fn remove(path: &Path) -> std::io::Result<()> {
    if fs::metadata(path)?.permissions().readonly() {
        set_readonly(path, false)?;
    }
    fs::remove_file(path)
}

fn tmp_name(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".dmm-part");
    path.with_file_name(name)
}

/// Places a copy of `from` at `to` without ever exposing a half-written file.
/// A real copy, so editing the game's file can't damage the library's.
pub fn place(from: &Path, to: &Path) -> Result<()> {
    let tmp = tmp_name(to);
    let run = || -> std::io::Result<()> {
        fs::copy(from, &tmp)?;
        if fs::metadata(&tmp)?.permissions().readonly() {
            set_readonly(&tmp, false)?;
        }
        fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        fs::rename(&tmp, to)
    };
    run().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io("copy", to)(e)
    })
}

pub fn read_to_end_limited(r: &mut dyn Read, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(limit + 1).read_to_end(&mut out).map_err(|e| format!("Read failed: {e}"))?;
    if out.len() as u64 > limit {
        return Err("File is too large".into());
    }
    Ok(out)
}

pub fn file_md5(path: &Path) -> Result<String> {
    let mut f = File::open(path).map_err(io("open", path))?;
    let mut ctx = md5::Context::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(io("read", path))?;
        if n == 0 {
            break;
        }
        ctx.consume(&buf[..n]);
    }
    Ok(format!("{:x}", ctx.finalize()))
}

/// A file name Windows accepts, with nothing that could leave its folder.
pub fn safe_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if out.is_empty() || reserved {
        out.insert(0, '_');
    }
    if out.len() > 100 {
        let ext = out.rsplit_once('.').map(|(_, e)| e.to_string()).filter(|e| e.len() < 10);
        let mut cut = 90;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        if let Some(e) = ext {
            out.push('.');
            out.push_str(&e);
        }
    }
    out
}

/// Rejects archive entry paths that could write outside the target folder.
pub fn check_entry_path(p: &str) -> Result<()> {
    let norm = p.replace('\\', "/");
    let bad = norm.starts_with('/') || norm.contains(':') || norm.split('/').any(|s| s == "..") || norm.contains('\0');
    if bad {
        return Err(format!("Unsafe file path in archive: {p}"));
    }
    Ok(())
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut n, mut bits) = (0u32, 0);
    for b in s.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        n = n << 6 | B64.iter().position(|&x| x == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// A file size to show, such as "16 KB" or "19.2 MB".
pub fn size(bytes: u64) -> String {
    match bytes {
        0 => "0 KB".into(),
        // Rounded up to a full megabyte from here.
        1..=1_048_063 => format!("{} KB", ((bytes + 512) / 1024).max(1)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
