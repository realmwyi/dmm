//! Pulls wanted files out of .vpk, .zip and .7z. Nothing else is written,
//! and nothing extracted is ever run.
use crate::{crash, util, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_TOTAL: u64 = 6 << 30;
const MAX_ENTRIES: usize = 20_000;
/// For each step of unpacking a .7z. Normal ones need up to 64 MB.
const MAX_MEMORY_KB: usize = 1 << 20;

#[derive(Clone, Copy, PartialEq)]
pub enum Want {
    Vpk,
    GameInfo,
}

impl Want {
    fn matches(self, path: &str) -> bool {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
        if name.starts_with("._") || path.contains("__MACOSX") {
            return false;
        }
        match self {
            Want::Vpk => name.ends_with(".vpk"),
            Want::GameInfo => name == "gameinfo.gi",
        }
    }
}

fn no_rar(want: Want) -> String {
    let inside = match want {
        Want::Vpk => ".vpk",
        Want::GameInfo => "gameinfo.gi",
    };
    format!("RAR files aren't supported. Extract it and add the {inside} inside.")
}

pub struct Extracted {
    /// Path inside the archive, with forward slashes.
    pub inner: String,
    /// Where it was written: a flat, safe name inside the target folder.
    pub file: PathBuf,
}

struct Sink<'a> {
    dest: &'a Path,
    total: u64,
    out: Vec<Extracted>,
}

impl Sink<'_> {
    fn next_path(&self, inner: &str) -> PathBuf {
        let inner = inner.replace('\\', "/");
        let base = util::safe_name(inner.rsplit('/').next().unwrap_or("file"));
        let mut path = self.dest.join(&base);
        let mut n = 2;
        while path.exists() {
            path = self.dest.join(format!("{n}-{base}"));
            n += 1;
        }
        path
    }

    fn write(&mut self, inner: &str, data: &mut dyn Read) -> Result<()> {
        let path = self.next_path(inner);
        let mut f = File::create(&path).map_err(util::io("write", &path))?;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = data.read(&mut buf).map_err(|e| format!("Archive is damaged: {e}"))?;
            if n == 0 {
                break;
            }
            self.total += n as u64;
            if self.total > MAX_TOTAL {
                return Err("Archive unpacks to more than 6 GB".into());
            }
            f.write_all(&buf[..n]).map_err(util::io("write", &path))?;
        }
        f.sync_all().map_err(util::io("write", &path))?;
        self.done(inner, path);
        Ok(())
    }

    fn done(&mut self, inner: &str, file: PathBuf) {
        self.out.push(Extracted { inner: inner.replace('\\', "/"), file });
    }
}

/// Extracts into `dest`, which must be an empty folder of our own.
pub fn extract(src: &Path, dest: &Path, want: Want) -> Result<Vec<Extracted>> {
    let _doing = crash::doing_file("unpacking", src);
    crash::test_point("unpack");
    fs::create_dir_all(dest).map_err(util::io("create", dest))?;
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut sink = Sink { dest, total: 0, out: Vec::new() };
    // Go by content, not by extension: downloads are often mislabelled.
    let mut magic = [0u8; 8];
    let mut f = File::open(src).map_err(util::io("open", src))?;
    let n = f.read(&mut magic).map_err(util::io("read", src))?;
    let magic = &magic[..n];
    if magic.starts_with(b"PK") {
        zip(src, &mut sink, want)?;
    } else if magic.starts_with(b"7z\xbc\xaf\x27\x1c") {
        seven(src, &mut sink, want)?;
    } else if magic.starts_with(b"Rar!") {
        // Whatever it is called: the library that reads these has security holes.
        return Err(no_rar(want));
    } else if want.matches(&name) || (want == Want::GameInfo && name.to_ascii_lowercase().ends_with(".gi")) {
        // A config picked directly may be renamed, such as "lowspec.gi".
        // A bare .vpk or gameinfo.gi.
        let mut f = File::open(src).map_err(util::io("open", src))?;
        sink.write(&name, &mut f)?;
        // A split VPK is useless without the numbered parts beside it.
        let base = name.len().checked_sub(8).and_then(|n| Some((name.get(..n)?, name.get(n..)?)));
        if let Some((base, _)) = base.filter(|b| want == Want::Vpk && b.1.eq_ignore_ascii_case("_dir.vpk")) {
            for n in 0..1000 {
                let part = format!("{base}_{n:03}.vpk");
                let Ok(mut f) = File::open(src.with_file_name(&part)) else { break };
                sink.write(&part, &mut f)?;
            }
        }
    } else {
        let wanted = match want {
            Want::Vpk => ".vpk",
            Want::GameInfo => ".gi",
        };
        return Err(format!("{name} isn't a {wanted}, .zip or .7z file"));
    }
    if sink.out.is_empty() {
        let kind = match want {
            Want::Vpk => ".vpk mod files",
            Want::GameInfo => "gameinfo.gi",
        };
        return Err(format!("No {kind} inside {name}"));
    }
    Ok(sink.out)
}

fn zip(src: &Path, sink: &mut Sink, want: Want) -> Result<()> {
    let bad = |e: zip::result::ZipError| format!("Couldn't open zip: {e}");
    let mut z = ::zip::ZipArchive::new(File::open(src).map_err(util::io("open", src))?).map_err(bad)?;
    if z.len() > MAX_ENTRIES {
        return Err("Archive has too many files".into());
    }
    let mut names = Vec::with_capacity(z.len());
    for i in 0..z.len() {
        let name = z.name_for_index(i).ok_or("Couldn't read zip")?.map_err(bad)?.into_owned();
        util::check_entry_path(&name)?;
        names.push(name);
    }
    for (i, inner) in names.iter().enumerate() {
        if !want.matches(inner) {
            continue;
        }
        let mut entry = z.by_index(i).map_err(|e| format!("Couldn't unpack zip (password protected?): {e}"))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        sink.write(inner, &mut entry)?;
    }
    Ok(())
}

fn seven(src: &Path, sink: &mut Sink, want: Want) -> Result<()> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let bad = |e: Error| match e {
        Error::MaxMemLimited { .. } => "This .7z needs more than 1 GB of memory to open. Extract it yourself and add the file inside.".to_string(),
        e => format!("Couldn't unpack 7z: {e}"),
    };
    let file = File::open(src).map_err(util::io("open", src))?;
    let mut r = ArchiveReader::new_with_memory_limit(file, Password::empty(), MAX_MEMORY_KB).map_err(bad)?;
    if r.archive().files.len() > MAX_ENTRIES {
        return Err("Archive has too many files".into());
    }
    for f in &r.archive().files {
        util::check_entry_path(f.name())?;
    }
    let mut failure = None;
    r.for_each_entries(|entry, data| {
        let step = if !entry.is_directory() && want.matches(entry.name()) {
            sink.write(entry.name(), data)
        } else {
            // Solid archives need every entry read to stay in step.
            std::io::copy(data, &mut std::io::sink()).map(|_| ()).map_err(|e| format!("Archive is damaged: {e}"))
        };
        Ok(match step {
            Ok(()) => true,
            Err(e) => {
                failure = Some(e);
                false
            }
        })
    })
    .map_err(bad)?;
    failure.map_or(Ok(()), Err)
}
