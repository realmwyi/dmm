//! What the buttons do.
use super::{act, img, net, sys, window_text, Act, App, Detail, Menu, Reporter, Tab};
use dmm::core::{stage, Core, Staged};
use dmm::gamebanana as gb;
use dmm::model::Source;
use dmm::{heroes, import, share, steam};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW;

const MAX_DOWNLOAD: u64 = 4 << 30;

/// Downloads a mod file, checks it and returns it ready to add.
fn download(data: &Path, url: &str, name: &str, md5: &str, report: &Reporter) -> Result<PathBuf, String> {
    let dir = data.join("downloads").join(dmm::core::unique_id());
    std::fs::create_dir_all(&dir).map_err(|_| "Couldn't create the download folder")?;
    let path = dir.join(dmm::util::safe_name(name));
    let attempt = || {
        let mut file = std::fs::File::create(&path).map_err(|_| "Couldn't save the download")?;
        let mut shown = 0;
        net::fetch(url, &mut file, MAX_DOWNLOAD, &mut |done, total| {
            let mb = done >> 20;
            if mb != shown {
                shown = mb;
                let of = if total > 0 { format!(" of {}", total >> 20) } else { String::new() };
                report.status(format!("Downloading {mb}{of} MB"));
            }
        })?;
        drop(file);
        if !md5.is_empty() && dmm::util::file_md5(&path)? != md5 {
            return Err("The download was corrupted; try again".to_string());
        }
        Ok(())
    };
    // GameBanana picks a mirror each time, so a second try often gets a better one.
    let result = attempt().or_else(|_| attempt());
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(path)
}

fn source(kind: &str, id: u64, f: &gb::File) -> Source {
    Source { kind: kind.into(), id, file_id: f.id, file_name: f.name.clone(), file_date: f.date }
}

/// Downloads and unpacks one GameBanana file.
fn fetch_mod(data: &Path, f: &gb::File, report: &Reporter) -> Result<Staged, String> {
    let path = download(data, &f.url, &f.name, &f.md5, report)?;
    report.status("Unpacking".into());
    let staged = stage(data, &path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
    staged
}

/// The hero a store mod is a skin for.
fn skin_of(item: &gb::Item, staged: &Staged) -> Option<&'static str> {
    if item.kind != "Mod" || (!item.root.is_empty() && item.root != "Skins") {
        return None;
    }
    heroes::normalize(&item.category).or(staged.hero)
}

fn file_label(f: &gb::File) -> String {
    let note = if f.note.is_empty() { String::new() } else { format!(" · {}", f.note) };
    let name: String = format!("{}{note}", f.name).chars().take(60).collect();
    format!("{name} ({} MB)", (f.size >> 20).max(1))
}

fn newest(files: &[gb::File]) -> u64 {
    files.iter().map(|f| f.date).max().unwrap_or(0)
}

