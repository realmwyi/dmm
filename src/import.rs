//! Copies a Deadlock Mod Manager library. Its files are only ever read.
use crate::core::{stage_files, Core};
use crate::model::{Entry, Profile, Source};
use crate::util;
use crate::{heroes, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "dev.stormix.deadlock-mod-manager";

pub struct Report {
    pub mods: usize,
    pub profiles: usize,
    /// Position of the first new profile.
    pub first: Option<usize>,
    pub skipped: Vec<String>,
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// DMM's data folders. Its settings can be in Roaming while the mods are in
/// Local, so every one that exists is returned, the one with settings first.
pub fn find(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = roots.iter().map(|r| r.join(FOLDER)).filter(|d| d.is_dir()).collect();
    out.sort_by_key(|d| !d.join("state.json").is_file());
    out.dedup();
    if out.first().is_some_and(|d| d.join("state.json").is_file()) {
        out
    } else {
        Vec::new()
    }
}

fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// A single path component, so nothing in DMM's data can point elsewhere.
fn plain(name: &str) -> bool {
    !name.is_empty() && name != ".." && name != "." && !name.contains(['/', '\\', ':'])
}

fn collect_vpks(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && depth < 6 {
            collect_vpks(&p, out, depth + 1);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpk")) {
            out.push(p);
        }
    }
}

fn source_of(remote: &str, m: &Value) -> Option<Source> {
    let (kind, id) = match remote.strip_prefix("snd-") {
        Some(rest) => ("Sound", rest),
        None => ("Mod", remote),
    };
    let id: u64 = id.parse().ok()?;
    let chosen = m.pointer("/selectedDownloads/0").or_else(|| m.pointer("/downloads/0"));
    let file_name = chosen.and_then(|d| d.get("name")).and_then(Value::as_str).unwrap_or("").to_string();
    // The file id is only in the download link, .../dl/12345.
    let url = chosen.and_then(|d| d.get("url")).and_then(Value::as_str).unwrap_or("");
    let file_id = url.split_once("/dl/").map_or(0, |u| u.1.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0));
    let date = m.get("downloadedAt").and_then(Value::as_str).and_then(parse_date).unwrap_or_else(util::now);
    Some(Source { kind: kind.into(), id, file_id, file_name, file_date: date })
}

/// Seconds since 1970 for "2025-03-01T12:00:00Z".
fn parse_date(s: &str) -> Option<u64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(days * 86_400 + n(11, 13).unwrap_or(0) * 3600 + n(14, 16).unwrap_or(0) * 60).ok()
}

struct Found {
    files: Vec<PathBuf>,
    /// Original names, matching `files`; empty if unknown.
    names: Vec<String>,
    enabled: bool,
    order: u64,
}

/// Where DMM keeps one mod's files for one profile.
fn locate(addons: &Path, folder: Option<&str>, stores: &[PathBuf], id: &str, manifest: Option<&Value>) -> Option<Found> {
    let base = match folder {
        Some(f) => addons.join(f),
        None => addons.to_path_buf(),
    };
    let entry = manifest.and_then(|m| m.get("mods")?.get(id));
    let enabled = entry.and_then(|e| e.get("enabled")).and_then(Value::as_bool).unwrap_or(false);
    let order = entry.and_then(|e| e.get("order")).and_then(Value::as_u64).unwrap_or(u64::MAX);
    if let Some(e) = entry {
        let dir = if enabled {
            match e.get("shard").and_then(Value::as_u64).unwrap_or(1) {
                1 => base.clone(),
                n => {
                    let root = addons.with_file_name(format!("addons{n}"));
                    folder.map_or(root.clone(), |f| root.join(f))
                }
            }
        } else {
            base.clone()
        };
        let current = str_list(e, if enabled { "currentVpks" } else { "disabledVpks" });
        let files: Vec<PathBuf> = current.iter().filter(|n| plain(n)).map(|n| dir.join(n)).collect();
        if !files.is_empty() && files.len() == current.len() && files.iter().all(|f| f.is_file()) {
            let mut names = str_list(e, "originalVpkNames");
            if names.len() != files.len() {
                names = Vec::new();
            }
            return Some(Found { files, names, enabled, order });
        }
    }
    // Not installed: fall back to DMM's download copy.
    for store in stores {
        let mut files = Vec::new();
        collect_vpks(&store.join(id), &mut files, 0);
        files.sort();
        if !files.is_empty() {
            return Some(Found { files, names: Vec::new(), enabled, order });
        }
    }
    // Disabled files left in the profile folder under DMM's `<id>_name` form.
    let prefix = format!("{id}_");
    let mut files: Vec<PathBuf> = fs::read_dir(&base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&prefix))).collect();
    files.sort();
    (!files.is_empty()).then(|| Found { files, names: Vec::new(), enabled: false, order })
}

