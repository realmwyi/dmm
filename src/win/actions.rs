//! What the buttons do.
use super::downloads::{Got, CANCELLED};
use super::{act, img, net, sys, window_text, Act, App, Detail, Dialog, Menu, Tab};
use dmm::core::{stage, Core, Staged, Unknown};
use dmm::gamebanana as gb;
use dmm::model::{Known, Place, Settings, Source};
use dmm::{heroes, import, lookup, share, steam};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW;

fn source(kind: &str, id: u64, f: &gb::File) -> Source {
    Source { kind: kind.into(), id, file_id: f.id, file_name: f.name.clone(), file_date: f.date }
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
    let unusable = if f.is_rar() { ", not supported" } else { "" };
    format!("{name} ({}{unusable})", dmm::util::size(f.size))
}

/// The file name, size and guess for a mod from before.
fn describe(u: &Unknown) -> String {
    let file = u.main.as_ref().and_then(|m| m.file_name()).map_or(u.pak.clone(), |n| n.to_string_lossy().into_owned());
    format!("{file}, {}\nLooks like: {}", dmm::util::size(u.size), u.guess)
}

fn newest(files: &[gb::File]) -> u64 {
    files.iter().map(|f| f.date).max().unwrap_or(0)
}

/// Fills in a found mod from its GameBanana page.
fn known(api: &str, f: lookup::Found) -> Known {
    let page = net::json(&gb::profile_url(api, f.kind, f.id)).and_then(|v| gb::parse_page(f.kind, &v)).ok();
    let gb = match (&page, f.file) {
        (Some(p), Some(id)) => match p.files.iter().find(|x| x.id == id) {
            Some(x) => source(f.kind, f.id, x),
            // Its file was taken down, so whatever is there now is newer.
            None => Source { kind: f.kind.into(), id: f.id, file_id: id, ..Default::default() },
        },
        // Without knowing the file, only what comes after today is an update.
        _ => Source { kind: f.kind.into(), id: f.id, file_id: f.file.unwrap_or(0), file_date: dmm::util::now(), ..Default::default() },
    };
    let name = page.as_ref().map(|p| p.item.name.clone()).filter(|n| !n.is_empty()).unwrap_or(f.name);
    let name = if name.is_empty() { format!("{} {}", f.kind, f.id) } else { name.chars().take(120).collect() };
    Known { name, about: page.as_ref().map(about).unwrap_or_default(), gb: Some(gb) }
}

/// What to put under a mod's name.
fn about(page: &gb::Page) -> String {
    gb::blurb(if page.summary.trim().is_empty() { &page.body } else { &page.summary })
}

/// At most eight lines, so an alert stays on screen.
fn lines(all: &[String]) -> String {
    let more = if all.len() > 8 { format!("\nand {} more", all.len() - 8) } else { String::new() };
    format!("{}{more}", all.iter().take(8).cloned().collect::<Vec<_>>().join("\n"))
}

/// Mods done so far and what went wrong.
#[derive(Default)]
struct Tally {
    left: usize,
    done: usize,
    problems: Vec<String>,
}

