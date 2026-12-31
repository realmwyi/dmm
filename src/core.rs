//! The library, profiles and the game's addons folder.
use crate::archive::{self, Want};
use crate::model::*;
use crate::util::{self, io};
use crate::{gameinfo, heroes, steam, vpk, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const MAX_PAKS: u32 = 99;
const BACKUPS: usize = 30;

/// Set by the app; answers whether Deadlock is running.
pub type Probe = fn() -> bool;

/// Files unpacked and checked, ready to join the library.
pub struct Staged {
    pub dir: PathBuf,
    pub name: String,
    pub hero: Option<&'static str>,
    pub units: Vec<Unit>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn unique_id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:x}-{:x}", t.as_nanos() as u64, N.fetch_add(1, Ordering::Relaxed))
}

/// Splits `pak01_dir.vpk` into ("pak01", None, true) and `pak01_000.vpk` into ("pak01", Some("000"), false).
fn split_vpk_name(name: &str) -> (String, Option<String>, bool) {
    let stem = name[..name.len().saturating_sub(4)].to_string();
    if let Some((base, tail)) = stem.rsplit_once('_') {
        if tail.eq_ignore_ascii_case("dir") {
            return (base.to_string(), None, true);
        }
        if tail.len() == 3 && tail.bytes().all(|b| b.is_ascii_digit()) {
            return (base.to_string(), Some(tail.to_string()), false);
        }
    }
    (stem, None, false)
}

/// Unpacks a file into a private staging folder. Safe to run off the UI thread.
pub fn stage(data: &Path, source: &Path) -> Result<Staged> {
    let dir = data.join("staging").join(unique_id());
    let name = source.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Mod".into());
    let mut staged = Staged { dir: dir.clone(), name, hero: None, units: Vec::new() };
    let files = archive::extract(source, &dir, Want::Vpk)?;

    // (folder, base) -> parts
    let key = |inner: &str| {
        let (folder, file) = inner.rsplit_once('/').unwrap_or(("", inner));
        let (base, part, is_dir) = split_vpk_name(file);
        ((folder.to_ascii_lowercase(), base.to_ascii_lowercase()), part, is_dir)
    };
    let dirs: HashSet<_> = files.iter().filter_map(|f| {
        let (k, _, is_dir) = key(&f.inner);
        is_dir.then_some(k)
    }).collect();
    let file_name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    let mut mains: Vec<_> = files.iter().filter(|f| {
        let (k, part, _) = key(&f.inner);
        !(part.is_some() && dirs.contains(&k))
    }).collect();
    mains.sort_by(|a, b| a.inner.to_ascii_lowercase().cmp(&b.inner.to_ascii_lowercase()));

    let mut claimed: HashSet<String> = HashSet::new();
    let mut all_paths = Vec::new();
    for main in mains {
        let paths = vpk::list(&main.file)?;
        let (k, _, is_dir) = key(&main.inner);
        let mut parts: Vec<(String, String)> = if is_dir {
            files.iter().filter_map(|f| {
                let (other, part, _) = key(&f.inner);
                part.filter(|_| other == k).map(|p| (p, file_name(&f.file)))
            }).collect()
        } else {
            Vec::new()
        };
        parts.sort();
        // Variants replace the same files, so only the first starts enabled.
        let on = !paths.iter().any(|p| claimed.contains(p));
        if on {
            claimed.extend(paths.iter().cloned());
        }
        all_paths.extend(paths);
        staged.units.push(Unit { file: file_name(&main.file), parts, label: main.inner.clone(), on });
    }
    if staged.units.is_empty() {
        return Err("The archive has VPK parts but no main VPK".into());
    }
    staged.hero = heroes::from_paths(&all_paths);
    Ok(staged)
}

/// A nicer mod name than the download's file name.
fn tidy_name(raw: &str) -> String {
    let n = raw.trim_end_matches("_dir").replace(['_', '+'], " ");
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() { "Mod".into() } else { n }
}

pub struct Core {
    pub data: PathBuf,
    pub state: State,
    probe: Probe,
    listing: HashMap<String, Vec<String>>,
}

