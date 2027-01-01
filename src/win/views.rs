//! Drawing each screen. Every clickable thing is registered as it is drawn.
use super::gfx::*;
use super::{act, window_text, Act, App, Tab};
use dmm::gamebanana as gb;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TOP: i32 = 40;
const BAR: i32 = 36;
const STATUS: i32 = 22;
const ROW: i32 = 28;

impl App {
    fn p(&self, v: i32) -> i32 {
        self.canvas.px(v)
    }

    fn hover(&self, r: R) -> bool {
        r.has(self.mouse.0, self.mouse.1) && self.menu.is_none() && self.drag.is_none()
    }

    fn hit(&mut self, r: R, f: Act) {
        self.hits.push((r, f));
    }

    /// Registers a click area only where it is visible inside the list.
    fn hit_in(&mut self, r: R, view: R, f: Act) {
        let y0 = r.y.max(view.y);
        let y1 = (r.y + r.h).min(view.y + view.h);
        if y1 > y0 {
            self.hit(R::new(r.x, y0, r.w, y1 - y0), f);
        }
    }

    fn text_width(&self, s: &str) -> i32 {
        self.canvas.width(s, Font::Normal) + self.p(20)
    }

    fn button(&mut self, r: R, label: &str, primary: bool, f: Act) {
        let hover = self.hover(r);
        let bg = match (primary, hover) {
            (true, false) => ACCENT,
            (true, true) => 0x5fbc9d,
            (false, false) => RAISED,
            (false, true) => HOVER,
        };
        let rad = self.p(4);
        self.canvas.round(r, rad, bg);
        self.canvas.text(r, label, if primary { Font::Bold } else { Font::Normal }, if primary { 0x0c1a15 } else { TEXT }, Align::Center);
        self.hit(r, f);
    }

    /// A button with a small down arrow.
    fn dropdown(&mut self, r: R, label: &str, f: Act) {
        let bg = if self.hover(r) { HOVER } else { RAISED };
        let rad = self.p(4);
        self.canvas.round(r, rad, bg);
        self.canvas.text(R::new(r.x + self.p(9), r.y, r.w - self.p(26), r.h), label, Font::Normal, TEXT, Align::Left);
        let (cx, cy) = (r.x + r.w - self.p(11), r.y + r.h / 2 - self.p(1));
        for i in 0..self.p(4) {
            let half = self.p(4) - i;
            self.canvas.fill(R::new(cx - half, cy + i, half * 2, 1), DIM);
        }
        self.hit(r, f);
    }

    fn dots(&mut self, r: R, view: R, f: Act) {
        if self.hover(r) {
            let rad = self.p(4);
            self.canvas.round(r, rad, RAISED);
        }
        let d = self.p(3);
        for i in -1..=1 {
            self.canvas.round(R::new(r.x + r.w / 2 + i * self.p(5) - d / 2, r.y + r.h / 2 - d / 2, d, d), d, DIM);
        }
        self.hit_in(r, view, f);
    }

    fn switch(&mut self, x: i32, cy: i32, on: bool, view: R, f: Act) {
        let (w, h) = (self.p(28), self.p(15));
        let r = R::new(x, cy - h / 2, w, h);
        self.canvas.round(r, h, if on { ACCENT } else { 0x3a3e46 });
        let k = h - self.p(4);
        let kx = if on { r.x + w - k - self.p(2) } else { r.x + self.p(2) };
        self.canvas.round(R::new(kx, r.y + self.p(2), k, k), k, if on { 0xffffff } else { 0xa9adb5 });
        self.hit_in(R::new(x - self.p(4), r.y - self.p(5), w + self.p(8), h + self.p(10)), view, f);
    }

    fn radio(&mut self, x: i32, cy: i32, on: bool) {
        let d = self.p(13);
        self.canvas.round(R::new(x, cy - d / 2, d, d), d, if on { ACCENT } else { 0x454a53 });
        let i = self.p(if on { 5 } else { 9 });
        self.canvas.round(R::new(x + (d - i) / 2, cy - i / 2, i, i), i, if on { 0xffffff } else { BG });
    }