impl Core {
    /// Imports everything and switches to it, so the game loads the same mods
    /// as before, from our folder.
    pub fn bring_over(&mut self, folders: &[PathBuf]) -> Result<Report> {
        self.check_closed()?;
        let loading = self.foreign();
        let mut report = self.import_dmm(folders)?;
        if let Some(first) = report.first {
            self.switch_profile(first)?;
            if self.state.own_folder {
                // Files DMM doesn't list, such as ones added by hand.
                let more = self.adopt(loading, true, None)?;
                report.mods += more.mods;
                report.skipped.extend(more.skipped);
            }
        } else {
            self.apply()?;
        }
        Ok(report)
    }

    /// Importing again only adds what is new since.
    pub fn import_dmm(&mut self, folders: &[PathBuf]) -> Result<Report> {
        let dmm = folders.first().ok_or("Deadlock Mod Manager wasn't found on this PC")?;
        self.check_closed()?;
        let addons = self.addons()?;
        let state = read_json(&dmm.join("state.json")).ok_or("Couldn't read Deadlock Mod Manager's data")?;
        let config = state.get("local-config").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()).ok_or("Deadlock Mod Manager has no library to import")?;
        let config = config.get("state").unwrap_or(&config);
        let mut stores = Vec::new();
        if let Some(custom) = state.get("mods_store_location").and_then(Value::as_str) {
            stores.push(PathBuf::from(custom));
        }
        stores.extend(folders.iter().map(|d| d.join("mods")));

