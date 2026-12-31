//! Just enough of the VPK format: check the header and list the files inside.
use crate::{util::io, Result};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAGIC: u32 = 0x55aa_1234;
const MAX_TREE: u32 = 64 << 20;

/// Lists the paths a `_dir` or single-file VPK provides, lowercased.
pub fn list(path: &Path) -> Result<Vec<String>> {
    let bad = || format!("{} isn't a valid VPK file", path.file_name().unwrap_or_default().to_string_lossy());
    let mut f = File::open(path).map_err(io("open", path))?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head).map_err(|_| bad())?;
    let u = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
    let (version, size) = (u(4), u(8));
    if u(0) != MAGIC || !(1..=2).contains(&version) || size > MAX_TREE {
        return Err(bad());
    }
    if version == 2 {
        f.read_exact(&mut [0u8; 16]).map_err(|_| bad())?;
    }
    let mut tree = vec![0u8; size as usize];
    f.read_exact(&mut tree).map_err(|_| bad())?;
    parse_tree(&tree).ok_or_else(bad)
}

fn parse_tree(t: &[u8]) -> Option<Vec<String>> {
    let mut i = 0;
    let string = |i: &mut usize| -> Option<String> {
        let end = *i + t.get(*i..)?.iter().position(|&b| b == 0)?;
        let s = String::from_utf8_lossy(&t[*i..end]).to_ascii_lowercase();
        *i = end + 1;
        Some(s)
    };
    let mut out = Vec::new();
    loop {
        let ext = string(&mut i)?;
        if ext.is_empty() {
            return Some(out);
        }
        loop {
            let dir = string(&mut i)?;
            if dir.is_empty() {
                break;
            }
            loop {
                let name = string(&mut i)?;
                if name.is_empty() {
                    break;
                }
                let preload = u16::from_le_bytes(t.get(i + 4..i + 6)?.try_into().ok()?) as usize;
                i += 18 + preload;
                if i > t.len() {
                    return None;
                }
                let dir = if dir == " " { String::new() } else { format!("{dir}/") };
                out.push(format!("{dir}{name}.{ext}"));
            }
        }
    }
}

/// Builds a small VPK. Used by the tests and the demo fixtures.
pub fn build(paths: &[&str]) -> Vec<u8> {
    let mut tree = Vec::new();
    for p in paths {
        let (dir, file) = p.rsplit_once('/').unwrap_or((" ", p));
        let (name, ext) = file.rsplit_once('.').unwrap_or((file, " "));
        for s in [ext, dir, name] {
            tree.extend_from_slice(s.as_bytes());
            tree.push(0);
        }
        tree.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0xff, 0x7f, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff]);
        tree.extend_from_slice(&[0, 0]);
    }
    tree.push(0);
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
    out.extend(tree);
    out
}