impl App {
    pub fn start(&mut self) {
        // Leftovers of an interrupted run, listed before anything new starts.
        let junk = self.core.leftovers();
        self.job(move |_| junk.iter().for_each(|p| drop(std::fs::remove_dir_all(p))), |_, _| {});
        let roots: Vec<PathBuf> = ["DMM_APPDATA", "LOCALAPPDATA", "APPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
        self.change(
            move |c| {
                if c.game().is_err() {
                    if let Some(game) = sys::steam_roots().iter().find_map(|r| steam::find_game(r)) {
                        c.set_game(&game)?;
                    }
                }
                let dirs = import::find(&roots);
                let offer = c.game().is_ok() && !dirs.is_empty() && !c.state.offered_import && c.state.mods.is_empty();
                if offer {
                    c.state.offered_import = true;
                    c.save()?;
                }
                Ok((dirs, offer))
            },
            |a, r| {
                match r {
                    Ok((dirs, offer)) => {
                        a.dmm_dirs = dirs;
                        if a.core.game().is_err() {
                            a.confirm("Deadlock wasn't found. Choose its folder?", "Choose", |a| a.choose_game());
                        } else if offer {
                            a.confirm("Import your Deadlock Mod Manager library?", "Import", |a| a.import_dmm());
                        }
                    }
                    Err(e) => a.alert(&e),
                }
                // Files dropped onto the .exe or opened with it.
                for f in std::env::args_os().skip(1).map(PathBuf::from).filter(|f| f.is_file()) {
                    a.open_file(f);
                }
            },
        );
        self.check_game(|c| c.check_game());
    }

    pub fn gameinfo_stamp(&self) -> Option<std::time::SystemTime> {
        let game = self.core.game().ok()?;
        std::fs::metadata(steam::gameinfo_path(game)).ok()?.modified().ok()
    }

    fn check_game(&mut self, check: impl FnOnce(&mut Core) -> dmm::Result<Option<String>> + Send + 'static) {
        self.change(check, |a, r| match r {
            Ok(Some(note)) => a.alert(&note),
            Ok(None) => {}
            // Shown quietly: it retries on the next focus and before Play.
            Err(e) => a.status = e,
        });
    }

    pub fn watch_game(&mut self) {
        self.check_game(|c| c.watch_game());
    }

    pub fn play(&mut self) {
        self.change(
            |c| {
                if c.game_running() {
                    return Err("Deadlock is already running".into());
                }
                c.game()?;
                c.check_game()
            },
            |a, r| match r {
                Ok(None) => a.launch(),
                Ok(Some(note)) => a.confirm(&format!("{note}. Play anyway?"), "Play", |a| a.launch()),
                Err(e) => a.alert(&e),
            },
        );
    }

    fn launch(&mut self) {
        if sys::open(format!("steam://rungameid/{}", steam::APP_ID)) {
            self.status = "Starting Deadlock".into();
        } else {
            self.alert("Couldn't start Steam. Is it installed?");
        }
    }

    pub fn choose_game(&mut self) {
        let hwnd = self.hwnd as isize;
        self.later(move || {
            if let Some(dir) = sys::pick_folder(hwnd as _, "Deadlock folder") {
                super::with(|a| {
                    a.edit(move |c| c.set_game(&dir));
                    a.check_game(|c| c.check_game());
                });
            }
        });
    }

    pub fn import_dmm(&mut self) {
        let dirs = self.dmm_dirs.clone();
        self.change(
            move |c| c.bring_over(&dirs),
            |a, r| match r {
                Ok(r) => {
                    let mut text = if r.mods + r.profiles == 0 { "Nothing new to import".to_string() } else { format!("Imported mods: {}, profiles: {}", r.mods, r.profiles) };
                    if !r.skipped.is_empty() {
                        text.push_str(&format!("\nSkipped:\n{}", r.skipped.iter().take(8).cloned().collect::<Vec<_>>().join("\n")));
                    }
                    a.alert(&text);
                }
                Err(e) => a.alert(&e),
            },
        );
    }

    pub fn take_over(&mut self) {
        let managed = self.core.managed();
        let text = if managed { "Copy these mods into the library and load them from here? The other manager's files stay as they are." } else { "Move these mods into the library? A backup is kept." };
        self.confirm(text, if managed { "Copy" } else { "Move" }, move |a| {
            if managed && !a.dmm_dirs.is_empty() && !a.core.state.mods.values().any(|m| !m.from.is_empty()) {
                return a.import_dmm();
            }
            a.change(|c| c.take_over(), |a, r| match r {
                Ok(t) if !t.skipped.is_empty() => a.alert(&format!("Couldn't add:\n{}", t.skipped.iter().take(8).cloned().collect::<Vec<_>>().join("\n"))),
                Ok(_) => {}
                Err(e) => a.alert(&e),
            });
        });
    }

    // ---- adding files ----

    pub fn open_file(&mut self, path: PathBuf) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if ext == "dmmprofile" {
            match std::fs::read_to_string(&path) {
                Ok(code) => self.import_code(code),
                Err(_) => self.alert("Couldn't read that profile file"),
            }
        } else if ext == "gi" || self.tab == Tab::Perf {
            let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let made = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            let name = if name.eq_ignore_ascii_case("gameinfo") { "Config".to_string() } else { name };
            self.open_tab(Tab::Perf);
            self.edit(move |c| c.add_config(&path, &name, made).map(|_| ()));
        } else {
            if let Err(e) = self.core.check_closed() {
                return self.alert(&e);
            }
            let data = self.core.data.clone();
            self.task("Unpacking", move |_| stage(&data, &path), |a, staged| match staged {
                Ok(staged) => a.add_staged(staged, None, None, None, None),
                Err(e) => a.alert(&e),
            });
        }
    }

    /// Adds an unpacked mod, turns it on and shows it.
    fn add_staged(&mut self, staged: Staged, name: Option<String>, hero: Option<String>, source: Option<Source>, pending: Option<String>) {
        let pick = staged.units.iter().any(|u| !u.on);
        let local = source.is_none();
        self.change(
            move |c| c.add(staged, name, hero, source, true),
            move |a, r| {
                if let Some(p) = pending {
                    a.pending.remove(&p);
                }
                match r {
                    Ok(id) => {
                        a.status = format!("Installed {}", a.core.state.mods.get(&id).map_or("", |m| &m.name));
                        if local {
                            a.open_tab(Tab::Mods);
                        }
                        if pick {
                            a.files_menu(&id);
                        }
                    }
                    Err(e) => a.alert(&e),
                }
            },
        );
    }

