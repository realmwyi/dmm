//! Hero names and the internal folder names their models use.
pub const HEROES: &[(&str, &[&str])] = &[
    ("Abrams", &["abrams", "atlas", "atlas_detective", "atlas_detective_v2"]),
    ("Apollo", &["apollo", "fencer"]),
    ("Baba", &["baba"]),
    ("Bebop", &["bebop"]),
    ("Billy", &["billy", "punkgoat"]),
    ("Calico", &["calico", "cadence", "nano"]),
    ("Celeste", &["celeste", "unicorn"]),
    ("Deadman Danny", &["deadmandanny", "deadpack"]),
    ("Doorman", &["doorman", "doorman_v2"]),
    ("Drifter", &["drifter"]),
    ("Dynamo", &["dynamo", "prof_dynamo"]),
    ("Graves", &["graves", "necro"]),
    ("Grey Talon", &["greytalon", "archer", "archer_v2"]),
    ("Haze", &["haze", "haze_v2"]),
    ("Holliday", &["holliday", "astro"]),
    ("Infernus", &["infernus", "inferno", "inferno_v4"]),
    ("Ivy", &["ivy", "tengu"]),
    ("Kelvin", &["kelvin", "kelvin_explorer", "kelvin_v2"]),
    ("Lady Geist", &["ladygeist", "geist", "ghost"]),
    ("Lash", &["lash", "lash_v2"]),
    ("McGinnis", &["mcginnis", "engineer"]),
    ("Mina", &["mina", "vampirebat"]),
    ("Mirage", &["mirage", "mirage_v2"]),
    ("Mo & Krill", &["mokrill", "digger", "mo_krill"]),
    ("Nurse Harrow", &["nurseharrow"]),
    ("Paige", &["paige", "bookworm"]),
    ("Paradox", &["paradox", "chrono"]),
    ("Pocket", &["pocket", "synth"]),
    ("Rat King", &["ratking"]),
    ("Rem", &["rem", "familiar"]),
    ("Seven", &["seven", "gigawatt", "gigawatt_prisoner"]),
    ("Shiv", &["shiv"]),
    ("Silver", &["silver", "werewolf"]),
    ("Sinclair", &["sinclair", "magician"]),
    ("Solomon", &["solomon"]),
    ("Venator", &["venator", "priest"]),
    ("Victor", &["victor", "frank"]),
    ("Vindicta", &["vindicta", "hornet", "hornet_v3"]),
    ("Violet", &["violet"]),
    ("Viscous", &["viscous"]),
    ("Vyper", &["vyper", "viper", "kali"]),
    ("Warden", &["warden"]),
    ("Wraith", &["wraith", "wraith_magician", "wraith_puppeteer"]),
    ("Yamato", &["yamato", "yamato_v2"]),
];

/// The hero named `s`, however it is spaced or capitalised.
pub fn normalize(s: &str) -> Option<&'static str> {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let k = key(s);
    HEROES.iter().find(|(name, alias)| key(name) == k || alias.iter().any(|a| key(a) == k)).map(|h| h.0)
}

/// Which hero's model a VPK replaces, judged by its file paths.
pub fn from_paths(paths: &[String]) -> Option<&'static str> {
    let mut hits: Vec<(&'static str, usize)> = Vec::new();
    for p in paths {
        let mut parts = p.split('/');
        if parts.next() != Some("models") {
            continue;
        }
        if !matches!(parts.next(), Some("heroes" | "heroes_staging" | "heroes_wip")) {
            continue;
        }
        let Some(folder) = parts.next() else { continue };
        let Some(hero) = HEROES.iter().find(|(_, a)| a.contains(&folder)).map(|h| h.0) else { continue };
        match hits.iter_mut().find(|h| h.0 == hero) {
            Some(h) => h.1 += 1,
            None => hits.push((hero, 1)),
        }
    }
    // A pack touching many heroes belongs to none of them.
    match hits.len() {
        1 => Some(hits[0].0),
        _ => None,
    }
}

/// What a VPK seems to be, judged by the files it replaces.
pub fn describe(paths: &[String]) -> String {
    if let Some(hero) = from_paths(paths) {
        return format!("{hero} skin");
    }
    const KINDS: &[(&str, &str)] = &[("sounds", "Sounds"), ("soundevents", "Sounds"), ("panorama", "HUD or icons"), ("models", "Models"), ("particles", "Effects"), ("materials", "Textures"), ("maps", "Map"), ("resource", "Text"), ("scripts", "Game data")];
    let mut best = ("Mod", 0);
    for (dir, kind) in KINDS {
        let n = paths.iter().filter(|p| p.split('/').next() == Some(dir)).count();
        if n > best.1 {
            best = (kind, n);
        }
    }
    best.0.into()
}
