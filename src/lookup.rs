//! Finds out which GameBanana mod a VPK is from its SHA-256, once, for files
//! that were in the game before this app was. Nothing else is sent.
use crate::{util::io, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub const URL: &str = "https://api.deadlockmods.app/api/v2/vpk-analyse-hashes";

#[derive(Debug, PartialEq)]
pub struct Found {
    pub kind: &'static str,
    pub id: u64,
    /// The exact download on that page, if known.
    pub file: Option<u64>,
    pub name: String,
}

pub fn sha256(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).map_err(io("open", path))?;
    let (mut sum, mut buf) = (Sha256::new(), vec![0u8; 1 << 18]);
    loop {
        match f.read(&mut buf).map_err(io("read", path))? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&buf[..n]),
        }
    }
}

pub fn question(sha256: &str) -> String {
    // The second field is required; left empty it matches nothing.
    serde_json::json!({ "sha256": sha256, "contentSignature": "" }).to_string()
}

/// The mod in an answer, if the very same file is known. Lookalikes don't count.
pub fn answer(v: &Value) -> std::result::Result<Option<Found>, String> {
    let all = v.as_array().ok_or("The lookup sent an unreadable answer")?;
    Ok(all.iter().filter(|r| r["match"]["matchType"] == "sha256").find_map(|r| {
        let (vpk, about) = (&r["matchedVpk"], &r["matchedVpk"]["mod"]);
        let number = |v: &Value| v.as_str().and_then(|s| s.parse().ok()).or(v.as_u64()).filter(|n| *n > 0);
        let (kind, id) = match (vpk["submissionType"].as_str(), number(&vpk["submissionId"])) {
            (Some("mod"), Some(id)) => ("Mod", id),
            (Some("sound"), Some(id)) => ("Sound", id),
            (Some(_), _) => return None,
            _ => {
                let id = about["remoteId"].as_str()?;
                match id.strip_prefix("snd-") {
                    Some(n) => ("Sound", n.parse().ok()?),
                    None => ("Mod", id.parse().ok()?),
                }
            }
        };
        Some(Found { kind, id, file: number(&vpk["fileId"]), name: about["name"].as_str().unwrap_or("").trim().into() })
    }))
}