impl App {
    pub fn start(&mut self) {
        // Leftovers of an interrupted run, listed before anything new starts.
        let junk = self.core.leftovers();
        self.job(move |_| {
            dmm::crash::test_point("thread");
            junk.iter().for_each(|p| drop(std::fs::remove_dir_all(p)));
        }, |_, _| {});
        dmm::crash::test_point("main");
        dmm::crash::test_point("abort");
        let roots: Vec<PathBuf> = ["DMM_APPDATA", "LOCALAPPDATA", "APPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
        self.change(
            move |c| {
                c.settings = sys::deadlock_settings();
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
                            // The import knows its own mods.
                            a.asked = true;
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
        self.change(check, |a, r| {
            match r {
                Ok(Some(note)) => a.alert(&note),
                Ok(None) => {}
                // Shown quietly: it retries on the next focus and before Play.
                Err(e) => a.status = e,
            }
            a.offer_names();
        });
    }

    /// On the first run, asks what to do about mods that were in the game
    /// before this app. Nothing is sent unless the player picks the lookup.
    fn offer_names(&mut self) {
        if self.asked || self.core.state.asked || self.core.game().is_err() {
            return;
        }
        self.asked = true;
        if self.nameless().is_empty() {
            return self.edit(|c| c.settle());
        }
        // Closing it decides nothing, so it comes up again on the next start.
        self.choose_names("Found mods you already had installed. Want DMM to look up their names online, or name them yourself? Your mods will keep working either way.", "Look up names");
    }

    fn choose_names(&mut self, text: &str, look_up: &str) {
        let buttons = vec![
            (look_up.to_string(), act(|a| a.look_up_names())),
            ("Name them myself".into(), act(|a| a.name_by_hand())),
            ("No thanks".into(), act(|a| a.edit(|c| c.settle()))),
        ];
        self.show(Dialog { text: text.into(), input: None, buttons, careful: true });
    }

    /// Working mods from before that have no name yet, each once.
    fn nameless(&self) -> Vec<Unknown> {
        let mut seen = std::collections::HashSet::new();
        self.survey.unknown.iter().filter(|u| u.changes > 0 && u.known.is_none() && seen.insert(u.print.clone())).cloned().collect()
    }

    /// The only place that sends anything about the player's mods.
    fn look_up_names(&mut self) {
        let files: Vec<(String, PathBuf)> = self.nameless().into_iter().filter_map(|u| Some((u.print, u.main?))).collect();
        let api = self.api.clone();
        let url = std::env::var("DMM_LOOKUP").ok().filter(|u| u.starts_with("http://127.0.0.1:")).unwrap_or_else(|| lookup::URL.into());
        self.task("Looking up names", move |_| {
            let (mut found, mut finished) = (Vec::new(), true);
            for (print, file) in files {
                // A file that can't be read stays unknown.
                let Ok(sum) = lookup::sha256(&file) else { continue };
                match net::post(&url, &lookup::question(&sum)).and_then(|v| lookup::answer(&v)) {
                    Ok(Some(f)) => found.push((print, f)),
                    Ok(None) => {}
                    Err(_) => {
                        finished = false;
                        break;
                    }
                }
            }
            let found: Vec<_> = found.into_iter().map(|(print, f)| (print, known(&api, f))).collect();
            (found, finished)
        }, |a, (found, finished)| {
            let count = found.len();
            a.change(move |c| {
                c.learn(found)?;
                if finished { c.settle() } else { Ok(()) }
            }, move |a, r| {
                if let Err(e) = r {
                    return a.alert(&e);
                }
                if count > 0 {
                    a.status = format!("Names found: {count}");
                }
                let left = a.nameless().len();
                if left == 0 {
                    return;
                }
                if !finished {
                    return a.choose_names("Couldn't look up all the names. Check your internet connection.", "Try again");
                }
                let buttons = vec![("Name them myself".into(), act(|a| a.name_by_hand())), ("No thanks".into(), act(|_| {}))];
                a.show(Dialog { text: format!("Names found: {count}. Not recognized: {left}. Want to name those yourself?"), input: None, buttons, careful: false });
            });
        });
    }

    fn name_by_hand(&mut self) {
        self.edit(|c| c.settle());
        self.name_next(Rc::new(self.nameless()), 0);
    }

    /// Asks for one name after another, until the end or "Stop".
    fn name_next(&mut self, list: Rc<Vec<Unknown>>, at: usize) {
        let Some(u) = list.get(at) else { return };
        let text = format!("Mod {} of {}\n{}", at + 1, list.len(), describe(u));
        let (print, rest) = (u.print.clone(), list.clone());
        let save = act(move |a: &mut App| {
            let (print, name) = (print.clone(), window_text(a.input));
            a.edit(move |c| c.name_unknown(&print, &name));
            a.name_next(rest.clone(), at + 1);
        });
        let rest = list.clone();
        let buttons = vec![("Save".into(), save), ("Skip".into(), act(move |a| a.name_next(rest.clone(), at + 1))), ("Stop".into(), act(|_| {}))];
        self.show(Dialog { text, input: Some(u.guess.clone()), buttons, careful: false });
    }

    /// Names or renames one mod from the list, without touching its files.
    pub fn name_one(&mut self, n: usize) {
        let Some(u) = self.survey.unknown.get(n).cloned() else { return };
        let old = u.known.as_ref().map_or(u.guess.clone(), |k| k.name.clone());
        self.ask(&describe(&u), &old, "Save", move |a, name| {
            let print = u.print.clone();
            a.edit(move |c| c.name_unknown(&print, &name));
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
        if sys::launch(steam::APP_ID) {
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
        let managed = self.survey.managed;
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

    /// Which mod this one clashes with, why, and who wins.
    pub fn explain_conflict(&mut self, id: &str) {
        let Some(clashes) = self.survey.conflicts.get(id) else { return };
        let lines: Vec<String> = clashes.iter().map(|c| {
            let why = match &c.hero {
                Some(h) => format!("Another {h} skin is on"),
                None => "Another version of this mod is on".to_string(),
            };
            format!("{why}: {}. {} wins because it's higher.", self.core.label(&c.id), if c.wins { "That one" } else { "This one" })
        }).collect();
        self.alert(&format!("{}\n\nTurn one off.", lines.join("\n")));
    }

    /// What is known about a mod file this app didn't install.
    pub fn explain_unknown(&mut self, n: usize) {
        let Some(u) = self.survey.unknown.get(n) else { return };
        let who = if self.survey.managed { "Another mod manager put it there." } else { "It was there before, or was added by hand." };
        let page = u.known.as_ref().filter(|k| k.gb.is_some()).map_or(String::new(), |k| format!("\nOn GameBanana: {}", k.name));
        let text = format!("{}{page}\nGame files it changes: {}\n{who}", describe(u), u.changes);
        self.alert(&text);
    }

    pub fn add_unknown(&mut self, n: usize) {
        let Some(u) = self.survey.unknown.get(n).cloned() else { return };
        self.ask("Move this mod into the library? A backup is kept. Its name:", &u.known.as_ref().map_or(format!("{} ({})", u.guess, u.pak), |k| k.name.clone()), "Add", move |a, name| {
            let files = u.files.clone();
            a.change(move |c| c.adopt(files, false, Some(&name)), |a, r| match r {
                Ok(t) if !t.skipped.is_empty() => a.alert(&format!("Couldn't add {}", lines(&t.skipped))),
                Ok(_) => {}
                Err(e) => a.alert(&e),
            });
        });
    }

    /// Ties a mod added from a file to its GameBanana page.
    fn link_menu(&mut self, id: &str) {
        let id = id.to_string();
        self.ask("Paste the mod's GameBanana link", "", "Link", move |a, link| {
            let Some((kind, number)) = gb::parse_link(&link) else {
                return a.alert("That isn't a GameBanana mod link, like gamebanana.com/mods/123");
            };
            let (id, url) = (id.clone(), gb::profile_url(&a.api, kind, number));
            a.task("Getting mod page", move |_| gb::parse_page(kind, &net::json(&url)?), move |a, r| {
                let page = match r {
                    Ok(p) => p,
                    Err(e) => return a.alert(&e),
                };
                // Without knowing the file, only what comes after today is an update.
                let unsure = Source { kind: kind.into(), id: number, file_date: dmm::util::now(), ..Default::default() };
                let mut picks: Vec<(String, Source)> = page.files.iter().map(|f| (file_label(f), source(kind, number, f))).collect();
                picks.push(("Not sure which file".into(), unsure));
                let items = picks.into_iter().map(|(label, from)| {
                    let (id, name, text) = (id.clone(), page.item.name.clone(), about(&page));
                    (label, false, act(move |a| {
                        let (id, from, name, text) = (id.clone(), from.clone(), name.clone(), text.clone());
                        a.edit(move |c| c.link(&id, from, &name, &text));
                    }))
                }).collect();
                a.open_menu(items);
            });
        });
    }

    // ---- the config that was there before ----

    pub fn name_config(&mut self) {
        self.ask("Name this config", "My config", "Add", |a, name| a.edit(move |c| c.adopt_config(&name)));
    }

    pub fn rename_config(&mut self, id: &str, name: &str) {
        let id = id.to_string();
        self.ask("Rename config", name, "Rename", move |a, name| {
            let id = id.clone();
            a.edit(move |c| c.rename_config(&id, &name));
        });
    }

    pub fn restore_original(&mut self) {
        if !self.survey.custom_base {
            return self.edit(|c| c.restore_config());
        }
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        self.confirm("Your gameinfo.gi was already custom, so only Steam has Valve's original. Let Steam check the game files? Your mods stay.", "Open Steam", |a| {
            if !sys::open(format!("steam://validate/{}", steam::APP_ID)) {
                a.alert("Couldn't open Steam. In Steam: Deadlock, Properties, Installed Files, Verify");
            }
        });
    }

    /// Turns a config on, with a warning where one is due.
    pub fn use_config(&mut self, id: &str, outdated: bool) {
        let id = id.to_string();
        let warn = if self.survey.custom_base {
            Some("Your gameinfo.gi was already custom. Settings this config doesn't set will stay from the old one. Use it?")
        } else if outdated {
            Some("This config is older than your game version and may not work well. Use it?")
        } else {
            None
        };
        match warn {
            Some(text) => self.confirm(text, "Use", move |a| {
                let id = id.clone();
                a.edit(move |c| c.use_config(&id));
            }),
            None => self.edit(move |c| c.use_config(&id)),
        }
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
                Ok(staged) => a.add_staged(staged, None, None, None, String::new(), Place { profile: None, on: true }, None),
                Err(e) => a.alert(&e),
            });
        }
    }

    /// Adds an unpacked mod, turns it on and shows it.
    #[allow(clippy::too_many_arguments)]
    fn add_staged(&mut self, staged: Staged, name: Option<String>, hero: Option<String>, source: Option<Source>, about: String, place: Place, pending: Option<String>) {
        let pick = staged.units.iter().any(|u| !u.on);
        let to = match (&place.profile, place.on) {
            (Some((_, p)), _) => format!(" to {p}"),
            (None, false) => ", turned off".into(),
            _ => String::new(),
        };
        let local = source.is_none();
        self.change(
            move |c| c.install(staged, name, hero, source, &about, &place),
            move |a, r| {
                if let Some(p) = pending {
                    a.pending.remove(&p);
                }
                match r {
                    Ok(id) => {
                        a.status = format!("Installed {}{to}", a.core.state.mods.get(&id).map_or("", |m| &m.name));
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
        let filter = if self.tab == Tab::Perf { "Configs\0*.gi;*.zip;*.7z\0" } else { "Mods\0*.vpk;*.zip;*.7z\0" };
        self.later(move || {
            let files = sys::pick_files(hwnd as _, filter);
            super::with(|a| files.into_iter().for_each(|f| a.open_file(f)));
        });
    }

    // ---- library rows ----

    pub fn open_menu(&mut self, items: Vec<(String, bool, Act)>) {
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
        if m.gb.is_none() {
            let i = id.to_string();
            add("Link to GameBanana", act(move |a| a.link_menu(&i)));
        } else {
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
            // (kind, id, file id, on)
            let list: Vec<(&'static str, u64, u64, bool)> = shared.mods.iter().filter(|m| a.core.find_shared(m).is_none()).map(|m| (m.kind(), m.id, m.file_id, m.on != 0)).collect();
            let have: Vec<(String, bool)> = shared.mods.iter().filter_map(|m| Some((a.core.find_shared(m)?, m.on != 0))).collect();
            let (name, api) = (shared.name.clone(), a.api.clone());
            a.task(
                "Getting file lists",
                move |_| {
                    list.into_iter()
                        .map(|(kind, id, file_id, on)| {
                            let found = (|| {
                                let page = gb::parse_page(kind, &net::json(&gb::profile_url(&api, kind, id))?)?;
                                // An unknown file (0) means the page's first one.
                                let only = page.files.len() == 1 || file_id == 0;
                                let file = page.files.iter().find(|f| f.id == file_id).or_else(|| page.files.first().filter(|_| only)).ok_or("that file is no longer available")?.clone();
                                Ok::<_, String>((page, file))
                            })();
                            (id, on, found)
                        })
                        .collect::<Vec<_>>()
                },
                move |a, found| a.fetch_profile(name, have, found),
            );
        });
    }

    /// Downloads what a shared profile needs, then creates it in one go.
    fn fetch_profile(&mut self, name: String, have: Vec<(String, bool)>, found: Vec<(u64, bool, Result<(gb::Page, gb::File), String>)>) {
        type Ready = Vec<(bool, Staged, gb::Page, gb::File)>;
        struct All {
            left: usize,
            ready: Ready,
            failed: Vec<String>,
        }
        let all = Rc::new(std::cell::RefCell::new(All { left: found.len() + 1, ready: Vec::new(), failed: Vec::new() }));
        let arrived: Rc<dyn Fn(&mut App)> = {
            let all = all.clone();
            Rc::new(move |a: &mut App| {
                let (ready, mut failed) = {
                    let mut s = all.borrow_mut();
                    s.left -= 1;
                    if s.left > 0 {
                        return;
                    }
                    (std::mem::take(&mut s.ready), std::mem::take(&mut s.failed))
                };
                let (name, mut mods) = (name.clone(), have.clone());
                a.change(
                    move |c| {
                        for (on, mut staged, page, file) in ready {
                            let hero = skin_of(&page.item, &staged).map(str::to_string);
                            staged.hero = None;
                            let from = source(&page.item.kind, page.item.id, &file);
                            match c.install(staged, Some(page.item.name.clone()), hero, Some(from), &about(&page), &Place::default()) {
                                Ok(new) => mods.push((new, on)),
                                Err(e) => failed.push(format!("{}: {e}", page.item.name)),
                            }
                        }
                        // Mods may have been deleted while the rest downloaded.
                        mods.retain(|(id, _)| c.state.mods.contains_key(id));
                        c.add_shared_profile(&name, &mods).map(|_| failed)
                    },
                    |a, r| match r {
                        Ok(failed) if !failed.is_empty() => a.alert(&format!("Some mods couldn't be added:\n{}", lines(&failed))),
                        Ok(_) => a.status = "Profile added".into(),
                        Err(e) => a.alert(&e),
                    },
                );
            })
        };
        for (id, on, r) in found {
            match r {
                Ok((page, file)) => {
                    let (all, arrived, label) = (all.clone(), arrived.clone(), page.item.name.clone());
                    self.download(&label, file.clone(), false, move |a, got| {
                        match got {
                            Ok(Got::Mod(staged)) => all.borrow_mut().ready.push((on, staged, page, file)),
                            Ok(Got::Config(_)) => {}
                            Err(e) => all.borrow_mut().failed.push(format!("{}: {e}", page.item.name)),
                        }
                        arrived(a);
                    });
                }
                Err(e) => {
                    all.borrow_mut().failed.push(format!("Mod {id}: {e}"));
                    arrived(self);
                }
            }
        }
        // The extra one counted above, for when nothing needs downloading.
        arrived(self);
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
    pub fn install(&mut self, kind: String, id: u64, place: Place) {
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
                    Ok(page) if page.files.iter().all(gb::File::is_rar) => a.only_rar("This only comes as a RAR file, which isn't supported.", &page.item.kind, page.item.id),
                    Ok(page) if configs && gb::is_old(page.item.updated, dmm::util::now()) => {
                        let old = gb::age(page.item.updated, dmm::util::now());
                        a.confirm(&format!("This config was last updated {old} ago and may not fit the current game. Add it?"), "Add", move |a| a.pick_file(page.clone(), configs, place.clone()));
                    }
                    Ok(page) => a.pick_file(page, configs, place),
                }
            },
        );
    }

    /// Says so before anything is downloaded, with the way around it.
    fn only_rar(&mut self, what: &str, kind: &str, id: u64) {
        let url = gb::page_url(kind, id);
        self.confirm(&format!("{what} Download it from GameBanana yourself, extract it and add the file inside."), "Open page", move |_| {
            sys::open(&url);
        });
    }

    fn pick_file(&mut self, page: gb::Page, config: bool, place: Place) {
        if page.files.len() == 1 {
            let file = page.files[0].clone();
            return self.install_file(page, file, config, place);
        }
        // All of these were on offer, so none is an update.
        let seen = newest(&page.files);
        let items = page.files.iter().map(|f| {
            let (page, mut file, place) = (page.clone(), f.clone(), place.clone());
            if !config {
                file.date = seen;
            }
            (file_label(f), false, act(move |a| a.install_file(page.clone(), file.clone(), config, place.clone())))
        }).collect();
        self.open_menu(items);
    }

    /// Other ways to install than on and in the current profile.
    pub fn install_menu(&mut self, kind: String, id: u64) {
        let mut items: Vec<(String, bool, Act)> = Vec::new();
        let mut add = |label: String, place: Place| {
            let kind = kind.clone();
            items.push((label, false, act(move |a| a.install(kind.clone(), id, place.clone()))));
        };
        add("Install and turn on".into(), Place { profile: None, on: true });
        add("Install, keep off".into(), Place { profile: None, on: false });
        for (i, p) in self.core.state.profiles.iter().enumerate().filter(|(i, _)| *i != self.core.state.active) {
            add(format!("Turn on in {}", p.name), Place { profile: Some((i, p.name.clone())), on: true });
        }
        self.open_menu(items);
    }

    /// An alert, unless the player cancelled it.
    fn fail(&mut self, e: &str) {
        if e != CANCELLED {
            self.alert(e);
        }
    }

    fn install_file(&mut self, page: gb::Page, file: gb::File, config: bool, place: Place) {
        let item = page.item.clone();
        let key = format!("{}/{}", item.kind, item.id);
        if !self.pending.insert(key.clone()) {
            return;
        }
        self.download(&item.name.clone(), file.clone(), config, move |a, got| match got {
            Ok(Got::Mod(mut staged)) => {
                let hero = skin_of(&item, &staged).map(str::to_string);
                staged.hero = None;
                let source = source(&item.kind, item.id, &file);
                a.add_staged(staged, Some(item.name), hero, Some(source), about(&page), place, Some(key));
            }
            Ok(Got::Config(path)) => a.change(
                move |c| {
                    let added = c.add_config(&path, &item.name, file.date);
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
                a.fail(&e);
            }
        });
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
            return self.offer_update(id.to_string(), files[0].clone());
        }
        // Unclear which file replaces the old one: ask.
        let mut items: Vec<(String, bool, Act)> = files.iter().map(|f| {
            let (id, file) = (id.to_string(), f.clone());
            (file_label(f), false, act(move |a| a.offer_update(id.clone(), file.clone())))
        }).collect();
        let (id, seen) = (id.to_string(), newest(&files));
        items.push(("Keep current".into(), false, act(move |a| {
            a.updates.remove(&id);
            let id = id.clone();
            a.edit(move |c| c.skip_update(&id, seen));
        })));
        self.open_menu(items);
    }

    /// Shows what an update brings before installing it.
    fn offer_update(&mut self, id: String, file: gb::File) {
        let Some(m) = self.core.state.mods.get(&id) else { return };
        let (Some(g), name) = (m.gb.clone(), m.name.clone()) else { return };
        if file.is_rar() {
            return self.only_rar("This update is a RAR file, which isn't supported.", &g.kind, g.id);
        }
        let url = gb::updates_url(&self.api, &g.kind, g.id);
        self.task("Getting patch notes", move |_| net::json(&url).map(|v| gb::parse_notes(&v, g.file_date)), move |a, r| {
            let notes = match r {
                Ok(n) if n.is_empty() => "The author left no patch notes.".to_string(),
                Ok(n) => {
                    let all = n.iter().map(|n| format!("{}\n{}", n.title, n.text).trim().to_string()).collect::<Vec<_>>().join("\n\n");
                    let cut: String = all.chars().take(500).collect();
                    // Few lines too, so the buttons stay on screen.
                    let short = cut.lines().take(12).collect::<Vec<_>>().join("\n");
                    if short.len() < all.len() { format!("{short}…") } else { short }
                }
                Err(_) => "Couldn't load the patch notes.".to_string(),
            };
            let when = gb::age(file.date, dmm::util::now());
            a.confirm(&format!("Update {name}?\n{}, {when} old\n\n{notes}", file_label(&file)), "Update", move |a| a.apply_update(id.clone(), file.clone(), "Updated"));
        });
    }

    fn apply_update(&mut self, id: String, file: gb::File, done: &'static str) {
        let Some(m) = self.core.state.mods.get(&id) else { return };
        let (Some(g), name) = (m.gb.clone(), m.name.clone()) else { return };
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        if !self.pending.insert(id.clone()) {
            return;
        }
        self.download(&name, file.clone(), false, move |a, got| {
            let staged = match got {
                Ok(Got::Mod(s)) => s,
                Ok(Got::Config(_)) => return,
                Err(e) => {
                    a.pending.remove(&id);
                    return a.fail(&e);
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
        });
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
        self.updates.iter().filter(|(id, f)| f.len() == 1 && !f[0].is_rar() && !self.pending.contains(*id)).filter_map(|(id, f)| Some((id.clone(), self.core.state.mods.get(id)?.gb.clone()?, f[0].clone()))).collect()
    }

    pub fn update_all(&mut self) {
        if let Err(e) = self.core.check_closed() {
            return self.alert(&e);
        }
        let names: Vec<String> = self.clear_updates().iter().filter_map(|u| self.core.state.mods.get(&u.0).map(|m| m.name.clone())).collect();
        self.confirm(&format!("Update {} mods?\n{}", names.len(), lines(&names)), "Update", |a| a.run_updates());
    }

    fn run_updates(&mut self) {
        let list = self.clear_updates();
        self.pending.extend(list.iter().map(|u| u.0.clone()));
        let tally = Arc::new(Mutex::new(Tally { left: list.len(), ..Default::default() }));
        for (id, g, file) in list {
            let name = self.core.state.mods.get(&id).map_or(String::new(), |m| m.name.clone());
            let tally = tally.clone();
            self.download(&name.clone(), file.clone(), false, move |a, got| {
                let i = id.clone();
                a.change(
                    move |c| {
                        let staged = match got? {
                            Got::Mod(s) => s,
                            Got::Config(_) => return Err("not a mod".into()),
                        };
                        let old = c.state.mods.get(&i).cloned().unwrap_or_default();
                        c.update(&i, staged, source(&g.kind, g.id, &file))?;
                        // With renamed variants it can't know which to turn on.
                        let units = c.state.mods.get(&i).map_or(&[][..], |m| &m.units);
                        Ok(units.len() > 1 && !units.iter().any(|u| old.units.iter().any(|o| o.on && o.label == u.label)))
                    },
                    move |a, r| {
                        a.pending.remove(&id);
                        let mut t = tally.lock().unwrap();
                        t.left -= 1;
                        match r {
                            Ok(unsure) => {
                                a.updates.remove(&id);
                                t.done += 1;
                                if unsure {
                                    t.problems.push(format!("{name}: updated, but check its Files menu"));
                                }
                            }
                            Err(e) if e == CANCELLED => {}
                            Err(e) => t.problems.push(format!("{name}: {e}")),
                        }
                        if t.left == 0 {
                            a.status = format!("Updated mods: {}", t.done);
                            if !t.problems.is_empty() {
                                a.alert(&lines(&t.problems));
                            }
                        }
                    },
                );
            });
        }
    }

    // ---- settings ----

    pub fn set(&mut self, f: impl FnOnce(&mut Settings) + Send + 'static) {
        self.change(
            |c| {
                f(&mut c.state.settings);
                c.save()
            },
            |a, r| {
                super::apply_settings(a.hwnd, &a.core.state.settings);
                // The search boxes paint themselves.
                unsafe { windows_sys::Win32::Graphics::Gdi::RedrawWindow(a.hwnd, std::ptr::null(), std::ptr::null_mut(), 0x0081) };
                if let Err(e) = r {
                    a.alert(&e);
                }
                if a.core.state.settings.detailed {
                    a.fetch_abouts();
                }
            },
        );
    }

    /// Descriptions for mods installed before they were kept.
    fn fetch_abouts(&mut self) {
        let list: Vec<(String, Source)> = self.core.state.mods.iter().filter(|(_, m)| m.about.is_empty()).filter_map(|(id, m)| Some((id.clone(), m.gb.clone()?))).collect();
        if list.is_empty() || !self.pending.insert("abouts".into()) {
            return;
        }
        let api = self.api.clone();
        self.job(
            move |_| {
                let one = |g: &Source| gb::parse_page(&g.kind, &net::json(&gb::profile_url(&api, &g.kind, g.id))?);
                // A space marks a page without one, so it isn't asked again.
                list.iter().filter_map(|(id, g)| Some((id.clone(), one(g).ok().map(|p| about(&p))?))).map(|(id, t)| (id, if t.is_empty() { " ".into() } else { t })).collect::<Vec<(String, String)>>()
            },
            |a, found| {
                a.pending.remove("abouts");
                if !found.is_empty() {
                    a.edit(move |c| {
                        for (id, text) in found {
                            if let Some(m) = c.state.mods.get_mut(&id) {
                                m.about = text;
                            }
                        }
                        c.save()
                    });
                }
            },
        );
    }

    pub fn theme_menu(&mut self) {
        let items = super::gfx::THEMES.iter().map(|t| {
            (t.name.to_string(), t.name == super::gfx::th().name, act(|a| a.set(|s| s.theme = t.name.into())))
        }).collect();
        self.open_menu(items);
    }

    pub fn limit_menu(&mut self) {
        let now = self.core.state.settings.limit_kb;
        let items = [0, 512, 1024, 2048, 5120, 10240, 25600].into_iter().map(|kb| (limit_label(kb), kb == now, act(move |a| a.set(move |s| s.limit_kb = kb)))).collect();
        self.open_menu(items);
    }

    pub fn view_menu(&mut self) {
        let now = self.core.state.settings.detailed;
        let items = [("Compact", false), ("Detailed", true)].into_iter().map(|(l, v)| (l.to_string(), v == now, act(move |a| a.set(move |s| s.detailed = v)))).collect();
        self.open_menu(items);
    }
}

pub fn limit_label(kb: u32) -> String {
    match kb {
        0 => "Unlimited".into(),
        kb if kb < 1024 => format!("{kb} KB/s"),
        kb => format!("{} MB/s", kb / 1024),
    }
}