impl Core {
    pub fn load(data: &Path, probe: Probe) -> Result<(Core, Option<String>)> {
        fs::create_dir_all(data).map_err(io("create", data))?;
        let path = data.join("state.json");
        let parse = |p: &Path| fs::read(p).ok().and_then(|b| serde_json::from_slice::<State>(&b).ok());
        let mut warning = None;
        let state = match parse(&path) {
            Some(s) => s,
            None if path.exists() => {
                let _ = fs::copy(&path, data.join("state.damaged.json"));
                warning = Some("Settings were damaged; restored the last good copy".to_string());
                parse(&data.join("state.bak")).unwrap_or_default()
            }
            None => parse(&data.join("state.bak")).unwrap_or_default(),
        };
        let mut core = Core { data: data.to_path_buf(), state, probe, listing: HashMap::new() };
        if core.state.profiles.is_empty() {
            core.state.profiles.push(Profile { name: "Default".into(), mods: Vec::new() });
        }
        core.state.active = core.state.active.min(core.state.profiles.len() - 1);
        let _ = fs::remove_dir_all(data.join("staging"));
        Ok((core, warning))
    }

    pub fn save(&self) -> Result<()> {
        let path = self.data.join("state.json");
        let json = serde_json::to_vec_pretty(&self.state).map_err(|e| e.to_string())?;
        if fs::read(&path).is_ok_and(|b| serde_json::from_slice::<State>(&b).is_ok()) {
            util::write_atomic(&self.data.join("state.bak"), &fs::read(&path).unwrap_or_default())?;
        }
        util::write_atomic(&path, &json)
    }

    pub fn game_running(&self) -> bool {
        (self.probe)()
    }

    /// Every change goes through this first.
    pub fn check_closed(&self) -> Result<()> {
        if self.game_running() {
            return Err("Close Deadlock first".into());
        }
        Ok(())
    }

    pub fn game(&self) -> Result<&Path> {
        self.state.game.as_deref().filter(|g| steam::is_game_dir(g)).ok_or_else(|| "Choose your Deadlock folder first".into())
    }

    pub fn addons(&self) -> Result<PathBuf> {
        Ok(self.game()?.join("game").join("citadel").join("addons"))
    }

    pub fn set_game(&mut self, dir: &Path) -> Result<()> {
        let game = steam::resolve_game_dir(dir).ok_or("That folder doesn't contain Deadlock")?;
        if self.state.game.as_ref() != Some(&game) {
            // Ownership records belong to the old folder.
            self.state.deployed.clear();
            self.state.config_on = None;
            self.state.game = Some(game);
            let _ = fs::remove_file(self.data.join("original.gi"));
        }
        self.save()
    }

    pub fn profile(&self) -> &Profile {
        &self.state.profiles[self.state.active]
    }

    fn profile_mut(&mut self) -> &mut Profile {
        &mut self.state.profiles[self.state.active]
    }

    pub fn is_on(&self, id: &str) -> bool {
        self.profile().mods.iter().any(|e| e.id == id && e.on)
    }

    pub fn unit_path(&self, id: &str, m: &Mod, file: &str) -> PathBuf {
        self.data.join("store").join(id).join(&m.dir).join(file)
    }

    /// Moves a staged mod into the store and lists it in every profile.
    pub fn add(&mut self, staged: Staged, name: Option<String>, hero: Option<String>, gb: Option<Source>, on: bool) -> Result<String> {
        self.check_closed()?;
        let id = unique_id();
        let folder = self.data.join("store").join(&id);
        fs::create_dir_all(&folder).map_err(io("create", &folder))?;
        fs::rename(&staged.dir, folder.join("1")).map_err(io("store", &staged.dir))?;
        let m = Mod {
            name: name.unwrap_or_else(|| tidy_name(&staged.name)),
            hero: hero.or_else(|| staged.hero.map(str::to_string)),
            gb,
            dir: "1".into(),
            units: staged.units.clone(),
            previous: None,
        };
        self.state.mods.insert(id.clone(), m);
        for p in &mut self.state.profiles {
            p.mods.push(Entry { id: id.clone(), on: false });
        }
        self.save()?;
        if on {
            self.set_on(&id, true)?;
        }
        Ok(id)
    }

