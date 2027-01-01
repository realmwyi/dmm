//! The library, profiles and the game's addons folder.
use crate::archive::{self, Want};
use crate::model::*;
use crate::util::{self, io};
use crate::{crash, gameinfo, heroes, steam, vpk, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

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
    let name = source.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Mod".into());
    if source.is_dir() {
        return Err(format!("{name} is a folder; add the files inside it"));
    }
    let mut staged = Staged { dir: data.join("staging").join(unique_id()), name, hero: None, units: Vec::new() };
    let files = archive::extract(source, &staged.dir, Want::Vpk)?;
    group(&mut staged, files)?;
    Ok(staged)
}

/// Copies loose VPK files, each under the given name, into a staging folder.
pub fn stage_files(data: &Path, name: &str, files: &[(PathBuf, String)]) -> Result<Staged> {
    let mut staged = Staged { dir: data.join("staging").join(unique_id()), name: name.into(), hero: None, units: Vec::new() };
    fs::create_dir_all(&staged.dir).map_err(io("create", &staged.dir))?;
    let mut out = Vec::new();
    for (n, (from, inner)) in files.iter().enumerate() {
        let inner = util::safe_name(inner);
        let mut file = staged.dir.join(&inner);
        if file.exists() {
            file = staged.dir.join(format!("{n}-{inner}"));
        }
        util::place(from, &file)?;
        out.push(archive::Extracted { inner, file });
    }
    group(&mut staged, out)?;
    Ok(staged)
}

/// Sorts unpacked files into units: a main VPK with its numbered parts.
fn group(staged: &mut Staged, files: Vec<archive::Extracted>) -> Result<()> {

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
        let listing = vpk::read(&main.file)?;
        let paths: Vec<String> = listing.files.into_iter().map(|f| f.0).collect();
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
        if let Some(n) = (0..listing.parts).map(|n| format!("{n:03}")).find(|n| !parts.iter().any(|p| &p.0 == n)) {
            let (_, name) = main.inner.rsplit_once('/').unwrap_or(("", &main.inner));
            return Err(format!("{name} is incomplete: part {n} is missing. Add the original .zip, or keep all its files together"));
        }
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
    Ok(())
}

/// A nicer mod name than the download's file name.
fn tidy_name(raw: &str) -> String {
    let n = raw.trim_end_matches("_dir").replace(['_', '+'], " ");
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() { "Mod".into() } else { n }
}

/// A file as it was when read: path, size and time.
type Stamp = (PathBuf, u64, Option<std::time::SystemTime>);

/// Another enabled mod that this one can't sensibly be used with.
#[derive(Clone, Debug, PartialEq)]
pub struct Clash {
    pub id: String,
    /// Both are skins for this hero; otherwise they are the same mod twice.
    pub hero: Option<String>,
    /// It is higher in the list, so its files are the ones used.
    pub wins: bool,
}

/// Files that come along with mods but don't decide how the game looks: notes
/// and caches of modding tools, and the stock textures they bundle.
fn leftover(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stock = ["materials/default/", "materials/debug/", "materials/dev/"].iter().any(|d| path.starts_with(d)) && name.ends_with(".vtex_c");
    // Translations are the only .txt files the game reads.
    let note = [".txt", ".md", ".url", ".html"].iter().any(|e| name.ends_with(e)) && !path.starts_with("resource/");
    stock || note || name.ends_with(".soc") || name == "image_compiler.vdata_c" || path.starts_with("deadlockforge/")
}

/// A mod file in the game folder that the library doesn't know.
#[derive(Clone, Debug)]
pub struct Unknown {
    /// The main file and its numbered parts.
    pub files: Vec<PathBuf>,
    /// Its name in the game folder, such as "pak03".
    pub pak: String,
    /// What it seems to be, such as "Haze skin".
    pub guess: String,
    pub main: Option<PathBuf>,
    /// Tells its contents apart, whatever the file is called.
    pub print: String,
    pub known: Option<Known>,
    /// How many game files it replaces.
    pub changes: usize,
    pub size: u64,
}

#[derive(Clone)]
pub struct Core {
    pub data: PathBuf,
    pub state: State,
    /// Deadlock's settings in Steam's folder for whoever is signed in.
    pub settings: Option<PathBuf>,
    probe: Probe,
    listing: HashMap<Stamp, Arc<Vec<(String, u32)>>>,
}

/// What the library screen shows besides the saved state.
#[derive(Default)]
pub struct Survey {
    pub running: bool,
    pub conflicts: BTreeMap<String, Vec<Clash>>,
    /// The crosshair the game has now.
    pub crosshair: Option<crate::crosshair::Look>,
    pub unknown: Vec<Unknown>,
    /// Another mod manager looks after files in the game folder.
    pub managed: bool,
    /// gameinfo.gi had custom settings before any config of ours.
    pub custom_base: bool,
    pub missing: HashSet<String>,
    pub outdated: HashSet<String>,
}

