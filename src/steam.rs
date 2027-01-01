//! Finding Deadlock in Steam's libraries.
use std::path::{Path, PathBuf};

pub const APP_ID: u32 = 1_422_450;

/// Every `"key" "value"` pair in a Steam .vdf or .acf file.
fn pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let mut q = line.split('"');
            let (_, key, _, value) = (q.next()?, q.next()?, q.next()?, q.next()?);
            Some((key.to_ascii_lowercase(), value.replace("\\\\", "\\")))
        })
        .collect()
}

pub fn gameinfo_path(game: &Path) -> PathBuf {
    game.join("game").join("citadel").join("gameinfo.gi")
}

pub fn is_game_dir(dir: &Path) -> bool {
    gameinfo_path(dir).is_file()
}

/// Accepts the Deadlock folder or any folder just above or below it.
pub fn resolve_game_dir(chosen: &Path) -> Option<PathBuf> {
    let below = ["", "Deadlock", "common/Deadlock", "steamapps/common/Deadlock"];
    below
        .iter()
        .map(|b| if b.is_empty() { chosen.to_path_buf() } else { chosen.join(b) })
        .chain(chosen.ancestors().skip(1).take(3).map(Path::to_path_buf))
        .find(|d| is_game_dir(d))
}

/// Looks through the Steam install and all its library folders.
pub fn find_game(steam: &Path) -> Option<PathBuf> {
    let mut libraries = vec![steam.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")) {
        libraries.extend(pairs(&text).into_iter().filter(|p| p.0 == "path").map(|p| PathBuf::from(p.1)));
    }
    libraries.iter().find_map(|lib| {
        let apps = lib.join("steamapps");
        let manifest = std::fs::read_to_string(apps.join(format!("appmanifest_{APP_ID}.acf"))).ok();
        let dir = manifest
            .and_then(|m| pairs(&m).into_iter().find(|p| p.0 == "installdir").map(|p| p.1))
            .unwrap_or_else(|| "Deadlock".into());
        let game = apps.join("common").join(dir);
        is_game_dir(&game).then_some(game)
    })
}