    /// Swaps in a newer version and keeps the old one for rollback.
    pub fn update(&mut self, id: &str, staged: Staged, gb: Source) -> Result<()> {
        self.check_closed()?;
        let folder = self.data.join("store").join(id);
        let m = self.state.mods.get(id).ok_or("That mod no longer exists")?;
        let next = m.dir.parse::<u32>().unwrap_or(1).max(m.previous.as_ref().and_then(|p| p.dir.parse().ok()).unwrap_or(0)) + 1;
        fs::rename(&staged.dir, folder.join(next.to_string())).map_err(io("store", &staged.dir))?;
        let mut units = staged.units.clone();
        // Keep the same variants enabled when the file names still match.
        if units.len() > 1 {
            let chosen: Vec<&str> = m.units.iter().filter(|u| u.on).map(|u| u.label.as_str()).collect();
            if units.iter().any(|u| chosen.contains(&u.label.as_str())) {
                units.iter_mut().for_each(|u| u.on = chosen.contains(&u.label.as_str()));
            }
        }
        let m = self.state.mods.get_mut(id).unwrap();
        let old = Version { dir: m.dir.clone(), units: std::mem::replace(&mut m.units, units), gb: m.gb.replace(gb) };
        let gone = m.previous.replace(Box::new(old));
        m.dir = next.to_string();
        self.listing.clear();
        self.save()?;
        if let Some(g) = gone {
            let _ = fs::remove_dir_all(folder.join(g.dir));
        }
        self.apply()
    }

    pub fn rollback(&mut self, id: &str) -> Result<()> {
        self.check_closed()?;
        let m = self.state.mods.get_mut(id).ok_or("That mod no longer exists")?;
        let prev = m.previous.take().ok_or("No older version is saved")?;
        let current = Version { dir: std::mem::replace(&mut m.dir, prev.dir), units: std::mem::replace(&mut m.units, prev.units), gb: std::mem::replace(&mut m.gb, prev.gb) };
        m.previous = Some(Box::new(current));
        self.listing.clear();
        self.save()?;
        self.apply()
    }

    pub fn set_on(&mut self, id: &str, on: bool) -> Result<()> {
        self.check_closed()?;
        let hero = self.state.mods.get(id).and_then(|m| m.hero.clone());
        let same: HashSet<String> = match &hero {
            // One skin per hero.
            Some(h) if on => self.state.mods.iter().filter(|(k, m)| k.as_str() != id && m.hero.as_ref() == Some(h)).map(|(k, _)| k.clone()).collect(),
            _ => HashSet::new(),
        };
        let before = self.profile().clone();
        for e in &mut self.profile_mut().mods {
            if e.id == id {
                e.on = on;
            } else if same.contains(&e.id) {
                e.on = false;
            }
        }
        self.apply_or_restore(before)
    }

    fn apply_or_restore(&mut self, before: Profile) -> Result<()> {
        if let Err(e) = self.apply() {
            *self.profile_mut() = before;
            let _ = self.apply();
            return Err(e);
        }
        Ok(())
    }

    pub fn set_unit(&mut self, id: &str, unit: usize, on: bool) -> Result<()> {
        self.check_closed()?;
        if let Some(u) = self.state.mods.get_mut(id).and_then(|m| m.units.get_mut(unit)) {
            u.on = on;
        }
        self.apply()
    }

    pub fn set_hero(&mut self, id: &str, hero: Option<String>) -> Result<()> {
        self.check_closed()?;
        if let Some(m) = self.state.mods.get_mut(id) {
            m.hero = hero;
        }
        if self.is_on(id) {
            return self.set_on(id, true);
        }
        self.save()
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        self.check_closed()?;
        let name = name.trim();
        if let Some(m) = self.state.mods.get_mut(id).filter(|_| !name.is_empty()) {
            m.name = name.chars().take(120).collect();
        }
        self.save()
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.check_closed()?;
        for p in &mut self.state.profiles {
            p.mods.retain(|e| e.id != id);
        }
        self.state.mods.remove(id);
        self.apply()?;
        let _ = fs::remove_dir_all(self.data.join("store").join(id));
        Ok(())
    }

    /// Moves a mod to position `to` in the load order.
    pub fn reorder(&mut self, id: &str, to: usize) -> Result<()> {
        self.check_closed()?;
        let before = self.profile().clone();
        let mods = &mut self.profile_mut().mods;
        let Some(from) = mods.iter().position(|e| e.id == id) else { return Ok(()) };
        let e = mods.remove(from);
        mods.insert(to.min(mods.len()), e);
        self.apply_or_restore(before)
    }

    pub fn new_profile(&mut self, name: &str) -> Result<()> {
        self.check_closed()?;
        let mods = self.profile().mods.clone();
        let name = if name.trim().is_empty() { "Profile" } else { name.trim() };
        self.state.profiles.push(Profile { name: name.to_string(), mods });
        self.state.active = self.state.profiles.len() - 1;
        self.save()
    }