        let local = config.get("localMods").and_then(Value::as_array).cloned().unwrap_or_default();
        let active = config.get("activeProfileId").and_then(Value::as_str).unwrap_or("default");
        let mut profiles: Vec<(String, Value)> = config.get("profiles").and_then(Value::as_object).into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())).collect();
        if profiles.is_empty() {
            profiles.push((active.to_string(), Value::Null));
        }
        // The active profile first, so its file names win.
        profiles.sort_by_key(|p| (p.0 != active, p.0.clone()));

        let fresh = self.state.mods.is_empty() && self.state.profiles.len() == 1;
        let mut report = Report { mods: 0, profiles: 0, first: None, skipped: Vec::new() };
        let mut imported: HashMap<String, Option<String>> = self.state.mods.iter().filter(|(_, m)| !m.from.is_empty()).map(|(id, m)| (m.from.clone(), Some(id.clone()))).collect();
        let old: std::collections::HashSet<String> = imported.keys().cloned().collect();
        for (pid, profile) in profiles {
            let folder = profile.get("folderName").and_then(Value::as_str).filter(|f| plain(f));
            let base = folder.map_or(addons.clone(), |f| addons.join(f));
            let manifest = read_json(&base.join(".dmm.json"));
            let mut mods = if pid == active { local.clone() } else { Vec::new() };
            mods.extend(profile.get("mods").and_then(Value::as_array).cloned().unwrap_or_default());

            // (order, position, id, on)
            let mut entries: BTreeMap<(u64, usize), Entry> = BTreeMap::new();
            let mut seen = std::collections::HashSet::new();
            for (pos, m) in mods.iter().enumerate() {
                let Some(remote) = m.get("remoteId").and_then(Value::as_str).filter(|r| plain(r)) else { continue };
                if !seen.insert(remote.to_string()) {
                    continue;
                }
                let name = m.get("name").and_then(Value::as_str).unwrap_or(remote).to_string();
                let found = locate(&addons, folder, &stores, remote, manifest.as_ref());
                let flag = profile.pointer(&format!("/enabledMods/{remote}/enabled")).and_then(Value::as_bool);
                if !imported.contains_key(remote) {
                    let id = match &found {
                        Some(f) => match self.copy_in(f, &name, m, remote) {
                            Ok(id) => {
                                report.mods += 1;
                                Some(id)
                            }
                            Err(e) => {
                                report.skipped.push(format!("{name}: {e}"));
                                None
                            }
                        },
                        None => {
                            report.skipped.push(format!("{name}: no files found"));
                            None
                        }
                    };
                    imported.insert(remote.to_string(), id);
                }
                let Some(Some(id)) = imported.get(remote) else { continue };
                let on = found.as_ref().map_or(false, |f| f.enabled) || (manifest.is_none() && flag == Some(true));
                let order = found.as_ref().map_or(u64::MAX, |f| f.order).min(m.get("installOrder").and_then(Value::as_u64).unwrap_or(u64::MAX));
                entries.insert((order, pos), Entry { id: id.clone(), on });
            }
            if entries.is_empty() {
                continue;
            }
            if let Some(p) = self.state.profiles.iter_mut().find(|p| p.from == pid) {
                // Here already: keep the player's changes, add the new mods.
                let new = |id: &str| imported.iter().any(|(k, v)| v.as_deref() == Some(id) && !old.contains(k));
                for e in entries.into_values().filter(|e| new(&e.id)) {
                    match p.mods.iter_mut().find(|x| x.id == e.id) {
                        Some(x) => x.on = e.on,
                        None => p.mods.push(e),
                    }
                }
                continue;
            }
            let title = profile.get("name").and_then(Value::as_str).unwrap_or("Default").to_string();
            let mut list: Vec<Entry> = entries.into_values().collect();
            for id in self.state.mods.keys() {
                if !list.iter().any(|e| &e.id == id) {
                    list.push(Entry { id: id.clone(), on: false });
                }
            }
            let title = format!("DMM {}", title.replace(" Profile", ""));
            self.state.profiles.push(Profile { name: title, mods: list, from: pid, ..Default::default() });
            report.first.get_or_insert(self.state.profiles.len() - 1);
            report.profiles += 1;
        }
        // Every profile must list every mod.
        let ids: Vec<String> = self.state.mods.keys().cloned().collect();
        for p in &mut self.state.profiles {
            for id in &ids {
                if !p.mods.iter().any(|e| &e.id == id) {
                    p.mods.push(Entry { id: id.clone(), on: false });
                }
            }
        }
        // Don't leave the untouched starter profile beside the imported ones.
        if fresh && report.profiles > 0 {
            self.state.profiles.remove(0);
            self.state.active = 0;
            report.first = Some(0);
        }
        // From here on our copies load, and its files stay where they are.
        self.state.own_folder |= self.managed();
        self.save()?;
        Ok(report)
    }

    /// Copies DMM's files into the library under their original names.
    fn copy_in(&mut self, found: &Found, name: &str, m: &Value, remote: &str) -> Result<String> {
        let prefix = format!("{remote}_");
        let files: Vec<(PathBuf, String)> = found.files.iter().enumerate().map(|(i, f)| {
            let file = found.names.get(i).cloned().unwrap_or_else(|| {
                let n = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                n.strip_prefix(&prefix).map(str::to_string).unwrap_or(n)
            });
            (f.clone(), file)
        }).collect();
        let staged = stage_files(&self.data, name, &files)?;
        let hero = ["heroOverride", "detectedHero", "hero"].iter().filter_map(|k| m.get(*k).and_then(Value::as_str)).find_map(heroes::normalize);
        let skin = hero.filter(|_| m.get("category").and_then(Value::as_str).is_none_or(|c| c.eq_ignore_ascii_case("Skins")));
        let about = crate::gamebanana::blurb(m.get("description").and_then(Value::as_str).unwrap_or(""));
        let id = self.add(staged, Some(name.to_string()), skin.map(str::to_string), source_of(remote, m), false)?;
        if let Some(m) = self.state.mods.get_mut(&id) {
            m.from = remote.to_string();
            m.about = about;
        }
        Ok(id)
    }
}