    pub fn add_files(&mut self) {
        let hwnd = self.hwnd as isize;
        let filter = if self.tab == Tab::Perf { "Configs\0*.gi;*.zip;*.7z;*.rar\0" } else { "Mods\0*.vpk;*.zip;*.7z;*.rar\0" };
        self.later(move || {
            let files = sys::pick_files(hwnd as _, filter);
            super::with(|a| files.into_iter().for_each(|f| a.open_file(f)));
        });
    }

    // ---- library rows ----

    fn open_menu(&mut self, items: Vec<(String, bool, Act)>) {
        self.menu = Some(Menu { x: self.mouse.0, y: self.mouse.1, items });
        self.redraw();
    }

    pub fn row_menu(&mut self, id: &str) {
        let Some(m) = self.core.state.mods.get(id) else { return };
        let mut items: Vec<(String, bool, Act)> = Vec::new();
        let mut add = |label: &str, f: Act| items.push((label.to_string(), false, f));
        let i = id.to_string();
        add("Rename", act(move |a| {
            let name = a.core.state.mods.get(&i).map(|m| m.name.clone()).unwrap_or_default();
            let i = i.clone();
            a.ask("Rename mod", &name, "Rename", move |a, name| {
                let i = i.clone();
                a.edit(move |c| c.rename(&i, &name));
            });
        }));
        for (label, to) in [("Move to top", 0), ("Move to bottom", usize::MAX)] {
            let i = id.to_string();
            add(label, act(move |a| {
                let i = i.clone();
                a.edit(move |c| c.reorder(&i, to));
            }));
        }
        let i = id.to_string();
        add("Set hero", act(move |a| a.hero_menu(&i)));
        if m.units.len() > 1 {
            let i = id.to_string();
            add("Files", act(move |a| a.files_menu(&i)));
        }
        if let Some(g) = &m.gb {
            let url = gb::page_url(&g.kind, g.id);
            add("Open on GameBanana", act(move |_| {
                sys::open(&url);
            }));
        }
        if m.gb.is_some() {
            let i = id.to_string();
            add("Change file", act(move |a| a.change_file(&i)));
        }
        if m.previous.is_some() {
            let i = id.to_string();
            add("Roll back", act(move |a| {
                let i = i.clone();
                a.updates.remove(&i);
                a.edit(move |c| c.rollback(&i));
            }));
        }
        let (i, name) = (id.to_string(), m.name.clone());
        add("Delete", act(move |a| {
            let i = i.clone();
            a.confirm(&format!("Delete \"{name}\"?"), "Delete", move |a| {
                let i = i.clone();
                a.edit(move |c| c.delete(&i));
            });
        }));
        self.open_menu(items);
    }

    fn hero_menu(&mut self, id: &str) {
        let current = self.core.state.mods.get(id).and_then(|m| m.hero.clone());
        let items = std::iter::once(None)
            .chain(heroes::HEROES.iter().map(|h| Some(h.0.to_string())))
            .map(|h| {
                let (i, label, checked) = (id.to_string(), h.clone().unwrap_or_else(|| "Not a skin".into()), h == current);
                let f = act(move |a| {
                    let (i, h) = (i.clone(), h.clone());
                    a.edit(move |c| c.set_hero(&i, h));
                });
                (label, checked, f)
            })
            .collect();
        self.open_menu(items);
    }

    pub fn files_menu(&mut self, id: &str) {
        let Some(m) = self.core.state.mods.get(id) else { return };
        let items = m.units.iter().enumerate().map(|(n, u)| {
            let (i, on) = (id.to_string(), u.on);
            let f = act(move |a| {
                let i = i.clone();
                let at = a.mouse;
                let j = i.clone();
                a.change(move |c| c.set_unit(&j, n, !on), move |a, r| match r {
                    // Stays open, where it was, to pick more.
                    Ok(()) if a.menu.is_none() && a.tab == Tab::Mods => {
                        let now = std::mem::replace(&mut a.mouse, at);
                        a.files_menu(&i);
                        a.mouse = now;
                    }
                    Ok(()) => {}
                    Err(e) => a.alert(&e),
                });
            });
            (u.label.clone(), on, f)
        }).collect();
        self.open_menu(items);
    }