impl Core {
    pub fn load(data: &Path, probe: Probe) -> Result<(Core, Option<String>)> {
        fs::create_dir_all(data).map_err(io("create", data))?;
        let path = data.join("state.json");
        let parse = |p: &Path| fs::read(p).ok().and_then(|b| serde_json::from_slice::<State>(&b).ok());
        let mut warning = None;
        // Backup tools and virus scanners can hold the file for a moment.
        // That isn't damage, so never fall back to an older copy for it.
        let mut read = fs::read(&path);
        for _ in 0..20 {
            match &read {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    read = fs::read(&path);
                }
                _ => break,
            }
        }
        let state = match read {
            Ok(bytes) => match serde_json::from_slice::<State>(&bytes) {
                Ok(s) => s,
                Err(_) => {
                    let _ = fs::copy(&path, data.join("state.damaged.json"));
                    let old = parse(&data.join("state.bak"));
                    warning = Some(if old.is_some() { "Settings were damaged; restored the last good copy" } else { "Settings were damaged; your mod files are still in the app folder" }.to_string());
                    old.unwrap_or_default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => parse(&data.join("state.bak")).unwrap_or_default(),
            Err(e) => return Err(io("open", &path)(e)),
        };
        let mut core = Core { data: data.to_path_buf(), state, settings: None, probe, listing: HashMap::new() };
        if core.state.profiles.is_empty() {
            core.state.profiles.push(Profile { name: "Default".into(), ..Default::default() });
        }
        core.state.asked |= core.state.lookups >= 3;
        core.state.active = core.state.active.min(core.state.profiles.len() - 1);
        Ok((core, warning))
    }

    /// Half-finished downloads and unpacks from an earlier run. Listed before
    /// any new ones start, and deleted in the background.
    pub fn leftovers(&self) -> Vec<PathBuf> {
        ["staging", "downloads"].iter().flat_map(|d| fs::read_dir(self.data.join(d))).flatten().flatten().map(|e| e.path()).collect()
    }

    pub fn save(&self) -> Result<()> {
        let path = self.data.join("state.json");
        let json = serde_json::to_vec_pretty(&self.state).map_err(|e| e.to_string())?;
        let old = fs::read(&path).unwrap_or_default();
        if old == json {
            return Ok(());
        }
        if serde_json::from_slice::<State>(&old).is_ok() {
            util::write_atomic(&self.data.join("state.bak"), &old)?;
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

    /// Runs a change that either finishes or leaves everything as it was.
    pub fn attempt<T>(&mut self, f: impl FnOnce(&mut Core) -> Result<T>) -> Result<T> {
        self.check_closed()?;
        let before = self.state.clone();
        f(self).map_err(|e| {
            let now = std::mem::replace(&mut self.state, before);
            // These describe the disk, not the player's choices.
            self.state.deployed = now.deployed;
            self.state.deployed_in = now.deployed_in;
            self.state.dirty = now.dirty;
            if self.apply().is_err() {
                let _ = self.save();
            }
            e
        })
    }

    pub fn game(&self) -> Result<&Path> {
        self.state.game.as_deref().filter(|g| steam::is_game_dir(g)).ok_or_else(|| "Choose your Deadlock folder first".into())
    }

    pub fn addons(&self) -> Result<PathBuf> {
        Ok(self.game()?.join("game").join("citadel").join("addons"))
    }

    /// The folder name the game loads our files through.
    pub fn mount(&self) -> &'static str {
        if self.state.own_folder { gameinfo::OWN } else { gameinfo::ADDONS }
    }

    pub fn mods_dir(&self) -> Result<PathBuf> {
        Ok(self.game()?.join("game").join(self.mount()))
    }

    pub fn set_game(&mut self, dir: &Path) -> Result<()> {
        let game = steam::resolve_game_dir(dir).ok_or("That folder doesn't contain Deadlock")?;
        if self.state.game.as_ref() != Some(&game) {
            // Another copy of the game: leave the old one as it was. If the old
            // one is gone, Steam moved it, and what we know still holds.
            if self.game().is_ok() {
                self.check_closed()?;
                if self.state.config_on.is_some() {
                    self.restore_config()?;
                }
                let old = self.mods_dir()?;
                self.withdraw(&old)?;
                self.state.own_folder = false;
            }
            self.state.game = Some(game);
        }
        self.save()
    }

    /// Takes our files out of `dir`.
    fn withdraw(&mut self, dir: &Path) -> Result<()> {
        self.rescue(dir);
        for d in &self.state.deployed {
            if owned(&self.state.deployed, dir, &d.name) {
                let p = dir.join(&d.name);
                fs::remove_file(&p).map_err(io("remove", &p))?;
            }
        }
        self.state.deployed.clear();
        self.state.deployed_in = None;
        self.state.dirty = false;
        let _ = fs::remove_dir(dir);
        Ok(())
    }

    /// Copies a mod's file back from the game when the library's copy is gone.
    fn rescue(&self, dir: &Path) {
        for d in &self.state.deployed {
            let store = self.data.join("store").join(&d.src);
            let known = d.src.split('/').next().is_some_and(|id| self.state.mods.contains_key(id));
            if known && !store.exists() && owned(&self.state.deployed, dir, &d.name) {
                if let Some(parent) = store.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = util::place(&dir.join(&d.name), &store);
            }
        }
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
        let id = unique_id();
        let folder = self.data.join("store").join(&id);
        let result = self.attempt(|c| c.add_as(&id, &folder, staged, name, hero, gb, on));
        if result.is_err() {
            let _ = fs::remove_dir_all(&folder);
        }
        result.map(|_| id)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_as(&mut self, id: &str, folder: &Path, staged: Staged, name: Option<String>, hero: Option<String>, gb: Option<Source>, on: bool) -> Result<()> {
        fs::create_dir_all(folder).map_err(io("create", folder))?;
        fs::rename(&staged.dir, folder.join("1")).map_err(io("store", &staged.dir))?;
        let m = Mod {
            name: name.unwrap_or_else(|| tidy_name(&staged.name)),
            hero: hero.or_else(|| staged.hero.map(str::to_string)),
            gb,
            dir: "1".into(),
            units: staged.units.clone(),
            ..Default::default()
        };
        self.state.mods.insert(id.to_string(), m);
        for p in &mut self.state.profiles {
            p.mods.push(Entry { id: id.to_string(), on: false });
        }
        self.save()?;
        if on {
            self.set_on(id, true)?;
        }
        Ok(())
    }

    /// Adds a mod to one profile, on or off; the others list it turned off.
    pub fn install(&mut self, staged: Staged, name: Option<String>, hero: Option<String>, gb: Option<Source>, about: &str, place: &Place) -> Result<String> {
        let mut made = None;
        let result = self.attempt(|c| {
            let id = c.add(staged, name, hero, gb, false)?;
            made = Some(id.clone());
            if let Some(m) = c.state.mods.get_mut(&id) {
                m.about = about.trim().chars().take(200).collect();
            }
            // Profiles can change while a download runs, so go by name too.
            let named = place.profile.as_ref().and_then(|(i, name)| {
                let all = &c.state.profiles;
                if all.get(*i).is_some_and(|p| &p.name == name) { Some(*i) } else { all.iter().position(|p| &p.name == name) }
            });
            match named {
                _ if !place.on => c.save()?,
                Some(i) if i != c.state.active => {
                    c.choose(i, &id, true);
                    c.save()?;
                }
                _ => c.set_on(&id, true)?,
            }
            Ok(id)
        });
        if let (Err(_), Some(id)) = (&result, made) {
            let _ = fs::remove_dir_all(self.data.join("store").join(id));
        }
        result
    }

    /// Turns a mod on or off in a profile, with one skin per hero.
    fn choose(&mut self, profile: usize, id: &str, on: bool) {
        let hero = self.state.mods.get(id).and_then(|m| m.hero.clone());
        let same: HashSet<String> = match &hero {
            Some(h) if on => self.state.mods.iter().filter(|(k, m)| k.as_str() != id && m.hero.as_ref() == Some(h)).map(|(k, _)| k.clone()).collect(),
            _ => HashSet::new(),
        };
        let p = &mut self.state.profiles[profile];
        if !on {
            // Turned off on purpose, so "Turn back on" leaves it off.
            p.resting.retain(|r| r != id);
        }
        for e in &mut p.mods {
            if e.id == id {
                e.on = on;
            } else if same.contains(&e.id) {
                e.on = false;
            }
        }
    }

    /// The pak numbers each mod has in the game folder.
    pub fn pak_numbers(&self) -> HashMap<String, Vec<u32>> {
        let mut out: HashMap<String, Vec<u32>> = HashMap::new();
        for d in self.state.deployed.iter().filter(|d| d.name.ends_with("_dir.vpk")) {
            if let (Some(id), Some(n)) = (d.src.split('/').next(), pak_number(&d.name)) {
                out.entry(id.to_string()).or_default().push(n);
            }
        }
        out
    }

    /// Swaps in a newer version and keeps the old one for rollback.
    pub fn update(&mut self, id: &str, staged: Staged, gb: Source) -> Result<()> {
        let folder = self.data.join("store").join(id);
        let m = self.state.mods.get(id).ok_or("That mod no longer exists")?;
        let next = m.dir.parse::<u32>().unwrap_or(1).max(m.previous.as_ref().and_then(|p| p.dir.parse().ok()).unwrap_or(0)) + 1;
        let new = folder.join(next.to_string());
        let result = self.attempt(|c| {
            fs::create_dir_all(&folder).map_err(io("create", &folder))?;
            fs::rename(&staged.dir, &new).map_err(io("store", &staged.dir))?;
            let broken = c.missing(id);
            let m = c.state.mods.get_mut(id).ok_or("That mod no longer exists")?;
            let mut units = staged.units.clone();
            // Keep the same variants enabled when the file names still match.
            if units.len() > 1 {
                let chosen: Vec<&str> = m.units.iter().filter(|u| u.on).map(|u| u.label.as_str()).collect();
                if units.iter().any(|u| chosen.contains(&u.label.as_str())) {
                    units.iter_mut().for_each(|u| u.on = chosen.contains(&u.label.as_str()));
                }
            }
            let old = Version { dir: m.dir.clone(), units: std::mem::replace(&mut m.units, units), gb: m.gb.replace(gb) };
            // Files that are gone are no use for a rollback.
            let gone = if broken { None } else { m.previous.replace(Box::new(old)) };
            m.dir = next.to_string();
            c.apply()?;
            Ok(gone)
        });
        match result {
            Ok(gone) => {
                if let Some(g) = gone {
                    let _ = fs::remove_dir_all(folder.join(g.dir));
                }
                Ok(())
            }
            Err(e) => {
                let _ = fs::remove_dir_all(new);
                Err(e)
            }
        }
    }

    /// Says which GameBanana file a mod is, so it can be updated.
    pub fn link(&mut self, id: &str, gb: Source, name: &str, about: &str) -> Result<()> {
        if let Some(m) = self.state.mods.get_mut(id) {
            m.gb = Some(gb);
            // A name the player typed stays; "Sounds (pak05)" and the like don't.
            if m.name.to_lowercase().contains("pak") {
                m.name = name.chars().take(120).collect();
            }
            m.about = about.chars().take(200).collect();
        }
        self.save()
    }

    /// Notes that the player looked at files up to `date` and kept theirs.
    pub fn skip_update(&mut self, id: &str, date: u64) -> Result<()> {
        if let Some(g) = self.state.mods.get_mut(id).and_then(|m| m.gb.as_mut()) {
            g.file_date = g.file_date.max(date);
        }
        self.save()
    }

    pub fn rollback(&mut self, id: &str) -> Result<()> {
        self.attempt(|c| {
            let m = c.state.mods.get_mut(id).ok_or("That mod no longer exists")?;
            let prev = m.previous.take().ok_or("No older version is saved")?;
            let current = Version { dir: std::mem::replace(&mut m.dir, prev.dir), units: std::mem::replace(&mut m.units, prev.units), gb: std::mem::replace(&mut m.gb, prev.gb) };
            m.previous = Some(Box::new(current));
            c.apply()
        })
    }

    pub fn set_on(&mut self, id: &str, on: bool) -> Result<()> {
        if on && self.missing(id) {
            return Err("This mod's files are missing; delete it and add it again".into());
        }
        self.attempt(|c| {
            c.choose(c.state.active, id, on);
            c.apply()
        })
    }

    /// Whether "Turn all off" left mods to turn back on.
    pub fn resting(&self) -> bool {
        let p = self.profile();
        p.mods.iter().any(|e| !e.on && p.resting.contains(&e.id))
    }

    pub fn all_off(&mut self) -> Result<()> {
        self.attempt(|c| {
            let p = c.profile_mut();
            p.resting = p.mods.iter().filter(|e| e.on).map(|e| e.id.clone()).collect();
            p.mods.iter_mut().for_each(|e| e.on = false);
            c.apply()
        })
    }

    /// Turns on what `all_off` turned off, except a skin whose hero has
    /// another one on by now.
    pub fn back_on(&mut self) -> Result<()> {
        self.attempt(|c| {
            let hero = |id: &str| c.state.mods.get(id).and_then(|m| m.hero.clone());
            let p = c.profile();
            let mut taken: HashSet<String> = p.mods.iter().filter(|e| e.on).filter_map(|e| hero(&e.id)).collect();
            let wake: HashSet<String> = p.mods.iter().filter(|e| !e.on && p.resting.contains(&e.id) && hero(&e.id).is_none_or(|h| taken.insert(h))).map(|e| e.id.clone()).collect();
            let p = c.profile_mut();
            p.resting.clear();
            p.mods.iter_mut().filter(|e| wake.contains(&e.id)).for_each(|e| e.on = true);
            c.apply()
        })
    }

    pub fn set_unit(&mut self, id: &str, unit: usize, on: bool) -> Result<()> {
        self.attempt(|c| {
            if let Some(u) = c.state.mods.get_mut(id).and_then(|m| m.units.get_mut(unit)) {
                u.on = on;
            }
            c.apply()
        })
    }

    pub fn set_hero(&mut self, id: &str, hero: Option<String>) -> Result<()> {
        self.attempt(|c| {
            if let Some(m) = c.state.mods.get_mut(id) {
                m.hero = hero;
            }
            if c.is_on(id) && !c.missing(id) {
                return c.set_on(id, true);
            }
            c.save()
        })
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
        self.attempt(|c| {
            for p in &mut c.state.profiles {
                p.mods.retain(|e| e.id != id);
            }
            c.state.mods.remove(id);
            c.apply()
        })?;
        let _ = fs::remove_dir_all(self.data.join("store").join(id));
        Ok(())
    }

    /// Moves a mod to position `to` in the load order.
    pub fn reorder(&mut self, id: &str, to: usize) -> Result<()> {
        self.attempt(|c| {
            let mods = &mut c.profile_mut().mods;
            let Some(from) = mods.iter().position(|e| e.id == id) else { return Ok(()) };
            let e = mods.remove(from);
            mods.insert(to.min(mods.len()), e);
            c.apply()
        })
    }

    pub fn new_profile(&mut self, name: &str) -> Result<()> {
        self.check_closed()?;
        let mods = self.profile().mods.clone();
        let name = if name.trim().is_empty() { "Profile" } else { name.trim() };
        self.state.profiles.push(Profile { name: name.to_string(), mods, resting: self.profile().resting.clone(), from: String::new() });
        self.state.active = self.state.profiles.len() - 1;
        self.save()
    }

    pub fn switch_profile(&mut self, i: usize) -> Result<()> {
        self.attempt(|c| {
            if i < c.state.profiles.len() {
                c.state.active = i;
            }
            c.apply()
        })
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
        self.attempt(|c| {
            c.state.profiles.remove(c.state.active);
            c.state.active = 0;
            c.apply()
        })
    }

    /// Files a mod needs that the library no longer has.
    pub fn missing(&self, id: &str) -> bool {
        self.state.mods.get(id).is_some_and(|m| m.units.iter().filter(|u| u.on).any(|u| {
            std::iter::once(&u.file).chain(u.parts.iter().map(|p| &p.1)).any(|f| !self.unit_path(id, m, f).is_file())
        }))
    }

    fn entries_of(&mut self, path: &Path) -> Arc<Vec<(String, u32)>> {
        let meta = fs::metadata(path).ok();
        let stamp = (path.to_path_buf(), meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified().ok()));
        self.listing.entry(stamp).or_insert_with(|| Arc::new(vpk::read(path).unwrap_or_default().files)).clone()
    }

    /// A mod's name with its number in the game, since names can repeat.
    pub fn label(&self, id: &str) -> String {
        let name = self.state.mods.get(id).map_or("", |m| &m.name);
        match self.pak_numbers().get(id) {
            Some(n) if !name.contains(&format!("(pak{:02})", n[0])) => format!("{name} (pak{:02})", n[0]),
            _ => name.to_string(),
        }
    }

    /// Enabled mods that don't belong together: two skins for one hero, or two
    /// versions of one mod. Mods that merely share a few files are fine, and so
    /// is a small add-on next to the mod it belongs to.
    pub fn conflicts(&mut self) -> BTreeMap<String, Vec<Clash>> {
        let on: Vec<(String, Option<String>, Vec<PathBuf>)> = self.profile().mods.iter().filter(|e| e.on).filter_map(|e| {
            let m = self.state.mods.get(&e.id)?;
            Some((e.id.clone(), m.hero.clone(), m.units.iter().filter(|u| u.on).map(|u| self.unit_path(&e.id, m, &u.file)).collect()))
        }).collect();
        let lists: Vec<Vec<Arc<Vec<(String, u32)>>>> = on.iter().map(|m| m.2.iter().map(|f| self.entries_of(f)).collect()).collect();
        let files: Vec<HashMap<&str, u32>> = lists.iter().map(|l| l.iter().flat_map(|u| u.iter()).filter(|f| !leftover(&f.0)).map(|f| (f.0.as_str(), f.1)).collect()).collect();
        let mut out: BTreeMap<String, Vec<Clash>> = BTreeMap::new();
        for a in 0..on.len() {
            for b in a + 1..on.len() {
                let hero = on[a].1.clone().filter(|_| on[a].1 == on[b].1);
                if hero.is_none() {
                    let (small, big) = if files[a].len() < files[b].len() { (&files[a], &files[b]) } else { (&files[b], &files[a]) };
                    // Versions of one mod have most files in common.
                    if small.is_empty() || small.len() * 2 < big.len() || small == big {
                        continue;
                    }
                    if small.keys().filter(|p| big.contains_key(*p)).count() * 2 < big.len() {
                        continue;
                    }
                }
                out.entry(on[a].0.clone()).or_default().push(Clash { id: on[b].0.clone(), hero: hero.clone(), wins: false });
                out.entry(on[b].0.clone()).or_default().push(Clash { id: on[a].0.clone(), hero, wins: true });
            }
        }
        out
    }

    /// Everything slow the library screen needs, gathered off the UI thread.
    pub fn survey(&mut self) -> Survey {
        Survey {
            running: self.game_running(),
            conflicts: self.conflicts(),
            crosshair: self.game_crosshair(),
            unknown: self.unknown(),
            managed: self.managed(),
            custom_base: self.custom_base(),
            missing: self.state.mods.keys().filter(|id| self.missing(id)).cloned().collect(),
            outdated: self.state.configs.iter().filter(|c| self.outdated(c)).map(|c| c.id.clone()).collect(),
        }
    }

    // ---- the game's addons folder ----

    /// Other managers' folders the game loads right now.
    fn foreign_mounts(&self) -> Vec<String> {
        let Ok(text) = self.read_gameinfo() else { return Vec::new() };
        gameinfo::game_paths(&text).into_iter().filter(|p| gameinfo::is_addons_mount(p) && util::check_entry_path(p).is_ok()).map(|p| p.trim_end_matches('/').to_string()).filter(|p| p != gameinfo::OWN && (p != gameinfo::ADDONS || self.state.own_folder)).collect()
    }

    /// Whether another manager looks after files in the game folder. Those
    /// must stay exactly where they are.
    pub fn managed(&self) -> bool {
        !self.foreign_mounts().is_empty() || self.addons().is_ok_and(|a| a.join(".dmm.json").exists())
    }

    /// Mod files the game loads that someone else put there.
    pub fn foreign(&self) -> Vec<PathBuf> {
        let Ok(dir) = self.mods_dir() else { return Vec::new() };
        let mut out: Vec<PathBuf> = list_paks(&dir).into_iter().filter(|p| !owned(&self.state.deployed, &dir, &name_of(p))).collect();
        if let Ok(game) = self.game() {
            for mount in self.foreign_mounts() {
                out.extend(list_paks(&game.join("game").join(mount)));
            }
        }
        out
    }

    /// The same, one entry per mod, with a guess at what each is.
    pub fn unknown(&mut self) -> Vec<Unknown> {
        let groups = group_paks(self.foreign());
        groups.into_iter().map(|((_, pak), files)| {
            let main = files.iter().find(|f| split_vpk_name(&name_of(f)).1.is_none()).cloned();
            let inside = main.as_ref().map(|m| self.entries_of(m)).unwrap_or_default();
            let paths: Vec<String> = inside.iter().map(|f| f.0.clone()).collect();
            // Damaged files have no contents to tell them apart by.
            let print = if inside.is_empty() { hash(&format!("{pak} {}", main.as_ref().and_then(|m| fs::metadata(m).ok()).map_or(0, |m| m.len()))) } else { print(&inside) };
            Unknown {
                known: self.state.known.get(&print).cloned(),
                print,
                main,
                guess: if paths.is_empty() { "Damaged file".into() } else { heroes::describe(&paths) },
                changes: paths.len(),
                size: files.iter().filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum(),
                pak,
                files,
            }
        }).collect()
    }

    /// Keeps what a lookup found. Names given meanwhile stay.
    pub fn learn(&mut self, found: Vec<(String, Known)>) -> Result<()> {
        for (print, k) in found {
            self.state.known.entry(print).or_insert(k);
        }
        self.save()
    }

    /// Names a mod in the game folder. Only the name is saved; its files stay
    /// as they are.
    pub fn name_unknown(&mut self, print: &str, name: &str) -> Result<()> {
        let name: String = name.trim().chars().take(120).collect();
        if name.is_empty() {
            return Ok(());
        }
        self.state.known.entry(print.to_string()).or_default().name = name;
        self.save()
    }

    /// The question about mods that were there before has been answered.
    pub fn settle(&mut self) -> Result<()> {
        self.state.asked = true;
        self.save()
    }

    fn desired(&self) -> Result<Vec<Deployed>> {
        let dir = self.mods_dir()?;
        let taken: HashSet<u32> = list_paks(&dir).iter().filter(|p| !owned(&self.state.deployed, &dir, &name_of(p))).filter_map(|p| pak_number(&name_of(p))).collect();
        let mut next = 1;
        let mut out = Vec::new();
        // One broken mod must not stop the others, or its own removal.
        for e in self.profile().mods.iter().filter(|e| e.on && !self.missing(&e.id)) {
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
                    let size = fs::metadata(&src).map_err(io("read", &src))?.len();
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
        let addons = self.mods_dir()?;
        if let Some(old) = self.state.deployed_in.clone().filter(|o| o != &addons && o.is_dir()) {
            self.withdraw(&old)?;
        }
        self.state.deployed_in = Some(addons.clone());
        self.rescue(&addons);
        let want = self.desired()?;
        if !want.is_empty() || self.state.own_folder {
            fs::create_dir_all(&addons).map_err(io("create", &addons))?;
            self.ensure_mods_line()?;
        }
        let was_dirty = self.state.dirty;
        let have: Vec<Deployed> = self.state.deployed.iter().filter(|d| fs::metadata(addons.join(&d.name)).is_ok_and(|m| m.len() == d.size)).cloned().collect();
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
        // After a crash the record can name one file twice.
        let mut done: HashSet<&str> = HashSet::new();
        // Set aside files that are in the wrong place; reuse them where possible.
        let mut spare: Vec<(String, PathBuf)> = Vec::new();
        let mut kept: HashSet<&str> = HashSet::new();
        for (i, h) in have.iter().enumerate() {
            if !done.insert(&h.name) {
                continue;
            }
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
            let _doing = crash::doing("applying changes", Some(&w.name));
            match spare.iter().position(|s| s.0 == w.src) {
                Some(i) => fs::rename(spare.swap_remove(i).1, &to).map_err(io("move", &to))?,
                None => util::place(&self.data.join("store").join(&w.src), &to)?,
            }
            crash::test_point("apply");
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
        self.backup(&steam::gameinfo_path(self.game()?), "backups", "gi")
    }

    /// Keeps a copy of a game file in a folder of ours before it changes.
    pub(crate) fn backup(&self, path: &Path, folder: &str, ext: &str) -> Result<()> {
        let current = fs::read(path).map_err(io("read", path))?;
        let dir = self.data.join(folder);
        fs::create_dir_all(&dir).map_err(io("create", &dir))?;
        let mut old: Vec<PathBuf> = fs::read_dir(&dir).map_err(io("read", &dir))?.flatten().map(|e| e.path()).collect();
        old.sort();
        if old.last().and_then(|p| fs::read(p).ok()).as_deref() == Some(&current[..]) {
            return Ok(());
        }
        util::write_atomic(&dir.join(format!("{:012}-{}.{ext}", util::now(), unique_id())), &current)?;
        // The very first one is the untouched file; it always stays.
        for extra in old.iter().skip(1).take((old.len() + 1).saturating_sub(BACKUPS)) {
            let _ = fs::remove_file(extra);
        }
        Ok(())
    }

    pub fn read_gameinfo(&self) -> Result<String> {
        util::read_text(&steam::gameinfo_path(self.game()?))
    }

    pub fn write_gameinfo(&self, text: &str) -> Result<()> {
        self.check_closed()?;
        gameinfo::validate(text)?;
        self.backup_gameinfo()?;
        util::write_atomic(&steam::gameinfo_path(self.game()?), text.as_bytes())
    }

    /// Adds the line that makes the game load our mods if it's missing. With
    /// our own folder in use, other managers' lines come out.
    pub fn ensure_mods_line(&mut self) -> Result<bool> {
        let text = self.read_gameinfo()?;
        let base = if self.state.own_folder {
            gameinfo::strip_mounts(&text, gameinfo::OWN)?
        } else if gameinfo::has_mount(&text, gameinfo::OWN) {
            gameinfo::strip_ours(&text)
        } else {
            text.clone()
        };
        let new = gameinfo::add_mount(&base, self.mount())?.unwrap_or(base);
        if new == text {
            return Ok(false);
        }
        self.write_gameinfo(&new)?;
        Ok(true)
    }

    /// Run at startup and before Play: repairs what a game update undid.
    /// Returns a line to show when something needs the player's attention.
    pub fn check_game(&mut self) -> Result<Option<String>> {
        if self.state.game.is_none() || self.game_running() {
            return Ok(None);
        }
        let mut note = None;
        if self.state.config_on.is_some() && !self.config_in_place(&self.read_gameinfo()?) {
            self.state.config_on = None;
            note = Some("gameinfo.gi was replaced by an update or repair, so your config is off".to_string());
        }
        if self.state.dirty || self.state.own_folder || self.profile().mods.iter().any(|e| e.on) || !self.state.deployed.is_empty() {
            self.apply()?;
        }
        self.save()?;
        Ok(note)
    }

    /// The same while the window is open, but without getting in the way when
    /// another manager is being used beside this one.
    pub fn watch_game(&mut self) -> Result<Option<String>> {
        if self.state.own_folder && !self.foreign_mounts().is_empty() {
            return Ok(None);
        }
        self.check_game()
    }

    /// Takes mod files put there by hand or by another manager into the library.
    pub fn take_over(&mut self) -> Result<Taken> {
        let (files, managed) = (self.foreign(), self.managed());
        self.adopt(files, managed, None)
    }

    /// With `managed`, files are only copied and our own folder takes their
    /// place. Otherwise they are moved, and a backup is kept. Without a name,
    /// each is called what it seems to be.
    pub fn adopt(&mut self, files: Vec<PathBuf>, managed: bool, name: Option<&str>) -> Result<Taken> {
        self.check_closed()?;
        let mut taken = Taken::default();
        let groups = group_paks(files);
        let backup = self.data.join("moved").join(unique_id());
        for (i, ((_, base), group)) in groups.into_iter().enumerate() {
            let mut take = || -> Result<()> {
                let main = group.iter().find(|f| split_vpk_name(&name_of(f)).1.is_none()).ok_or("its main file is missing")?;
                let copy = self.find_copy(main)?;
                let fresh = copy.is_none();
                let id = match copy {
                    Some(id) => id,
                    None => {
                        let named: Vec<_> = group.iter().map(|f| (f.clone(), name_of(f))).collect();
                        let staged = stage_files(&self.data, &base, &named)?;
                        taken.mods += 1;
                        let inside = self.entries_of(main);
                        let known = self.state.known.get(&print(&inside)).cloned();
                        let paths: Vec<String> = inside.iter().map(|f| f.0.clone()).collect();
                        let label = match name.map(str::trim).filter(|n| !n.is_empty()) {
                            Some(n) => n.to_string(),
                            None => match &known {
                                Some(k) => k.name.clone(),
                                None => format!("{} ({base})", heroes::describe(&paths)),
                            },
                        };
                        let id = self.add(staged, Some(label), None, known.as_ref().and_then(|k| k.gb.clone()), false)?;
                        if let (Some(m), Some(k)) = (self.state.mods.get_mut(&id), known) {
                            m.about = k.about;
                        }
                        id
                    }
                };
                if !managed {
                    let safe = backup.join(i.to_string());
                    fs::create_dir_all(&safe).map_err(io("create", &safe))?;
                    for f in &group {
                        util::place(f, &safe.join(name_of(f)))?;
                    }
                    if let Err(e) = group.iter().try_for_each(|f| util::remove(f).map_err(io("move", f))) {
                        // All or nothing, or it would be there twice.
                        for f in group.iter().filter(|f| !f.exists()) {
                            let _ = util::place(&safe.join(name_of(f)), f);
                        }
                        if fresh {
                            let _ = self.delete(&id);
                            taken.mods -= 1;
                        }
                        return Err(e);
                    }
                }
                // Turned on directly: these were already loading together.
                if let Some(e) = self.profile_mut().mods.iter_mut().find(|e| e.id == id) {
                    e.on = true;
                }
                Ok(())
            };
            if let Err(e) = take() {
                taken.skipped.push(format!("{base}: {e}"));
            }
        }
        self.attempt(|c| {
            c.state.own_folder |= managed;
            c.apply()
        })?;
        Ok(taken)
    }

    /// The library mod holding exactly this file.
    fn find_copy(&self, file: &Path) -> Result<Option<String>> {
        let size = fs::metadata(file).map_err(io("read", file))?.len();
        let mut sum = None;
        for (id, m) in &self.state.mods {
            for u in &m.units {
                let p = self.unit_path(id, m, &u.file);
                if fs::metadata(&p).is_ok_and(|x| x.len() == size) {
                    if sum.is_none() {
                        sum = Some(util::file_md5(file)?);
                    }
                    if util::file_md5(&p).ok() == sum {
                        return Ok(Some(id.clone()));
                    }
                }
            }
        }
        Ok(None)
    }
}

#[derive(Default, Debug)]
pub struct Taken {
    pub mods: usize,
    pub skipped: Vec<String>,
}

/// A short fingerprint of what a VPK holds.
fn print(inside: &[(String, u32)]) -> String {
    hash(&inside.iter().map(|(path, crc)| format!("{path} {crc:08x}\n")).collect::<String>())
}

/// Each main file with its parts, by folder and pak name.
fn group_paks(files: Vec<PathBuf>) -> BTreeMap<(PathBuf, String), Vec<PathBuf>> {
    let mut groups: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
    for f in files.into_iter().filter(|f| f.is_file()) {
        let (base, _, _) = split_vpk_name(&name_of(&f));
        groups.entry((f.parent().unwrap_or(Path::new("")).to_path_buf(), base)).or_default().push(f);
    }
    groups
}

/// Is `name` in `dir` a file we put there and nobody has replaced?
fn owned(deployed: &[Deployed], dir: &Path, name: &str) -> bool {
    let Ok(m) = fs::metadata(dir.join(name)) else { return false };
    deployed.iter().any(|d| d.name.eq_ignore_ascii_case(name) && d.size == m.len())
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
