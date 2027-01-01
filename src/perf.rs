//! Performance configs: whole gameinfo.gi files, one active at a time.
use crate::archive::{self, Want};
use crate::core::{unique_id, Core};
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
                let text = util::read_text(&f.file)?;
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

    fn original(&self) -> Result<String> {
        util::read_text(&self.data.join("original.gi")).map_err(|_| "Your original gameinfo.gi copy is missing; verify game files in Steam".into())
    }

    /// The player's gameinfo.gi without any config of ours.
    fn stock(&self) -> Result<String> {
        if self.config_in_place(&self.read_gameinfo()?) {
            return self.original();
        }
        Ok(gameinfo::strip_ours(&self.read_gameinfo()?))
    }

    /// Whether the game's file still holds the config we put there, even if
    /// something else in it was edited since.
    pub fn config_in_place(&self, current: &str) -> bool {
        let Some(id) = &self.state.config_on else { return false };
        let (now, whole) = (config_hash(current), crate::core::hash(current));
        if self.state.config_hash.split(' ').any(|h| h == now || h == whole) {
            return true;
        }
        let (Ok(config), Ok(original)) = (util::read_text(&self.config_path(id)), self.original()) else { return false };
        gameinfo::version(current) == gameinfo::version(&original) && matches!(gameinfo::overlay(current, &config), Ok(None))
    }

    pub fn use_config(&mut self, id: &str) -> Result<()> {
        self.check_closed()?;
        let config = util::read_text(&self.config_path(id))?;
        let current = self.read_gameinfo()?;
        if !self.config_in_place(&current) {
            self.state.config_on = None;
            util::write_atomic(&self.data.join("original.gi"), gameinfo::strip_ours(&current).as_bytes())?;
        }
        // Settings go on top of the game's own file, and the search paths in
        // use stay, so an old config can't bring back an old game file.
        let new = gameinfo::apply_config(&self.original()?, &config)?;
        let new = gameinfo::with_search_paths_of(&new, &current)?;
        let new = gameinfo::add_mount(&new, self.mount())?.unwrap_or(new);
        // Noted first, with the config being replaced, so a power cut can't make
        // a tuned file look like the original.
        let before = (self.state.config_on.clone(), self.state.config_hash.clone());
        let hash = config_hash(&new);
        self.state.config_hash = if before.0.is_some() { format!("{hash} {}", config_hash(&current)) } else { hash.clone() };
        self.state.config_on = Some(id.to_string());
        if let Err(e) = self.save().and_then(|_| self.write_gameinfo(&new)) {
            (self.state.config_on, self.state.config_hash) = before;
            let _ = self.save();
            return Err(e);
        }
        self.state.config_hash = hash;
        self.save()
    }

    pub fn restore_config(&mut self) -> Result<()> {
        self.check_closed()?;
        let current = self.read_gameinfo()?;
        // If the game has replaced the file meanwhile, it's already original.
        if self.config_in_place(&current) {
            let mut text = gameinfo::with_search_paths_of(&self.original()?, &current)?;
            if !self.state.own_folder && !self.profile().mods.iter().any(|e| e.on) {
                text = gameinfo::strip_ours(&text);
            }
            self.write_gameinfo(&text)?;
        }
        self.state.config_on = None;
        self.save()
    }

    /// Whether what the game would have without our config is custom too, made
    /// before this app was used.
    pub fn custom_base(&self) -> bool {
        self.stock().is_ok_and(|t| gameinfo::is_custom(&t))
    }

    /// Keeps the config that is already in the game under a name.
    pub fn adopt_config(&mut self, name: &str) -> Result<()> {
        self.check_closed()?;
        let current = self.read_gameinfo()?;
        let plain = gameinfo::strip_ours(&current);
        let dir = self.data.join("configs");
        fs::create_dir_all(&dir).map_err(io("create", &dir))?;
        let id = unique_id();
        util::write_atomic(&self.config_path(&id), plain.as_bytes())?;
        util::write_atomic(&self.data.join("original.gi"), plain.as_bytes())?;
        let name = if name.trim().is_empty() { "My config" } else { name.trim() };
        self.state.configs.push(Config { id: id.clone(), name: name.chars().take(80).collect(), made: 0 });
        self.state.config_on = Some(id);
        self.state.config_hash = config_hash(&current);
        self.save()
    }

    pub fn rename_config(&mut self, id: &str, name: &str) -> Result<()> {
        if let Some(c) = self.state.configs.iter_mut().find(|c| c.id == id).filter(|_| !name.trim().is_empty()) {
            c.name = name.trim().chars().take(80).collect();
        }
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

    /// Whether the game has engine settings this config doesn't know.
    pub fn outdated(&self, c: &Config) -> bool {
        let (Ok(config), Ok(stock)) = (util::read_text(&self.config_path(&c.id)), self.stock()) else { return false };
        !gameinfo::missing_keys(&config, &stock).is_empty()
    }
}

pub fn config_hash(text: &str) -> String {
    crate::core::hash(&gameinfo::without_search_paths(text))
}