    // ---- profiles ----

    pub fn profile_menu(&mut self) {
        let mut items: Vec<(String, bool, Act)> = self.core.state.profiles.iter().enumerate().map(|(i, p)| {
            let f = act(move |a| {
                a.edit(move |c| c.switch_profile(i));
            });
            (p.name.clone(), i == self.core.state.active, f)
        }).collect();
        let mut add = |label: &str, f: Act| items.push((label.to_string(), false, f));
        add("New profile", act(|a| {
            a.ask("Profile name", "", "Create", |a, name| {
                a.edit(move |c| c.new_profile(&name));
            })
        }));
        add("Rename profile", act(|a| {
            let name = a.core.profile().name.clone();
            a.ask("Profile name", &name, "Rename", |a, name| {
                a.edit(move |c| c.rename_profile(&name));
            })
        }));
        add("Delete profile", act(|a| {
            let text = format!("Delete profile \"{}\"? Mods stay.", a.core.profile().name);
            a.confirm(&text, "Delete", |a| {
                a.edit(|c| c.delete_profile());
            })
        }));
        add("Copy code", act(|a| {
            let (code, left_out) = a.core.share_code();
            let mut text = if sys::set_clipboard(a.hwnd, &code) { "Profile code copied".to_string() } else { "Couldn't use the clipboard".to_string() };
            if !left_out.is_empty() {
                text.push_str(&format!(". Not included (added from files): {}", left_out.join(", ")));
            }
            a.alert(&text);
        }));
        add("Save to file", act(|a| {
            let (code, left_out) = a.core.share_code();
            let name = format!("{}.dmmprofile", dmm::util::safe_name(&a.core.profile().name));
            let hwnd = a.hwnd as isize;
            a.later(move || {
                if let Some(path) = sys::save_file(hwnd as _, &name, "Profile\0*.dmmprofile\0", "dmmprofile") {
                    let r = dmm::util::write_atomic(&path, code.as_bytes());
                    super::with(|a| {
                        if let Err(e) = r {
                            return a.alert(&e);
                        }
                        if !left_out.is_empty() {
                            a.alert(&format!("Not included (added from files): {}", left_out.join(", ")));
                        }
                    });
                }
            });
        }));
        add("Import code", act(|a| a.ask("Paste a profile code", "", "Import", |a, code| a.import_code(code))));
        add("Import file", act(|a| {
            let hwnd = a.hwnd as isize;
            a.later(move || {
                let files = sys::pick_files(hwnd as _, "Profile\0*.dmmprofile\0");
                super::with(|a| files.into_iter().for_each(|f| a.open_file(f)));
            });
        }));
        self.open_menu(items);
    }

