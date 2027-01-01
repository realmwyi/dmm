//! Everything saved in state.json.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    pub game: Option<PathBuf>,
    pub mods: BTreeMap<String, Mod>,
    pub profiles: Vec<Profile>,
    pub active: usize,
    /// Files this app owns in the game's addons folder.
    pub deployed: Vec<Deployed>,
    /// The folder `deployed` is about; differs after Steam moved the game.
    pub deployed_in: Option<PathBuf>,
    /// Set while the addons folder is being changed, so a crash is repaired.
    pub dirty: bool,
    /// Use our own folder and keep citadel/addons, full of another manager's
    /// files, from loading.
    pub own_folder: bool,
    pub configs: Vec<Config>,
    pub config_on: Option<String>,
    /// Hash of the gameinfo.gi written for the active config.
    pub config_hash: String,
    pub crosshairs: Vec<Crosshair>,
    /// The code of the crosshair DMM last gave the game.
    pub crosshair_on: String,
    pub offered_import: bool,
    /// Names of files that were in the game before, by fingerprint.
    pub known: BTreeMap<String, Known>,
    /// The player has said what to do about those files, or there were none.
    pub asked: bool,
    /// How versions before 1.3 noted the same, by reaching 3.
    #[serde(skip_serializing)]
    pub lookups: u8,
    pub settings: Settings,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// Download speed limit in KB per second; 0 is none.
    pub limit_kb: u32,
    /// Show two lines per mod.
    pub detailed: bool,
}

/// What a file in the game folder turned out to be.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Known {
    pub name: String,
    pub about: String,
    /// Only if a lookup found it; a name typed by hand has none.
    pub gb: Option<Source>,
}

/// Where a new mod goes.
#[derive(Clone, Default, Debug)]
pub struct Place {
    /// Position and name of a profile; the current one if unset.
    pub profile: Option<(usize, String)>,
    pub on: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Mod {
    pub name: String,
    /// A short description.
    pub about: String,
    /// Set only for hero skins.
    pub hero: Option<String>,
    pub gb: Option<Source>,
    /// Version folder inside store/<id>.
    pub dir: String,
    pub units: Vec<Unit>,
    pub previous: Option<Box<Version>>,
    /// Its id in Deadlock Mod Manager, so importing again adds no duplicates.
    pub from: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Version {
    pub dir: String,
    pub units: Vec<Unit>,
    pub gb: Option<Source>,
}

/// Where on GameBanana a mod came from.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Source {
    /// "Mod" or "Sound".
    pub kind: String,
    pub id: u64,
    pub file_id: u64,
    pub file_name: String,
    pub file_date: u64,
}

/// One VPK as the game sees it: a main file and any numbered parts.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Unit {
    pub file: String,
    /// (part number such as "000", file)
    pub parts: Vec<(String, String)>,
    pub label: String,
    pub on: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// In load order; earlier wins.
    pub mods: Vec<Entry>,
    /// What was on before "Turn all off".
    pub resting: Vec<String>,
    /// Its id in Deadlock Mod Manager.
    pub from: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Entry {
    pub id: String,
    pub on: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Deployed {
    pub name: String,
    pub src: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Crosshair {
    pub id: String,
    pub name: String,
    /// The game's own share code for it.
    pub code: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Config {
    pub id: String,
    pub name: String,
    /// When the config itself was made, Unix seconds. 0 if unknown.
    pub made: u64,
}