    pub fn switch_profile(&mut self, i: usize) -> Result<()> {
        self.check_closed()?;
        if i >= self.state.profiles.len() {
            return Ok(());
        }
        let old = self.state.active;
        self.state.active = i;
        if let Err(e) = self.apply() {
            self.state.active = old;
            let _ = self.apply();
            return Err(e);
        }
        Ok(())
    }

    pub fn rename_profile(&mut self, name: &str) -> Result<()> {
        self.check_closed()?;
        if !name.trim().is_empty() {
            self.profile_mut().name = name.trim().to_string();
        }
        self.save()
    }

    pub fn delete_profile(&mut self) -> Result<()> {
        self.check_closed()?;
        if self.state.profiles.len() < 2 {
            return Err("You need at least one profile".into());
        }
        self.state.profiles.remove(self.state.active);
        self.state.active = 0;
        self.apply()
    }

    fn entries_of(&mut self, path: &Path) -> &[String] {
        self.listing.entry(path.to_string_lossy().into_owned()).or_insert_with(|| vpk::list(path).unwrap_or_default())
    }

    /// For each enabled mod, the names of other enabled mods replacing the same files.
    pub fn conflicts(&mut self) -> BTreeMap<String, Vec<String>> {
        let on: Vec<(String, Vec<PathBuf>)> = self.profile().mods.iter().filter(|e| e.on).filter_map(|e| {
            let m = self.state.mods.get(&e.id)?;
            Some((e.id.clone(), m.units.iter().filter(|u| u.on).map(|u| self.unit_path(&e.id, m, &u.file)).collect()))
        }).collect();
        let mut owners: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, (_, files)) in on.iter().enumerate() {
            for f in files {
                for p in self.entries_of(f).to_vec() {
                    let v = owners.entry(p).or_default();
                    if !v.contains(&i) {
                        v.push(i);
                    }
                }
            }
        }
        let mut pairs: BTreeMap<usize, HashSet<usize>> = BTreeMap::new();
        for v in owners.values().filter(|v| v.len() > 1) {
            for &a in v {
                pairs.entry(a).or_default().extend(v.iter().filter(|&&b| b != a));
            }
        }
        pairs.into_iter().map(|(a, others)| {
            let mut others: Vec<usize> = others.into_iter().collect();
            others.sort();
            (on[a].0.clone(), others.iter().filter_map(|&b| self.state.mods.get(&on[b].0).map(|m| m.name.clone())).collect())
        }).collect()
    }

    // ---- the game's addons folder ----

    /// Is `name` in addons a file we put there and nobody has replaced?
    fn owns(&self, addons: &Path, name: &str) -> bool {
        self.state.deployed.iter().any(|d| d.name.eq_ignore_ascii_case(name) && (self.state.dirty || fs::metadata(addons.join(name)).is_ok_and(|m| m.len() == d.size)))
    }

    /// Mod files in addons that someone else put there.
    pub fn foreign(&self) -> Vec<PathBuf> {
        let Ok(addons) = self.addons() else { return Vec::new() };
        let mut out: Vec<PathBuf> = list_paks(&addons).into_iter().filter(|p| !self.owns(&addons, &name_of(p))).collect();
        // Folders another manager mounted below addons.
        if let Ok(text) = fs::read_to_string(steam::gameinfo_path(self.game().unwrap_or(Path::new("")))) {
            for mount in gameinfo::game_paths(&text).iter().filter(|p| gameinfo::is_foreign_mount(p)) {
                if util::check_entry_path(mount).is_ok() {
                    out.extend(list_paks(&self.game().map(|g| g.join("game").join(mount)).unwrap_or_default()));
                }
            }
        }
        out
    }

    fn desired(&self) -> Result<Vec<Deployed>> {
        let addons = self.addons()?;
        let taken: HashSet<u32> = list_paks(&addons).iter().filter(|p| !self.owns(&addons, &name_of(p))).filter_map(|p| pak_number(&name_of(p))).collect();
        let mut next = 1;
        let mut out = Vec::new();
        for e in self.profile().mods.iter().filter(|e| e.on) {
            let Some(m) = self.state.mods.get(&e.id) else { continue };
            for u in m.units.iter().filter(|u| u.on) {
                while taken.contains(&next) {
                    next += 1;
                }
                if next > MAX_PAKS {
                    return Err("Deadlock can load at most 99 mod files; turn some off".into());
                }
                let mut put = |file: &str, name: String| -> Result<()> {
                    let src = self.unit_path(&e.id, m, file);
                    let size = fs::metadata(&src).map_err(|_| format!("Files for \"{}\" are missing; delete it and add it again", m.name))?.len();
                    out.push(Deployed { name, src: format!("{}/{}/{file}", e.id, m.dir), size });
                    Ok(())
                };
                for (part, file) in &u.parts {
                    put(file, format!("pak{next:02}_{part}.vpk"))?;
                }
                put(&u.file, format!("pak{next:02}_dir.vpk"))?;
                next += 1;
            }
        }
        Ok(out)
    }

    /// Makes addons match the active profile. Safe to repeat after a crash.
    pub fn apply(&mut self) -> Result<()> {
        if self.state.game.is_none() {
            return self.save();
        }
        self.check_closed()?;
        let addons = self.addons()?;
        let want = self.desired()?;
        if !want.is_empty() {
            fs::create_dir_all(&addons).map_err(io("create", &addons))?;
            self.ensure_mods_line()?;
        }
        let was_dirty = self.state.dirty;
        let have: Vec<Deployed> = self.state.deployed.iter().filter(|d| self.owns(&addons, &d.name) && addons.join(&d.name).exists()).cloned().collect();
        if !was_dirty && have.len() == want.len() && want.iter().all(|w| have.contains(w)) {
            self.state.deployed = have;
            return self.save();
        }
        // Record every name we are about to touch before touching it.
        let mut union = have.clone();
        union.extend(want.iter().cloned());
        self.state.deployed = union;
        self.state.dirty = true;
        self.save()?;

        for stray in fs::read_dir(&addons).into_iter().flatten().flatten() {
            let n = stray.file_name().to_string_lossy().into_owned();
            if n.starts_with("dmm-move-") || n.ends_with(".dmm-part") {
                let _ = fs::remove_file(stray.path());
            }
        }
        // Set aside files that are in the wrong place; reuse them where possible.
        let mut spare: Vec<(String, PathBuf)> = Vec::new();
        let mut kept: HashSet<&str> = HashSet::new();
        for (i, h) in have.iter().enumerate() {
            if !was_dirty && want.contains(h) {
                kept.insert(&h.name);
            } else if addons.join(&h.name).exists() {
                let aside = addons.join(format!("dmm-move-{i}.tmp"));
                fs::rename(addons.join(&h.name), &aside).map_err(io("move", &addons.join(&h.name)))?;
                if !was_dirty {
                    spare.push((h.src.clone(), aside));
                }
            }
        }
        for w in want.iter().filter(|w| !kept.contains(w.name.as_str())) {
            let to = addons.join(&w.name);
            match spare.iter().position(|s| s.0 == w.src) {
                Some(i) => fs::rename(spare.swap_remove(i).1, &to).map_err(io("move", &to))?,
                None => util::place(&self.data.join("store").join(&w.src), &to)?,
            }
        }
        for stray in fs::read_dir(&addons).into_iter().flatten().flatten() {
            if stray.file_name().to_string_lossy().starts_with("dmm-move-") {
                let _ = fs::remove_file(stray.path());
            }
        }
        self.state.deployed = want;
        self.state.dirty = false;
        self.save()
    }

    // ---- gameinfo.gi ----

    pub fn backup_gameinfo(&self) -> Result<()> {
        let path = steam::gameinfo_path(self.game()?);
        let current = fs::read(&path).map_err(io("read", &path))?;
        let dir = self.data.join("backups");
        fs::create_dir_all(&dir).map_err(io("create", &dir))?;
        let mut old: Vec<PathBuf> = fs::read_dir(&dir).map_err(io("read", &dir))?.flatten().map(|e| e.path()).collect();
        old.sort();
        if old.last().and_then(|p| fs::read(p).ok()).as_deref() == Some(&current[..]) {
            return Ok(());
        }
        util::write_atomic(&dir.join(format!("{:012}-{}.gi", util::now(), unique_id())), &current)?;
        for extra in old.iter().take((old.len() + 1).saturating_sub(BACKUPS)) {
            let _ = fs::remove_file(extra);
        }
        Ok(())
    }

    pub fn read_gameinfo(&self) -> Result<String> {
        let path = steam::gameinfo_path(self.game()?);
        fs::read_to_string(&path).map_err(io("read", &path))
    }

    pub fn write_gameinfo(&self, text: &str) -> Result<()> {
        self.check_closed()?;
        gameinfo::validate(text)?;
        self.backup_gameinfo()?;
        util::write_atomic(&steam::gameinfo_path(self.game()?), text.as_bytes())
    }

    /// Adds the citadel/addons line if it's missing.
    pub fn ensure_mods_line(&mut self) -> Result<bool> {
        let text = self.read_gameinfo()?;
        let Some(new) = gameinfo::add_mods_line(&text)? else { return Ok(false) };
        let ours = self.state.config_on.is_some() && self.state.config_hash == hash(&text);
        self.write_gameinfo(&new)?;
        if ours {
            self.state.config_hash = hash(&new);
        }
        Ok(true)
    }

    /// Run at startup and before Play: repairs what a game update undid.
    /// Returns a line to show when something needs the player's attention.
    pub fn check_game(&mut self) -> Result<Option<String>> {
        if self.state.game.is_none() || self.game_running() {
            return Ok(None);
        }
        let mut note = None;
        if self.state.config_on.is_some() && self.state.config_hash != hash(&self.read_gameinfo()?) {
            self.state.config_on = None;
            note = Some("A game update replaced gameinfo.gi, so your config is off".to_string());
        }
        if self.state.dirty || self.profile().mods.iter().any(|e| e.on) || !self.state.deployed.is_empty() {
            self.apply()?;
            if self.profile().mods.iter().any(|e| e.on) {
                self.ensure_mods_line()?;
            }
        }
        self.save()?;
        Ok(note)
    }

    /// Moves mod files put there by hand or by another manager into the library.
    /// The originals are kept in a backup folder.
    pub fn take_over(&mut self) -> Result<usize> {
        self.check_closed()?;
        let files = self.foreign();
        let backup = self.data.join("moved").join(unique_id());
        fs::create_dir_all(&backup).map_err(io("create", &backup))?;
        let known: HashSet<(u64, String)> = self.state.mods.iter().flat_map(|(id, m)| m.units.iter().map(move |u| (id, m, u))).filter_map(|(id, m, u)| {
            let p = self.unit_path(id, m, &u.file);
            Some((fs::metadata(&p).ok()?.len(), util::file_md5(&p).ok()?))
        }).collect();

        // Group each main file with its parts.
        let mut groups: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
        for f in &files {
            let (base, _, _) = split_vpk_name(&name_of(f));
            groups.entry((f.parent().unwrap().to_path_buf(), base)).or_default().push(f.clone());
        }
        let mut count = 0;
        for (i, ((_, base), group)) in groups.into_iter().enumerate() {
            let safe = backup.join(i.to_string());
            fs::create_dir_all(&safe).map_err(io("create", &safe))?;
            for f in &group {
                util::place(f, &safe.join(name_of(f)))?;
            }
            let Some(main) = group.iter().find(|f| split_vpk_name(&name_of(f)).1.is_none()) else { continue };
            let main = safe.join(name_of(main));
            let copy = (fs::metadata(&main).map_err(io("read", &main))?.len(), util::file_md5(&main)?);
            if !known.contains(&copy) {
                // Zip the group into a staging folder by way of `stage` on the main file.
                let mut staged = stage(&self.data, &main)?;
                for f in group.iter().filter(|f| split_vpk_name(&name_of(f)).1.is_some()) {
                    let part = split_vpk_name(&name_of(f)).1.unwrap();
                    util::place(f, &staged.dir.join(name_of(f)))?;
                    staged.units[0].parts.push((part, name_of(f)));
                }
                let on = !group.is_empty();
                self.add(staged, Some(format!("Imported {base}")), None, None, false)?;
                // Turned on directly: these were already loading together.
                if on {
                    if let Some(e) = self.profile_mut().mods.last_mut() {
                        e.on = true;
                    }
                }
                count += 1;
            }
            for f in &group {
                fs::remove_file(f).map_err(io("move", f))?;
            }
        }
        if self.game().is_ok() {
            let text = self.read_gameinfo()?;
            let new = gameinfo::strip_profile_mounts(&text)?;
            if new != text {
                self.write_gameinfo(&new)?;
            }
        }
        self.apply()?;
        Ok(count)
    }
}

pub fn hash(text: &str) -> String {
    format!("{:x}", md5::compute(text))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn pak_number(name: &str) -> Option<u32> {
    let rest = name.to_ascii_lowercase().strip_prefix("pak")?.strip_suffix(".vpk")?.to_string();
    rest.split('_').next()?.parse().ok()
}

/// `pakNN_*.vpk` files, the only names the game loads from a mod folder.
fn list_paks(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && pak_number(&name_of(p)).is_some()).collect();
    out.sort();
    out
}
