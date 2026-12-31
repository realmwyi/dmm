//! Performance configs: whole gameinfo.gi files, one active at a time.
use crate::archive::{self, Want};
use crate::core::{hash, unique_id, Core};
use crate::model::Config;
use crate::util::{self, io};
use crate::{gameinfo, Result};
use std::fs;
use std::path::{Path, PathBuf};

impl Core {
    fn config_path(&self, id: &str) -> PathBuf {
        self.data.join("configs").join(format!("{}.gi", util::safe_name(id)))
    }

    /// Takes a gameinfo.gi, or an archive holding one. Nothing else is kept.
    pub fn add_config(&mut self, source: &Path, name: &str, made: u64) -> Result<String> {
        self.check_closed()?;
        let staging = self.data.join("staging").join(unique_id());
        let result = (|| {
            let files = archive::extract(source, &staging, Want::GameInfo)?;
            let dir = self.data.join("configs");
            fs::create_dir_all(&dir).map_err(io("create", &dir))?;
            let mut first = None;
            for (n, f) in files.iter().enumerate() {
                let text = fs::read_to_string(&f.file).map_err(io("read", &f.file))?;
                gameinfo::validate(&text)?;
                let id = unique_id();
                util::write_atomic(&self.config_path(&id), text.as_bytes())?;
                // Archives often hold several presets; name each by its folder.
                let folder = f.inner.rsplit_once('/').map(|p| p.0.rsplit('/').next().unwrap_or(p.0));
                let label = match folder {
                    Some(folder) if files.len() > 1 => format!("{name} - {folder}"),
                    _ if n > 0 => format!("{name} {}", n + 1),
                    _ => name.to_string(),
                };
                self.state.configs.push(Config { id: id.clone(), name: label, made });
                first.get_or_insert(id);
            }
            self.save()?;
            first.ok_or_else(|| "No gameinfo.gi found".into())
        })();
        let _ = fs::remove_dir_all(&staging);
        result
    }

    /// The player's gameinfo.gi from before any config.
    fn stock(&self) -> Result<String> {
        if self.state.config_on.is_some() {
            if let Ok(t) = fs::read_to_string(self.data.join("original.gi")) {
                return Ok(t);
            }
        }
        Ok(gameinfo::strip_ours(&self.read_gameinfo()?))
    }

    pub fn use_config(&mut self, id: &str) -> Result<()> {
        self.check_closed()?;
        let path = self.config_path(id);
        let config = fs::read_to_string(&path).map_err(io("read", &path))?;
        let current = self.read_gameinfo()?;
        let replacing = self.state.config_on.is_some() && self.state.config_hash == hash(&current);
        if !replacing {
            self.state.config_on = None;
            util::write_atomic(&self.data.join("original.gi"), gameinfo::strip_ours(&current).as_bytes())?;
        }
        let stock = fs::read_to_string(self.data.join("original.gi")).map_err(|_| "Your original gameinfo.gi copy is missing")?;
        // Keep the game's own search paths: a config only changes settings.
        let mut new = gameinfo::with_search_paths_of(&gameinfo::strip_ours(&config), &stock)?;
        if let Some(with) = gameinfo::add_mods_line(&new)? {
            new = with;
        }
        self.write_gameinfo(&new)?;
        self.state.config_on = Some(id.to_string());
        self.state.config_hash = hash(&new);
        self.save()
    }

    pub fn restore_config(&mut self) -> Result<()> {
        self.check_closed()?;
        if self.state.config_on.is_none() {
            return Ok(());
        }
        let mut text = fs::read_to_string(self.data.join("original.gi")).map_err(|_| "Your original gameinfo.gi copy is missing; verify game files in Steam")?;
        if self.profile().mods.iter().any(|e| e.on) {
            if let Some(with) = gameinfo::add_mods_line(&text)? {
                text = with;
            }
        }
        self.write_gameinfo(&text)?;
        self.state.config_on = None;
        self.save()
    }

    pub fn delete_config(&mut self, id: &str) -> Result<()> {
        self.check_closed()?;
        if self.state.config_on.as_deref() == Some(id) {
            self.restore_config()?;
        }
        self.state.configs.retain(|c| c.id != id);
        let _ = fs::remove_file(self.config_path(id));
        self.save()
    }

    /// Whether the game has moved on since the config was made.
    pub fn outdated(&self, c: &Config) -> bool {
        let Ok(game) = self.game() else { return false };
        let game_updated = fs::metadata(game.join("game/citadel/steam.inf"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        if c.made != 0 && c.made < game_updated {
            return true;
        }
        let (Ok(config), Ok(stock)) = (fs::read_to_string(self.config_path(&c.id)), self.stock()) else { return false };
        !gameinfo::missing_keys(&config, &stock).is_empty()
    }
}
