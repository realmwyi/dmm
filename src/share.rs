//! Profiles as a short code or a small file.
use crate::core::Core;
use crate::model::{Entry, Profile};
use crate::util::{b64_decode, b64_encode};
use crate::Result;
use serde::{Deserialize, Serialize};

const PREFIX: &str = "DMM1.";

#[derive(Serialize, Deserialize, Debug)]
pub struct Shared {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "m")]
    pub mods: Vec<SharedMod>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SharedMod {
    /// 0 = Mod, 1 = Sound.
    #[serde(rename = "k")]
    pub kind: u8,
    #[serde(rename = "i")]
    pub id: u64,
    #[serde(rename = "f")]
    pub file_id: u64,
    #[serde(rename = "o")]
    pub on: u8,
}

impl SharedMod {
    pub fn kind(&self) -> &'static str {
        if self.kind == 1 { "Sound" } else { "Mod" }
    }
}

impl Core {
    /// The code for the current profile and the names it couldn't include.
    pub fn share_code(&self) -> (String, Vec<String>) {
        let mut mods = Vec::new();
        let mut left_out = Vec::new();
        for e in &self.profile().mods {
            let Some(m) = self.state.mods.get(&e.id) else { continue };
            match &m.gb {
                Some(g) => mods.push(SharedMod { kind: (g.kind == "Sound") as u8, id: g.id, file_id: g.file_id, on: e.on as u8 }),
                None if e.on => left_out.push(m.name.clone()),
                None => {}
            }
        }
        let json = serde_json::to_vec(&Shared { name: self.profile().name.clone(), mods }).unwrap_or_default();
        (format!("{PREFIX}{}", b64_encode(&miniz_oxide::deflate::compress_to_vec(&json, 9))), left_out)
    }

    /// Library ids for the shared mods already installed.
    pub fn find_shared(&self, m: &SharedMod) -> Option<String> {
        let same = |exact: bool| {
            self.state.mods.iter().find(|(_, x)| x.gb.as_ref().is_some_and(|g| g.id == m.id && g.kind == m.kind() && (g.file_id == m.file_id || (!exact && (g.file_id == 0 || m.file_id == 0))))).map(|x| x.0.clone())
        };
        // File 0: imported from another manager that didn't say which file.
        same(true).or_else(|| same(false))
    }

    /// Creates and switches to a profile with exactly the listed mods on.
    pub fn add_shared_profile(&mut self, name: &str, mods: &[(String, bool)]) -> Result<()> {
        self.check_closed()?;
        let mut list: Vec<Entry> = mods.iter().map(|(id, on)| Entry { id: id.clone(), on: *on }).collect();
        for id in self.state.mods.keys() {
            if !list.iter().any(|e| &e.id == id) {
                list.push(Entry { id: id.clone(), on: false });
            }
        }
        self.state.profiles.push(Profile { name: name.chars().take(60).collect(), mods: list, ..Default::default() });
        self.switch_profile(self.state.profiles.len() - 1).inspect_err(|_| {
            self.state.profiles.pop();
            let _ = self.save();
        })
    }
}

pub fn decode(code: &str) -> Result<Shared> {
    let bad = || "That isn't a valid profile code".to_string();
    let body = code.trim().strip_prefix(PREFIX).ok_or_else(bad)?;
    let packed = b64_decode(body).ok_or_else(bad)?;
    let json = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, 1 << 20).map_err(|_| bad())?;
    serde_json::from_slice(&json).map_err(|_| bad())
}