    pub fn import_code(&mut self, code: String) {
        let shared = match share::decode(&code) {
            Ok(s) => s,
            Err(e) => return self.alert(&e),
        };
        let missing = shared.mods.iter().filter(|m| self.core.find_shared(m).is_none()).count();
        let text = format!("Add profile \"{}\"? Mods to download: {missing}", shared.name);
        let shared = std::rc::Rc::new(shared);
        self.confirm(&text, "Add", move |a| {
            if let Err(e) = a.core.check_closed() {
                return a.alert(&e);
            }
            // (kind, id, file id, on, already installed)
            let list: Vec<(&'static str, u64, u64, bool, Option<String>)> = shared.mods.iter().map(|m| (m.kind(), m.id, m.file_id, m.on != 0, a.core.find_shared(m))).collect();
            let (name, data, api) = (shared.name.clone(), a.core.data.clone(), a.api.clone());
            a.task(
                "Downloading profile",
                move |report| {
                    list.into_iter()
                        .map(|(kind, id, file_id, on, have)| {
                            if let Some(have) = have {
                                return (on, id, Ok((Some(have), None)));
                            }
                            let got = (|| {
                                let page = gb::parse_page(kind, &net::json(&gb::profile_url(&api, kind, id))?)?;
                                // An unknown file (0) means the page's first one.
                                let only = page.files.len() == 1 || file_id == 0;
                                let file = page.files.iter().find(|f| f.id == file_id).or_else(|| page.files.first().filter(|_| only)).ok_or("that file is no longer available")?.clone();
                                let staged = fetch_mod(&data, &file, report)?;
                                Ok::<_, String>((None, Some((staged, page.item, file))))
                            })();
                            (on, id, got)
                        })
                        .collect::<Vec<_>>()
                },
                move |a, results| a.change(
                    move |c| {
                        let mut mods = Vec::new();
                        let mut failed = Vec::new();
                        for (on, id, got) in results {
                            match got {
                                Ok((Some(have), _)) => mods.push((have, on)),
                                Ok((None, Some((mut staged, item, file)))) => {
                                    let hero = skin_of(&item, &staged).map(str::to_string);
                                    staged.hero = None;
                                    match c.add(staged, Some(item.name.clone()), hero, Some(source(&item.kind, item.id, &file)), false) {
                                        Ok(new) => mods.push((new, on)),
                                        Err(e) => failed.push(format!("{}: {e}", item.name)),
                                    }
                                }
                                Ok(_) => {}
                                Err(e) => failed.push(format!("Mod {id}: {e}")),
                            }
                        }
                        // Mods may have been deleted while the rest downloaded.
                        mods.retain(|(id, _)| c.state.mods.contains_key(id));
                        c.add_shared_profile(&name, &mods).map(|_| failed)
                    },
                    |a, r| {
                        a.open_tab(Tab::Mods);
                        match r {
                            Ok(failed) if !failed.is_empty() => a.alert(&format!("Some mods couldn't be added:\n{}", failed.iter().take(8).cloned().collect::<Vec<_>>().join("\n"))),
                            Ok(_) => {}
                            Err(e) => a.alert(&e),
                        }
                    },
                ),
            );
        });
    }

    // ---- store ----

    pub fn open_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.scroll = 0;
            self.menu = None;
            unsafe { SetWindowTextW(self.search, [0u16].as_ptr()) };
        }
        if tab == Tab::Browse && !self.browse.started {
            self.browse.started = true;
            self.load_categories();
            self.search_store();
        }
        self.redraw();
    }

    fn load_categories(&mut self) {
        let api = self.api.clone();
        self.job(
            move |_| {
                let roots = gb::parse_categories(&net::json(&gb::categories_url(&api, None))?);
                let heroes = match roots.iter().find(|c| c.name == "Skins") {
                    Some(s) => gb::parse_categories(&net::json(&gb::categories_url(&api, Some(s.id)))?),
                    None => Vec::new(),
                };
                Ok::<_, String>((roots, heroes))
            },
            |a, r| {
                if let Ok((roots, heroes)) = r {
                    a.browse.categories = roots;
                    a.browse.heroes = heroes;
                }
            },
        );
    }

    pub fn search_store(&mut self) {
        if self.tab != Tab::Browse {
            return;
        }
        self.browse.seq += 1;
        self.browse.items.clear();
        self.browse.page = 0;
        self.browse.detail = None;
        self.scroll = 0;
        self.load_page();
        // Categories may have failed while offline.
        if self.browse.categories.is_empty() && self.browse.seq > 1 {
            self.load_categories();
        }
    }

    pub fn load_page(&mut self) {
        let b = &mut self.browse;
        b.loading = true;
        b.error = None;
        let (page, seq) = (b.page + 1, b.seq);
        let category = b.hero.as_ref().or(b.category.as_ref()).map(|c| c.id);
        let mut query = window_text(self.search);
        if b.configs && query.trim().is_empty() {
            query = "config".into();
        }
        let url = gb::list_url(&self.api, b.kind, page, &query, category, b.sort);
        self.job(
            move |_| gb::parse_list(&net::json(&url)?),
            move |a, r| {
                if a.browse.seq != seq {
                    return;
                }
                a.browse.loading = false;
                match r {
                    Ok((items, more)) => {
                        a.load_thumbs(items.iter().filter(|i| !i.mature).filter_map(|i| i.thumb.clone()).collect());
                        a.browse.page = page;
                        a.browse.more = more;
                        a.browse.items.extend(items);
                    }
                    Err(e) => a.browse.error = Some(e),
                }
            },
        );
    }

    fn load_thumbs(&mut self, urls: Vec<String>) {
        if self.thumbs.len() > 300 {
            self.thumbs.clear();
        }
        let urls: Vec<String> = urls.into_iter().filter(|u| !self.thumbs.contains_key(u)).collect();
        if urls.is_empty() {
            return;
        }
        for u in &urls {
            self.thumbs.insert(u.clone(), None);
        }
        let (w, h) = (self.canvas.px(80) as usize, self.canvas.px(45) as usize);
        self.job(
            move |report| {
                for url in urls {
                    if let Some(image) = net::get(&url, 4 << 20).ok().and_then(|d| img::thumbnail(&d, w, h)) {
                        report.then(move |a| {
                            a.thumbs.insert(url, Some(image));
                        });
                    }
                }
            },
            |_, _| {},
        );
    }

    pub fn open_detail(&mut self, item: gb::Item) {
        let (kind, id, api) = (item.kind.clone(), item.id, self.api.clone());
        self.browse.detail = Some(Detail { item, page: None, posts: None, error: None });
        self.scroll = 0;
        let (k2, a2) = (kind.clone(), api.clone());
        self.job(
            move |_| gb::parse_page(&kind, &net::json(&gb::profile_url(&api, &kind, id))?),
            move |a, r| {
                if let Some(d) = a.browse.detail.as_mut().filter(|d| d.item.id == id) {
                    match r {
                        Ok(p) => d.page = Some(p),
                        Err(e) => d.error = Some(e),
                    }
                }
            },
        );
        self.job(
            move |_| net::json(&gb::posts_url(&a2, &k2, id, 1)).map(|v| gb::parse_posts(&v)),
            move |a, r| {
                if let Some(d) = a.browse.detail.as_mut().filter(|d| d.item.id == id) {
                    d.posts = Some(r.unwrap_or_default());
                }
            },
        );
    }

    pub fn category_menu(&mut self) {
        let pick = |kind: &'static str, c: Option<gb::Category>| {
            act(move |a: &mut App| {
                a.browse.kind = kind;
                a.browse.category = c.clone();
                a.browse.hero = None;
                a.search_store();
            })
        };
        let b = &self.browse;
        let mut items = vec![("All mods".to_string(), b.kind == "Mod" && b.category.is_none(), pick("Mod", None))];
        items.extend(b.categories.iter().map(|c| (c.name.clone(), b.category.as_ref().is_some_and(|x| x.id == c.id), pick("Mod", Some(c.clone())))));
        items.push(("Sounds".to_string(), b.kind == "Sound", pick("Sound", None)));
        self.open_menu(items);
    }

    pub fn hero_filter_menu(&mut self) {
        let pick = |c: Option<gb::Category>| {
            act(move |a: &mut App| {
                a.browse.kind = "Mod";
                a.browse.category = None;
                a.browse.hero = c.clone();
                a.search_store();
            })
        };
        let b = &self.browse;
        let mut items = vec![("All heroes".to_string(), b.hero.is_none(), pick(None))];
        items.extend(b.heroes.iter().map(|c| (c.name.clone(), b.hero.as_ref().is_some_and(|x| x.id == c.id), pick(Some(c.clone())))));
        self.open_menu(items);
    }

    pub fn sort_menu(&mut self) {
        let items = [gb::Sort::Popular, gb::Sort::Newest, gb::Sort::Updated].into_iter().map(|s| {
            let f = act(move |a: &mut App| {
                a.browse.sort = s;
                a.search_store();
            });
            (s.label().to_string(), s == self.browse.sort, f)
        }).collect();
        self.open_menu(items);
    }

    /// One click: fetch the file list, ask only if there's a choice.
    pub fn install(&mut self, kind: String, id: u64) {
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        let key = format!("{kind}/{id}");
        if !self.pending.insert(key.clone()) {
            return;
        }
        let api = self.api.clone();
        let configs = self.browse.configs;
        self.task(
            "Getting file list",
            move |_| gb::parse_page(&kind, &net::json(&gb::profile_url(&api, &kind, id))?),
            move |a, r| {
                a.pending.remove(&key);
                match r {
                    Err(e) => a.alert(&e),
                    Ok(page) if page.files.is_empty() => a.alert("This mod has no downloadable files"),
                    Ok(page) if page.files.len() == 1 => a.install_file(page.item, page.files[0].clone(), configs),
                    Ok(page) => {
                        // All of these were on offer, so none is an update.
                        let seen = newest(&page.files);
                        let items = page.files.iter().map(|f| {
                            let (item, mut file) = (page.item.clone(), f.clone());
                            if !configs {
                                file.date = seen;
                            }
                            (file_label(f), false, act(move |a| a.install_file(item.clone(), file.clone(), configs)))
                        }).collect();
                        a.open_menu(items);
                    }
                }
            },
        );
    }

    fn install_file(&mut self, item: gb::Item, file: gb::File, config: bool) {
        let key = format!("{}/{}", item.kind, item.id);
        if !self.pending.insert(key.clone()) {
            return;
        }
        let data = self.core.data.clone();
        let label = format!("Downloading {}", item.name);
        if config {
            self.task(
                &label,
                move |report| download(&data, &file.url, &file.name, &file.md5, report).map(|p| (p, file.date)),
                move |a, r| match r {
                    Ok((path, date)) => a.change(
                        move |c| {
                            let added = c.add_config(&path, &item.name, date);
                            if let Some(dir) = path.parent() {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                            added
                        },
                        move |a, r| {
                            a.pending.remove(&key);
                            match r {
                                Ok(_) => a.status = "Config added".into(),
                                Err(e) => a.alert(&e),
                            }
                        },
                    ),
                    Err(e) => {
                        a.pending.remove(&key);
                        a.alert(&e);
                    }
                },
            );
            return;
        }
        self.task(
            &label,
            move |report| fetch_mod(&data, &file, report).map(|s| (s, file)),
            move |a, r| match r {
                Ok((mut staged, file)) => {
                    let hero = skin_of(&item, &staged).map(str::to_string);
                    staged.hero = None;
                    let source = source(&item.kind, item.id, &file);
                    a.add_staged(staged, Some(item.name), hero, Some(source), Some(key));
                }
                Err(e) => {
                    a.pending.remove(&key);
                    a.alert(&e);
                }
            },
        );
    }

    pub fn installed(&self, kind: &str, id: u64) -> bool {
        self.core.state.mods.values().any(|m| m.gb.as_ref().is_some_and(|g| g.id == id && g.kind == kind))
    }

    // ---- updates ----

    pub fn check_updates(&mut self) {
        let list: Vec<(String, Source)> = self.core.state.mods.iter().filter_map(|(id, m)| Some((id.clone(), m.gb.clone()?))).collect();
        if list.is_empty() {
            return self.alert("No mods from GameBanana to check");
        }
        let api = self.api.clone();
        if !self.pending.insert("updates".into()) {
            return;
        }
        self.task(
            "Checking for updates",
            move |report| {
                let total = list.len();
                list.into_iter()
                    .enumerate()
                    .map(|(i, (id, g))| {
                        report.status(format!("Checking {} of {total}", i + 1));
                        let found = net::json(&gb::files_url(&api, &g.kind, g.id)).map(|v| match gb::pick_update(&g, &gb::parse_files(&v)) {
                            gb::Update::Current => Vec::new(),
                            gb::Update::Newer(f) => vec![f],
                            gb::Update::Ask(f) => f,
                        });
                        (id, found)
                    })
                    .collect::<Vec<_>>()
            },
            |a, results| {
                a.pending.remove("updates");
                let (mut found, mut failed) = (0, 0);
                for (id, r) in results {
                    match r {
                        Ok(files) if !files.is_empty() => {
                            found += 1;
                            a.updates.insert(id, files);
                        }
                        Ok(_) => {
                            a.updates.remove(&id);
                        }
                        Err(_) => failed += 1,
                    }
                }
                a.status = match (found, failed) {
                    (0, 0) => "Everything is up to date".into(),
                    (n, 0) => format!("Updates found: {n}"),
                    (n, f) => format!("Updates found: {n}. Couldn't check: {f}"),
                };
            },
        );
    }

    pub fn update_mod(&mut self, id: &str) {
        let Some(files) = self.updates.get(id).cloned() else { return };
        if files.len() == 1 {
            return self.apply_update(id.to_string(), files[0].clone(), "Updated");
        }
        // Unclear which file replaces the old one: ask.
        let mut items: Vec<(String, bool, Act)> = files.iter().map(|f| {
            let (id, file) = (id.to_string(), f.clone());
            (file_label(f), false, act(move |a| a.apply_update(id.clone(), file.clone(), "Updated")))
        }).collect();
        let (id, seen) = (id.to_string(), newest(&files));
        items.push(("Keep current".into(), false, act(move |a| {
            a.updates.remove(&id);
            let id = id.clone();
            a.edit(move |c| c.skip_update(&id, seen));
        })));
        self.open_menu(items);
    }

    fn apply_update(&mut self, id: String, file: gb::File, done: &'static str) {
        let Some(g) = self.core.state.mods.get(&id).and_then(|m| m.gb.clone()) else { return };
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        if !self.pending.insert(id.clone()) {
            return;
        }
        let data = self.core.data.clone();
        self.task(
            "Downloading",
            move |report| fetch_mod(&data, &file, report).map(|s| (s, file)),
            move |a, r| {
                let (staged, file) = match r {
                    Ok(v) => v,
                    Err(e) => {
                        a.pending.remove(&id);
                        return a.alert(&e);
                    }
                };
                let pick = staged.units.iter().any(|u| !u.on);
                let i = id.clone();
                a.change(
                    move |c| c.update(&i, staged, source(&g.kind, g.id, &file)),
                    move |a, r| {
                        a.pending.remove(&id);
                        match r {
                            Ok(()) => {
                                a.updates.remove(&id);
                                a.status = done.into();
                                if pick {
                                    a.files_menu(&id);
                                }
                            }
                            Err(e) => a.alert(&e),
                        }
                    },
                );
            },
        );
    }

    /// Swaps an installed mod for another file from its page.
    fn change_file(&mut self, id: &str) {
        let Some(g) = self.core.state.mods.get(id).and_then(|m| m.gb.clone()) else { return };
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        let (id, url) = (id.to_string(), gb::files_url(&self.api, &g.kind, g.id));
        self.task("Getting file list", move |_| net::json(&url).map(|v| gb::parse_files(&v)), move |a, r| match r {
            Ok(files) if files.is_empty() => a.alert("This mod has no downloadable files"),
            Ok(files) => {
                let seen = newest(&files);
                let items = files.iter().map(|f| {
                    let (id, mut file) = (id.clone(), f.clone());
                    file.date = seen;
                    (file_label(f), f.id == g.file_id, act(move |a| a.apply_update(id.clone(), file.clone(), "File changed")))
                }).collect();
                a.open_menu(items);
            }
            Err(e) => a.alert(&e),
        });
    }

    /// Updates with one clear new file. The others need the player to choose.
    pub fn clear_updates(&self) -> Vec<(String, Source, gb::File)> {
        self.updates.iter().filter(|(id, f)| f.len() == 1 && !self.pending.contains(*id)).filter_map(|(id, f)| Some((id.clone(), self.core.state.mods.get(id)?.gb.clone()?, f[0].clone()))).collect()
    }

    pub fn update_all(&mut self) {
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        let list = self.clear_updates();
        self.pending.extend(list.iter().map(|u| u.0.clone()));
        let (data, total) = (self.core.data.clone(), list.len());
        // (updated, problems)
        let tally = Arc::new(Mutex::new((0, Vec::<String>::new())));
        let end = tally.clone();
        self.task(
            "Updating",
            move |report| {
                for (n, (id, g, file)) in list.into_iter().enumerate() {
                    report.status(format!("Updating {} of {total}", n + 1));
                    // No point in downloading what can't be put in place.
                    let got = if sys::game_running() { Err("Close Deadlock first".to_string()) } else { fetch_mod(&data, &file, report) };
                    let tally = tally.clone();
                    report.then(move |a| {
                        let (i, mod_source) = (id.clone(), source(&g.kind, g.id, &file));
                        a.change(
                            move |c| {
                                let old = c.state.mods.get(&i).cloned().unwrap_or_default();
                                c.update(&i, got?, mod_source)?;
                                // With renamed variants it can't know which to turn on.
                                let units = c.state.mods.get(&i).map_or(&[][..], |m| &m.units);
                                Ok(units.len() > 1 && !units.iter().any(|u| old.units.iter().any(|o| o.on && o.label == u.label)))
                            },
                            move |a, r| {
                                a.pending.remove(&id);
                                let name = a.core.state.mods.get(&id).map_or(String::new(), |m| m.name.clone());
                                let mut t = tally.lock().unwrap();
                                match r {
                                    Ok(unsure) => {
                                        a.updates.remove(&id);
                                        t.0 += 1;
                                        if unsure {
                                            t.1.push(format!("{name}: updated, but check its Files menu"));
                                        }
                                    }
                                    Err(e) => t.1.push(format!("{name}: {e}")),
                                }
                            },
                        );
                    });
                }
            },
            // Queued behind the updates, so it runs once they are all done.
            move |a, _| a.change(|_| Ok(()), move |a, _| {
                let t = end.lock().unwrap();
                a.status = format!("Updated mods: {}", t.0);
                if !t.1.is_empty() {
                    let more = if t.1.len() > 8 { format!("\nand {} more", t.1.len() - 8) } else { String::new() };
                    a.alert(&format!("{}{more}", t.1.iter().take(8).cloned().collect::<Vec<_>>().join("\n")));
                }
            }),
        );
    }

    // ---- settings ----

    pub fn settings_menu(&mut self) {
        let mut items: Vec<(String, bool, Act)> = vec![("Game folder".into(), false, act(|a| a.choose_game()))];
        if !self.dmm_dirs.is_empty() {
            items.push(("Import from DMM".into(), false, act(|a| a.import_dmm())));
        }
        items.push(("Open app folder".into(), false, act(|a| {
            sys::open(&a.core.data);
        })));
        self.open_menu(items);
    }
}