    fn place_edit(&mut self, edit: HWND, field: Option<R>) {
        unsafe {
            let Some(r) = field else {
                if IsWindowVisible(edit) != 0 {
                    ShowWindow(edit, SW_HIDE);
                }
                return;
            };
            let rad = self.p(4);
            self.canvas.round(r, rad, RAISED);
            let h = self.p(18);
            let want = RECT { left: r.x + self.p(8), top: r.y + (r.h - h) / 2, right: r.x + r.w - self.p(8), bottom: r.y + (r.h - h) / 2 + h };
            let mut now: RECT = std::mem::zeroed();
            GetWindowRect(edit, &mut now);
            let mut origin = [windows_sys::Win32::Foundation::POINT { x: now.left, y: now.top }];
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut origin[0]);
            let moved = origin[0].x != want.left || origin[0].y != want.top || now.right - now.left != want.right - want.left || now.bottom - now.top != h;
            if moved || IsWindowVisible(edit) == 0 {
                SetWindowPos(edit, std::ptr::null_mut(), want.left, want.top, want.right - want.left, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    fn empty(&mut self, view: R, text: &str, button: Option<(&str, Act)>) {
        let y = view.y + view.h / 2 - self.p(30);
        self.canvas.text(R::new(view.x, y, view.w, self.p(20)), text, Font::Normal, DIM, Align::Center);
        if let Some((label, f)) = button {
            let w = self.text_width(label).max(self.p(90));
            self.button(R::new(view.x + (view.w - w) / 2, y + self.p(28), w, self.p(26)), label, false, f);
        }
    }

    /// Clamps the scroll position and draws a thin bar.
    fn scrollbar(&mut self, view: R, content: i32) {
        self.max_scroll = (content - view.h).max(0);
        if self.scroll > self.max_scroll {
            self.scroll = self.max_scroll;
            self.redraw();
        }
        if self.max_scroll > 0 {
            let h = (view.h as i64 * view.h as i64 / content as i64).max(self.p(20) as i64) as i32;
            let y = view.y + ((view.h - h) as i64 * self.scroll as i64 / self.max_scroll as i64) as i32;
            self.canvas.fill(R::new(view.x + view.w - self.p(4), y, self.p(3), h), 0x4a4f59);
        }
    }

    pub fn paint(&mut self) {
        self.hits.clear();
        self.rows.clear();
        let (w, h) = (self.canvas.w, self.canvas.h);
        self.canvas.unclip();
        self.canvas.fill(R::new(0, 0, w, h), BG);

        // Top bar: tabs, profile, settings, play.
        let top = self.p(TOP);
        self.canvas.fill(R::new(0, 0, w, top), PANEL);
        self.canvas.fill(R::new(0, top - 1, w, 1), LINE);
        let mut x = self.p(6);
        for (tab, label) in [(Tab::Mods, "Mods"), (Tab::Heroes, "Heroes"), (Tab::Browse, "Browse"), (Tab::Perf, "Performance")] {
            let tw = self.text_width(label) + self.p(4);
            let r = R::new(x, 0, tw, top - 1);
            let on = self.tab == tab;
            self.canvas.text(r, label, if on { Font::Bold } else { Font::Normal }, if on || self.hover(r) { TEXT } else { DIM }, Align::Center);
            if on {
                self.canvas.fill(R::new(x + self.p(8), top - self.p(3), tw - self.p(16), self.p(2)), ACCENT);
            }
            self.hit(r, act(move |a| {
                a.browse.configs = false;
                a.open_tab(tab);
            }));
            x += tw;
        }
        let (bh, by) = (self.p(26), (top - self.p(26)) / 2);
        let play = R::new(w - self.p(76), by, self.p(68), bh);
        self.button(play, "Play", true, act(|a| a.play()));
        let more = R::new(play.x - self.p(34), by, self.p(28), bh);
        let all = R::new(0, 0, w, h);
        self.dots(more, all, act(|a| a.settings_menu()));
        let name = self.core.profile().name.clone();
        let pw = (self.canvas.width(&name, Font::Normal) + self.p(36)).clamp(self.p(90), self.p(200));
        self.dropdown(R::new(more.x - pw - self.p(6), by, pw, bh), &name, act(|a| a.profile_menu()));

        let status_h = self.p(STATUS);
        let body = R::new(0, top, w, h - top - status_h);
        let search_field = match self.tab {
            Tab::Mods => Some(self.paint_mods(body)),
            Tab::Heroes => {
                self.paint_heroes(body);
                None
            }
            Tab::Browse => self.paint_browse(body),
            Tab::Perf => {
                self.paint_perf(body);
                None
            }
        };
        self.canvas.unclip();

        // Status line.
        let sr = R::new(0, h - status_h, w, status_h);
        self.canvas.fill(sr, PANEL);
        self.canvas.fill(R::new(0, sr.y, w, 1), LINE);
        let text = R::new(self.p(10), sr.y, w - self.p(20), status_h);
        match self.working() {
            Some(s) => self.canvas.text(text, s, Font::Small, ACCENT, Align::Left),
            None => self.canvas.text(text, &self.status, Font::Small, DIM, Align::Left),
        }
        if self.survey.running {
            self.canvas.text(text, "Deadlock is running: changes paused", Font::Small, WARN, Align::Right);
        }

        let search = self.search;
        let hidden = self.dialog.is_some() || self.menu_covers(search_field);
        self.place_edit(search, search_field.filter(|_| !hidden));
        self.paint_menu();
        self.paint_dialog();
    }

    /// Child windows draw over everything, so hide the box under an open menu.
    fn menu_covers(&self, field: Option<R>) -> bool {
        let (Some(m), Some(f)) = (&self.menu, field) else { return false };
        let (menu, _) = self.menu_layout(m);
        menu.x < f.x + f.w && menu.x + menu.w > f.x && menu.y < f.y + f.h && menu.y + menu.h > f.y
    }

    fn paint_mods(&mut self, body: R) -> R {
        let (pad, bar, bh) = (self.p(8), self.p(BAR), self.p(26));
        let by = body.y + (bar - bh) / 2;
        // Right to left.
        let mut bar_buttons: Vec<(&str, Act)> = Vec::new();
        bar_buttons.push(("Check updates", act(|a| a.check_updates())));
        bar_buttons.push(("Add files", act(|a| a.add_files())));
        if self.core.resting() {
            bar_buttons.push(("Turn back on", act(|a| a.edit(|c| c.back_on()))));
        } else if self.core.profile().mods.iter().any(|e| e.on) {
            bar_buttons.push(("Turn all off", act(|a| a.edit(|c| c.all_off()))));
        }
        // Last, so nothing slides under the mouse when it goes.
        if self.clear_updates().len() > 1 {
            bar_buttons.push(("Update all", act(|a| a.update_all())));
        }
        let mut x = body.x + body.w - pad;
        for (label, f) in bar_buttons {
            let w = self.text_width(label);
            x -= w;
            self.button(R::new(x, by, w, bh), label, false, f);
            x -= self.p(6);
        }
        let search = R::new(pad, by, (x - pad - self.p(6)).min(self.p(320)), bh);
        let mut view = R::new(body.x, body.y + bar, body.w, body.h - bar);

        if self.survey.foreign > 0 {
            let n = R::new(pad, view.y, body.w - pad * 2, self.p(28));
            let rad = self.p(4);
            self.canvas.round(n, rad, 0x3a3020);
            let label = format!("Other mod files in the game folder: {}", self.survey.foreign);
            self.canvas.text(R::new(n.x + pad, n.y, n.w, n.h), &label, Font::Normal, WARN, Align::Left);
            let bw = self.text_width("Add to library");
            self.button(R::new(n.x + n.w - bw - self.p(3), n.y + self.p(3), bw, self.p(22)), "Add to library", false, act(|a| a.take_over()));
            view.y += self.p(32);
            view.h -= self.p(32);
        }

        if self.core.game().is_err() {
            self.empty(view, "Deadlock wasn't found", Some(("Choose folder", act(|a| a.choose_game()))));
            return search;
        }
        if self.core.state.mods.is_empty() {
            self.empty(view, "Drop mod files here", Some(("Browse mods", act(|a| a.open_tab(Tab::Browse)))));
            return search;
        }
        let filter = window_text(self.search).to_lowercase();
        let list: Vec<(usize, String, bool)> = self.core.profile().mods.iter().enumerate()
            .filter(|(_, e)| self.core.state.mods.get(&e.id).is_some_and(|m| m.name.to_lowercase().contains(&filter) || m.hero.as_ref().is_some_and(|h| h.to_lowercase().contains(&filter))))
            .map(|(i, e)| (i, e.id.clone(), e.on))
            .collect();
        let row = self.p(ROW);
        self.canvas.clip(view);
        for (n, (pos, id, on)) in list.iter().enumerate() {
            let r = R::new(view.x, view.y + n as i32 * row - self.scroll, view.w, row);
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            let Some(m) = self.core.state.mods.get(id) else { continue };
            let (name, hero) = (m.name.clone(), m.hero.clone());
            self.rows.push((r, id.clone(), *pos));
            if self.hover(r) || self.drag.as_ref().is_some_and(|d| &d.id == id && d.moving) {
                self.canvas.fill(r, PANEL);
            }
            let cy = r.y + row / 2;
            let (i, on) = (id.clone(), *on);
            self.switch(r.x + pad + self.p(2), cy, on, view, act(move |a| {
                let i = i.clone();
                a.edit(move |c| c.set_on(&i, !on));
            }));

            let mut end = r.x + r.w - pad;
            let dots = R::new(end - self.p(26), r.y + self.p(3), self.p(26), row - self.p(6));
            let i = id.clone();
            self.dots(dots, view, act(move |a| a.row_menu(&i)));
            end = dots.x - self.p(8);
            if self.updates.contains_key(id) && !self.pending.contains(id) {
                let bw = self.text_width("Update");
                let b = R::new(end - bw, r.y + self.p(3), bw, row - self.p(6));
                let rad = self.p(4);
                self.canvas.round(b, rad, ACCENT);
                self.canvas.text(b, "Update", Font::Bold, 0x0c1a15, Align::Center);
                let i = id.clone();
                self.hit_in(b, view, act(move |a| a.update_mod(&i)));
                end = b.x - self.p(10);
            }
            if let Some(h) = &hero {
                let hw = self.p(100);
                self.canvas.text(R::new(end - hw, r.y, hw, row), h, Font::Small, DIM, Align::Right);
                end -= hw + self.p(10);
            }
            if self.survey.missing.contains(id) {
                let cw = self.text_width("Files missing");
                let c = R::new(end - cw, r.y, cw, row);
                self.canvas.text(c, "Files missing", Font::Small, BAD, Align::Center);
                self.hit_in(c, view, act(|a| a.alert("This mod's files are gone from the app folder. Delete it and add it again.")));
                end = c.x - self.p(6);
            } else if let Some(others) = self.survey.conflicts.get(id) {
                let cw = self.text_width("Conflict");
                let c = R::new(end - cw, r.y, cw, row);
                self.canvas.text(c, "Conflict", Font::Small, WARN, Align::Center);
                let text = format!("Changes the same files as {}. The higher one wins.", others.join(", "));
                self.hit_in(c, view, act(move |a| a.alert(&text)));
                end = c.x - self.p(6);
            }
            let nx = r.x + pad + self.p(42);
            self.canvas.text(R::new(nx, r.y, end - nx, row), &name, Font::Normal, if on { TEXT } else { DIM }, Align::Left);
        }
        if self.drag.as_ref().is_some_and(|d| d.moving) && filter.is_empty() {
            if let Some((_, y)) = self.drop_target() {
                self.canvas.fill(R::new(view.x + pad, y - 1, view.w - pad * 2, self.p(2)), ACCENT);
            }
        }
        self.scrollbar(view, list.len() as i32 * row);
        search
    }

    fn paint_heroes(&mut self, view: R) {
        let mut heroes: std::collections::BTreeMap<String, Vec<(String, String, bool)>> = Default::default();
        for e in &self.core.profile().mods {
            if let Some(m) = self.core.state.mods.get(&e.id) {
                if let Some(h) = &m.hero {
                    heroes.entry(h.clone()).or_default().push((e.id.clone(), m.name.clone(), e.on));
                }
            }
        }
        if heroes.is_empty() {
            return self.empty(view, "No hero skins yet", Some(("Browse mods", act(|a| a.open_tab(Tab::Browse)))));
        }
        self.canvas.clip(view);
        let pad = self.p(8);
        let (label_w, chip_h, gap) = (self.p(110), self.p(24), self.p(5));
        let mut y = view.y + pad - self.scroll;
        for (hero, mut skins) in heroes {
            skins.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
            let none_on = skins.iter().all(|s| !s.2);
            self.canvas.text(R::new(pad, y, label_w, chip_h), &hero, Font::Bold, TEXT, Align::Left);
            let mut x = pad + label_w;
            let active: Vec<String> = skins.iter().filter(|s| s.2).map(|s| s.0.clone()).collect();
            let default = (String::new(), "Default".to_string(), none_on);
            for (id, name, on) in std::iter::once(default).chain(skins) {
                let cw = self.text_width(&name).min(self.p(240));
                if x + cw > view.w - pad && x > pad + label_w {
                    x = pad + label_w;
                    y += chip_h + gap;
                }
                let r = R::new(x, y, cw, chip_h);
                let rad = self.p(4);
                let hover = self.hover(r);
                self.canvas.round(r, rad, if on { ACCENT } else if hover { HOVER } else { RAISED });
                self.canvas.text(R::new(r.x + self.p(8), r.y, r.w - self.p(16), r.h), &name, Font::Normal, if on { 0x0c1a15 } else { TEXT }, Align::Center);
                let active = active.clone();
                self.hit_in(r, view, act(move |a| {
                    let (id, active) = (id.clone(), active.clone());
                    a.edit(move |c| {
                        if id.is_empty() {
                            active.iter().try_for_each(|i| c.set_on(i, false))
                        } else {
                            c.set_on(&id, true)
                        }
                    });
                }));
                x += cw + gap;
            }
            y += chip_h + gap;
            self.canvas.fill(R::new(pad, y, view.w - pad * 2, 1), LINE);
            y += gap;
        }
        let content = y + self.scroll - view.y;
        self.scrollbar(view, content);
    }

    fn paint_browse(&mut self, body: R) -> Option<R> {
        if self.browse.detail.is_some() {
            self.paint_detail(body);
            return None;
        }
        let (pad, bar, bh, gap) = (self.p(8), self.p(BAR), self.p(26), self.p(6));
        let by = body.y + (bar - bh) / 2;
        let sort_w = self.p(96);
        let drop_w = self.p(120);
        let mut right = body.w - pad - sort_w;
        self.dropdown(R::new(right, by, sort_w, bh), self.browse.sort.label(), act(|a| a.sort_menu()));
        right -= drop_w + gap;
        let hero = self.browse.hero.as_ref().map_or("All heroes".to_string(), |c| c.name.clone());
        self.dropdown(R::new(right, by, drop_w, bh), &hero, act(|a| a.hero_filter_menu()));
        right -= drop_w + gap;
        let category = match (&self.browse.category, self.browse.kind) {
            (_, "Sound") => "Sounds".to_string(),
            (Some(c), _) => c.name.clone(),
            _ => "All mods".to_string(),
        };
        self.dropdown(R::new(right, by, drop_w, bh), &category, act(|a| a.category_menu()));
        let search = R::new(pad, by, right - pad - gap, bh);

        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        if self.browse.items.is_empty() {
            if self.browse.loading {
                self.empty(view, "Loading", None);
            } else if let Some(e) = self.browse.error.clone() {
                self.empty(view, &e, Some(("Retry", act(|a| a.search_store()))));
            } else {
                self.empty(view, "Nothing found", None);
            }
            return Some(search);
        }
        self.canvas.clip(view);
        let row = self.p(53);
        let configs = self.browse.configs;
        for n in 0..self.browse.items.len() {
            let r = R::new(view.x, view.y + n as i32 * row - self.scroll, view.w, row);
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            let item = self.browse.items[n].clone();
            if self.hover(r) {
                self.canvas.fill(r, PANEL);
            }
            let open = item.clone();
            self.hit_in(r, view, act(move |a| a.open_detail(open.clone())));
            let t = R::new(r.x + pad, r.y + self.p(4), self.p(80), self.p(45));
            match item.thumb.as_ref().and_then(|u| self.thumbs.get(u)).and_then(Option::as_ref) {
                Some(img) => self.canvas.image(t.x, t.y, img),
                None => {
                    self.canvas.fill(t, RAISED);
                    if item.mature {
                        self.canvas.text(t, "18+", Font::Small, DIM, Align::Center);
                    }
                }
            }
            let bw = self.p(84);
            let b = R::new(r.x + r.w - pad - bw, r.y + (row - bh) / 2, bw, bh);
            if !configs && self.installed(&item.kind, item.id) {
                self.canvas.text(b, "Installed", Font::Small, ACCENT, Align::Center);
            } else if self.pending.contains(&format!("{}/{}", item.kind, item.id)) {
                self.canvas.text(b, "Installing", Font::Small, DIM, Align::Center);
                // A double-click shouldn't also open the mod's page.
                self.hit_in(b, view, act(|_| {}));
            } else {
                let (kind, id) = (item.kind.clone(), item.id);
                let hover = self.hover(b);
                let rad = self.p(4);
                self.canvas.round(b, rad, if hover { HOVER } else { RAISED });
                self.canvas.text(b, if configs { "Add config" } else { "Install" }, Font::Normal, TEXT, Align::Center);
                self.hit_in(b, view, act(move |a| a.install(kind.clone(), id)));
            }
            let tx = t.x + t.w + self.p(10);
            let tw = b.x - tx - pad;
            self.canvas.text(R::new(tx, r.y + self.p(7), tw, self.p(20)), &item.name, Font::Bold, TEXT, Align::Left);
            let mut info = vec![item.author.clone(), item.category.clone()];
            if item.downloads > 0 {
                info.push(format!("{} downloads", item.downloads));
            } else if item.likes > 0 {
                info.push(format!("{} likes", item.likes));
            }
            info.retain(|s| !s.is_empty());
            self.canvas.text(R::new(tx, r.y + self.p(27), tw, self.p(18)), &info.join(" · "), Font::Small, DIM, Align::Left);
        }
        let mut content = self.browse.items.len() as i32 * row;
        if self.browse.more {
            let label = if self.browse.loading { "Loading" } else { "Load more" };
            let w = self.text_width(label).max(self.p(100));
            let b = R::new(view.x + (view.w - w) / 2, view.y + content - self.scroll + self.p(8), w, bh);
            let rad = self.p(4);
            self.canvas.round(b, rad, RAISED);
            self.canvas.text(b, label, Font::Normal, TEXT, Align::Center);
            if !self.browse.loading {
                self.hit_in(b, view, act(|a| a.load_page()));
            }
            content += bh + self.p(16);
        }
        self.scrollbar(view, content);
        Some(search)
    }

    fn paint_detail(&mut self, body: R) {
        let (pad, bar, bh, gap) = (self.p(8), self.p(BAR), self.p(26), self.p(6));
        let by = body.y + (bar - bh) / 2;
        let Some(d) = &self.browse.detail else { return };
        let item = d.page.as_ref().map_or_else(|| d.item.clone(), |p| p.item.clone());
        let (summary, text) = d.page.as_ref().map_or_else(Default::default, |p| (p.summary.clone(), p.body.clone()));
        let (posts, error, loaded) = (d.posts.clone(), d.error.clone(), d.page.is_some());

        let back = self.text_width("Back").max(self.p(60));
        self.button(R::new(pad, by, back, bh), "Back", false, act(|a| {
            a.browse.detail = None;
            a.scroll = 0;
        }));
        let mut x = pad + back + gap;
        let configs = self.browse.configs;
        let iw = self.p(100);
        if !configs && self.installed(&item.kind, item.id) {
            self.canvas.text(R::new(x, by, iw, bh), "Installed", Font::Normal, ACCENT, Align::Center);
        } else if self.pending.contains(&format!("{}/{}", item.kind, item.id)) {
            self.canvas.text(R::new(x, by, iw, bh), "Installing", Font::Normal, DIM, Align::Center);
        } else {
            let (kind, id) = (item.kind.clone(), item.id);
            self.button(R::new(x, by, iw, bh), if configs { "Add config" } else { "Install" }, true, act(move |a| a.install(kind.clone(), id)));
        }
        x += iw + gap;
        let ow = self.text_width("Open on GameBanana");
        let url = gb::page_url(&item.kind, item.id);
        self.button(R::new(x, by, ow, bh), "Open on GameBanana", false, act(move |_| {
            super::sys::open(&url);
        }));

        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        self.canvas.clip(view);
        let (tx, tw) = (self.p(12), view.w - self.p(24));
        let mut y = view.y + self.p(4) - self.scroll;
        y += self.canvas.paragraph(R::new(tx, y, tw, 0), &item.name, Font::Bold, TEXT) + self.p(2);
        let mut info = format!("{} · {} likes", item.author, item.likes);
        if item.downloads > 0 {
            info.push_str(&format!(" · {} downloads", item.downloads));
        }
        y += self.canvas.paragraph(R::new(tx, y, tw, 0), &info, Font::Small, DIM) + self.p(8);
        if let Some(e) = error {
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), &e, Font::Normal, BAD);
        } else if !loaded {
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), "Loading", Font::Normal, DIM);
        }
        let mut about = summary;
        if !text.is_empty() {
            let mut cut: String = text.chars().take(600).collect();
            if cut.len() < text.len() {
                cut.push('…');
            }
            about = if about.is_empty() { cut } else { format!("{about}\n\n{cut}") };
        }
        if !about.is_empty() {
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), &about, Font::Normal, TEXT) + self.p(12);
        }
        match posts {
            Some(posts) if !posts.is_empty() => {
                self.canvas.fill(R::new(tx, y, tw, 1), LINE);
                y += self.p(8);
                y += self.canvas.paragraph(R::new(tx, y, tw, 0), "Comments", Font::Bold, TEXT) + self.p(6);
                for (who, said) in posts {
                    y += self.canvas.paragraph(R::new(tx, y, tw, 0), &who, Font::Small, ACCENT) + self.p(1);
                    let said: String = said.chars().take(1200).collect();
                    y += self.canvas.paragraph(R::new(tx, y, tw, 0), &said, Font::Normal, TEXT) + self.p(10);
                }
            }
            _ => {}
        }
        let content = y + self.scroll - view.y + self.p(8);
        self.scrollbar(view, content);
    }

    fn paint_perf(&mut self, body: R) {
        let (pad, bar, bh, gap) = (self.p(8), self.p(BAR), self.p(26), self.p(6));
        let by = body.y + (bar - bh) / 2;
        let mut x = pad;
        let w = self.text_width("Add file");
        self.button(R::new(x, by, w, bh), "Add file", false, act(|a| a.add_files()));
        x += w + gap;
        let w = self.text_width("Find online");
        self.button(R::new(x, by, w, bh), "Find online", false, act(|a| {
            a.browse.configs = true;
            a.browse.kind = "Mod";
            a.browse.category = None;
            a.browse.hero = None;
            a.browse.started = true;
            a.open_tab(Tab::Browse);
            a.search_store();
        }));
        x += w + gap;
        if self.core.state.config_on.is_some() {
            let w = self.text_width("Restore original");
            self.button(R::new(x, by, w, bh), "Restore original", false, act(|a| {
                a.edit(|c| c.restore_config());
            }));
        }
        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        if self.core.state.configs.is_empty() {
            return self.empty(view, "Drop a gameinfo.gi config here", None);
        }
        self.canvas.clip(view);
        let row = self.p(ROW);
        let configs = self.core.state.configs.clone();
        for (n, c) in configs.iter().enumerate() {
            let r = R::new(view.x, view.y + n as i32 * row - self.scroll, view.w, row);
            if self.hover(r) {
                self.canvas.fill(r, PANEL);
            }
            let on = self.core.state.config_on.as_deref() == Some(&c.id);
            let outdated = self.survey.outdated.contains(&c.id);
            let id = c.id.clone();
            self.hit_in(r, view, act(move |a| {
                let id = id.clone();
                if on {
                    a.edit(|c| c.restore_config());
                } else if outdated {
                    a.confirm("This config is older than your game version and may not work well. Use it?", "Use", move |a| {
                        let id = id.clone();
                        a.edit(move |c| c.use_config(&id));
                    });
                } else {
                    a.edit(move |c| c.use_config(&id));
                }
            }));
            self.radio(r.x + pad + self.p(4), r.y + row / 2, on);
            let dw = self.text_width("Delete");
            let d = R::new(r.x + r.w - pad - dw, r.y + self.p(3), dw, row - self.p(6));
            let hover = self.hover(d);
            self.canvas.text(d, "Delete", Font::Small, if hover { BAD } else { DIM }, Align::Center);
            let (id, name) = (c.id.clone(), c.name.clone());
            self.hit_in(d, view, act(move |a| {
                let id = id.clone();
                a.confirm(&format!("Delete config \"{name}\"?"), "Delete", move |a| {
                    let id = id.clone();
                    a.edit(move |c| c.delete_config(&id));
                });
            }));
            let mut end = d.x - self.p(8);
            if outdated {
                let ow = self.text_width("Outdated");
                self.canvas.text(R::new(end - ow, r.y, ow, row), "Outdated", Font::Small, WARN, Align::Center);
                end -= ow + self.p(8);
            }
            let nx = r.x + pad + self.p(26);
            self.canvas.text(R::new(nx, r.y, end - nx, row), &c.name, Font::Normal, TEXT, Align::Left);
        }
        self.scrollbar(view, configs.len() as i32 * row);
    }

    /// The menu's rectangle and how many items go in each column.
    fn menu_layout(&self, m: &super::Menu) -> (R, usize) {
        let row = self.p(24);
        let widest = m.items.iter().map(|i| self.canvas.width(&i.0, Font::Normal)).max().unwrap_or(0);
        let fit = ((self.canvas.h - self.p(16)) / row).max(1) as usize;
        let per = fit.min(m.items.len()).max(1);
        let cols = m.items.len().div_ceil(per).max(1) as i32;
        let cw = (widest + self.p(34)).clamp(self.p(110), (self.canvas.w - self.p(16)) / cols);
        let (w, h) = (cw * cols, per as i32 * row + self.p(8));
        let x = m.x.min(self.canvas.w - w - self.p(4)).max(self.p(4));
        let y = m.y.min(self.canvas.h - h - self.p(4)).max(self.p(4));
        (R::new(x, y, w, h), per)
    }

    pub fn menu_contains(&self, m: &super::Menu, x: i32, y: i32) -> bool {
        self.menu_layout(m).0.has(x, y)
    }

    fn paint_menu(&mut self) {
        let Some(m) = &self.menu else { return };
        let (r, per) = self.menu_layout(m);
        let items = m.items.clone();
        let rad = self.p(6);
        self.canvas.round(R::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), rad, 0x444955);
        self.canvas.round(r, rad, PANEL);
        // Swallow clicks on the menu's own padding.
        self.hit(r, act(|_| {}));
        let row = self.p(24);
        let cw = r.w / items.len().div_ceil(per).max(1) as i32;
        for (i, (label, checked, f)) in items.into_iter().enumerate() {
            let ir = R::new(r.x + (i / per) as i32 * cw, r.y + self.p(4) + (i % per) as i32 * row, cw, row);
            if ir.has(self.mouse.0, self.mouse.1) {
                self.canvas.fill(R::new(ir.x + self.p(3), ir.y, ir.w - self.p(6), ir.h), HOVER);
            }
            if checked {
                let d = self.p(6);
                self.canvas.round(R::new(ir.x + self.p(10), ir.y + (row - d) / 2, d, d), d, ACCENT);
            }
            self.canvas.text(R::new(ir.x + self.p(22), ir.y, ir.w - self.p(28), row), &label, Font::Normal, TEXT, Align::Left);
            self.hit(ir, f);
        }
    }

    fn paint_dialog(&mut self) {
        let input = self.input;
        let Some(d) = &self.dialog else { return self.place_edit(input, None) };
        let (text, has_input) = (d.text.clone(), d.input.is_some());
        let labels: Vec<String> = d.buttons.iter().map(|b| b.0.clone()).collect();
        self.canvas.dim();
        // Nothing behind a dialog can be clicked.
        self.hits.clear();
        self.rows.clear();
        let w = self.p(380).min(self.canvas.w - self.p(32));
        let inner = w - self.p(28);
        let measured = self.canvas.paragraph(R::new(0, -100_000, inner, 0), &text, Font::Normal, TEXT);
        let extra = if has_input { self.p(36) } else { 0 };
        let h = measured + extra + self.p(68);
        let r = R::new((self.canvas.w - w) / 2, (self.canvas.h - h) / 2, w, h);
        let rad = self.p(8);
        self.canvas.round(R::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), rad, 0x444955);
        self.canvas.round(r, rad, PANEL);
        self.canvas.paragraph(R::new(r.x + self.p(14), r.y + self.p(14), inner, 0), &text, Font::Normal, TEXT);
        let field = has_input.then(|| R::new(r.x + self.p(14), r.y + self.p(20) + measured, inner, self.p(28)));
        let shown = unsafe { IsWindowVisible(input) != 0 };
        self.place_edit(input, field);
        if has_input && !shown {
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(input) };
        }
        let mut x = r.x + r.w - self.p(14);
        for (i, label) in labels.iter().enumerate().rev() {
            let bw = self.text_width(label).max(self.p(76));
            x -= bw;
            self.button(R::new(x, r.y + r.h - self.p(38), bw, self.p(26)), label, i == 0, act(move |a| a.press(i)));
            x -= self.p(8);
        }
    }
}
