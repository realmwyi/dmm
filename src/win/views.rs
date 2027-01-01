//! Drawing each screen. Every clickable thing is registered as it is drawn.
use super::gfx::*;
use super::downloads::Phase;
use super::{act, sys, window_text, Act, App, Tab};
use dmm::gamebanana as gb;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TOP: i32 = 40;
const BAR: i32 = 36;
const STATUS: i32 = 22;
const ROW: i32 = 28;

impl App {
    pub fn p(&self, v: i32) -> i32 {
        self.canvas.px(v)
    }

    pub fn hover(&self, r: R) -> bool {
        r.has(self.mouse.0, self.mouse.1) && self.menu.is_none() && self.drag.is_none()
    }

    fn hit(&mut self, r: R, f: Act) {
        self.hits.push((r, f));
    }

    /// Registers a click area only where it is visible inside the list.
    pub fn hit_in(&mut self, r: R, view: R, f: Act) {
        let y0 = r.y.max(view.y);
        let y1 = (r.y + r.h).min(view.y + view.h);
        if y1 > y0 {
            self.hit(R::new(r.x, y0, r.w, y1 - y0), f);
        }
    }

    pub fn text_width(&self, s: &str) -> i32 {
        self.canvas.width(s, Font::Normal) + self.p(20)
    }

    pub fn button(&mut self, r: R, label: &str, primary: bool, f: Act) {
        let hover = self.hover(r);
        let bg = match (primary, hover) {
            (true, false) => th().accent,
            (true, true) => th().accent_hover,
            (false, false) => th().raised,
            (false, true) => th().hover,
        };
        let rad = self.p(4);
        self.canvas.round(r, rad, bg);
        self.canvas.text(r, label, if primary { Font::Bold } else { Font::Normal }, if primary { th().on_accent } else { th().text }, Align::Center);
        self.hit(r, f);
    }

    /// A button with a small down arrow.
    fn dropdown(&mut self, r: R, label: &str, f: Act) {
        let bg = if self.hover(r) { th().hover } else { th().raised };
        let rad = self.p(4);
        self.canvas.round(r, rad, bg);
        self.canvas.text(R::new(r.x + self.p(9), r.y, r.w - self.p(26), r.h), label, Font::Normal, th().text, Align::Left);
        self.arrow(r.x + r.w - self.p(11), r.y + r.h / 2 - self.p(1), th().dim);
        self.hit(r, f);
    }

    fn arrow(&mut self, cx: i32, cy: i32, color: u32) {
        for i in 0..self.p(4) {
            let half = self.p(4) - i;
            self.canvas.fill(R::new(cx - half, cy + i, half * 2, 1), color);
        }
    }

    pub fn dots(&mut self, r: R, view: R, f: Act) {
        if self.hover(r) {
            let rad = self.p(4);
            self.canvas.round(r, rad, th().raised);
        }
        let d = self.p(3);
        for i in -1..=1 {
            self.canvas.round(R::new(r.x + r.w / 2 + i * self.p(5) - d / 2, r.y + r.h / 2 - d / 2, d, d), d, th().dim);
        }
        self.hit_in(r, view, f);
    }

    pub fn switch(&mut self, x: i32, cy: i32, on: bool, view: R, f: Act) {
        let (w, h) = (self.p(28), self.p(15));
        let r = R::new(x, cy - h / 2, w, h);
        self.canvas.round(r, h, if on { th().accent } else { th().off });
        let k = h - self.p(4);
        let kx = if on { r.x + w - k - self.p(2) } else { r.x + self.p(2) };
        self.canvas.round(R::new(kx, r.y + self.p(2), k, k), k, if on { 0xffffff } else { th().bg });
        self.hit_in(R::new(x - self.p(4), r.y - self.p(5), w + self.p(8), h + self.p(10)), view, f);
    }

    fn radio(&mut self, x: i32, cy: i32, on: bool) {
        let d = self.p(13);
        self.canvas.round(R::new(x, cy - d / 2, d, d), d, if on { th().accent } else { th().off });
        let i = self.p(if on { 5 } else { 9 });
        self.canvas.round(R::new(x + (d - i) / 2, cy - i / 2, i, i), i, if on { 0xffffff } else { th().bg });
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
            self.canvas.round(r, rad, th().raised);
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

    pub fn empty(&mut self, view: R, text: &str, button: Option<(&str, Act)>) {
        let y = view.y + view.h / 2 - self.p(30);
        self.canvas.text(R::new(view.x, y, view.w, self.p(20)), text, Font::Normal, th().dim, Align::Center);
        if let Some((label, f)) = button {
            let w = self.text_width(label).max(self.p(90));
            self.button(R::new(view.x + (view.w - w) / 2, y + self.p(28), w, self.p(26)), label, false, f);
        }
    }

    /// Clamps the scroll position and draws a thin bar.
    pub fn scrollbar(&mut self, view: R, content: i32) {
        self.max_scroll = (content - view.h).max(0);
        if self.scroll > self.max_scroll {
            self.scroll = self.max_scroll;
            self.redraw();
        }
        if self.max_scroll > 0 {
            let h = (view.h as i64 * view.h as i64 / content as i64).max(self.p(20) as i64) as i32;
            let y = view.y + ((view.h - h) as i64 * self.scroll as i64 / self.max_scroll as i64) as i32;
            self.canvas.fill(R::new(view.x + view.w - self.p(4), y, self.p(3), h), th().off);
        }
    }

    pub fn paint(&mut self) {
        self.hits.clear();
        self.rows.clear();
        let (w, h) = (self.canvas.w, self.canvas.h);
        self.canvas.unclip();
        self.canvas.fill(R::new(0, 0, w, h), th().bg);

        // Top bar: tabs, profile, settings, play.
        let top = self.p(TOP);
        self.canvas.fill(R::new(0, 0, w, top), th().panel);
        self.canvas.fill(R::new(0, top - 1, w, 1), th().line);
        let mut x = self.p(6);
        for (tab, label) in [(Tab::Mods, "Mods"), (Tab::Heroes, "Heroes"), (Tab::Browse, "Browse"), (Tab::Perf, "Configs"), (Tab::Aim, "Crosshair"), (Tab::Downloads, "Downloads")] {
            let count = if tab == Tab::Downloads { self.active_downloads() } else { 0 };
            let label = &if count > 0 { format!("{label} ({count})") } else { label.to_string() };
            let tw = self.text_width(label) + self.p(4);
            let r = R::new(x, 0, tw, top - 1);
            let on = self.tab == tab;
            self.canvas.text(r, label, if on { Font::Bold } else { Font::Normal }, if on || self.hover(r) { th().text } else { th().dim }, Align::Center);
            if on {
                self.canvas.fill(R::new(x + self.p(8), top - self.p(3), tw - self.p(16), self.p(2)), th().accent);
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
        let lit = self.tab == Tab::Settings || self.hover(more);
        self.canvas.cog(more.x + more.w / 2, more.y + more.h / 2, self.canvas.px(16), if lit { th().text } else { th().dim });
        self.hit(more, act(|a| a.open_tab(Tab::Settings)));
        let name = self.core.profile().name.clone();
        let pw = (self.canvas.width(&name, Font::Normal) + self.p(36)).clamp(self.p(90), self.p(200)).min(more.x - x - self.p(10));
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
            Tab::Aim => {
                self.paint_aim(body);
                None
            }
            Tab::Downloads => {
                self.paint_downloads(body);
                None
            }
            Tab::Settings => {
                self.paint_settings(body);
                None
            }
        };
        self.canvas.unclip();

        // Status line.
        let sr = R::new(0, h - status_h, w, status_h);
        self.canvas.fill(sr, th().panel);
        self.canvas.fill(R::new(0, sr.y, w, 1), th().line);
        let text = R::new(self.p(10), sr.y, w - self.p(20), status_h);
        match self.working() {
            Some(s) => self.canvas.text(text, &s, Font::Small, th().accent, Align::Left),
            None => self.canvas.text(text, &self.status, Font::Small, th().dim, Align::Left),
        }
        if self.survey.running {
            self.canvas.text(text, "Deadlock is running: changes paused", Font::Small, th().warn, Align::Right);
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

        if !self.survey.unknown.is_empty() {
            let n = R::new(pad, view.y, body.w - pad * 2, self.p(28));
            let rad = self.p(4);
            self.canvas.round(n, rad, th().warn_bg);
            let label = format!("{}: {}", if self.survey.managed { "Mods from another manager" } else { "Mods already in the game folder" }, self.survey.unknown.len());
            self.canvas.text(R::new(n.x + pad, n.y, n.w, n.h), &label, Font::Normal, th().warn, Align::Left);
            let all = if self.survey.managed { "Copy to library" } else { "Add all" };
            let bw = self.text_width(all);
            self.button(R::new(n.x + n.w - bw - self.p(3), n.y + self.p(3), bw, self.p(22)), all, false, act(|a| a.take_over()));
            view.y += self.p(32);
            view.h -= self.p(32);
        }

        if self.core.game().is_err() {
            self.empty(view, "Deadlock wasn't found", Some(("Choose folder", act(|a| a.choose_game()))));
            return search;
        }
        if self.core.state.mods.is_empty() && self.survey.unknown.is_empty() {
            self.empty(view, "Drop mod files here", Some(("Browse mods", act(|a| a.open_tab(Tab::Browse)))));
            return search;
        }
        let filter = window_text(self.search).to_lowercase();
        let list: Vec<(usize, String, bool)> = self.core.profile().mods.iter().enumerate()
            .filter(|(_, e)| self.core.state.mods.get(&e.id).is_some_and(|m| m.name.to_lowercase().contains(&filter) || m.hero.as_ref().is_some_and(|h| h.to_lowercase().contains(&filter))))
            .map(|(i, e)| (i, e.id.clone(), e.on))
            .collect();
        let detailed = self.core.state.settings.detailed;
        let row = self.p(if detailed { 46 } else { ROW });
        let paks = self.core.pak_numbers();
        self.canvas.clip(view);
        // Mods already in the game that the library doesn't know come first.
        let strange: Vec<(usize, String, String)> = self.survey.unknown.iter().enumerate().map(|(n, u)| (n, u.known.as_ref().map_or(format!("Unknown: {}", u.guess), |k| k.name.clone()), u.pak.clone())).filter(|(_, g, p)| format!("{g} {p}").to_lowercase().contains(&filter)).collect();
        for (line, (n, guess, pak)) in strange.iter().enumerate() {
            let r = R::new(view.x, view.y + line as i32 * row - self.scroll, view.w, row);
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            if self.hover(r) {
                self.canvas.fill(r, th().panel);
            }
            let (n, cy) = (*n, r.y + row / 2);
            let icon = R::new(r.x, r.y, pad + self.p(36), row);
            let color = if self.hover(icon) { th().text } else { th().warn };
            self.canvas.info(r.x + pad + self.p(16), cy, color, th().bg);
            self.hit_in(r, view, act(move |a| a.explain_unknown(n)));
            let (bh, mut end) = (self.p(ROW - 6), r.x + r.w - pad);
            if !self.survey.managed {
                let w = self.text_width("Add");
                let b = R::new(end - w, cy - bh / 2, w, bh);
                let rad = self.p(4);
                let bg = if self.hover(b) { th().hover } else { th().raised };
                self.canvas.round(b, rad, bg);
                self.canvas.text(b, "Add", Font::Normal, th().text, Align::Center);
                self.hit_in(b, view, act(move |a| a.add_unknown(n)));
                end = b.x - self.p(10);
            }
            let label = if self.survey.unknown[n].known.is_some() { "Rename" } else { "Name" };
            let w = self.text_width("Rename");
            let b = R::new(end - w, cy - bh / 2, w, bh);
            let color = if self.hover(b) { th().text } else { th().dim };
            self.canvas.text(b, label, Font::Small, color, Align::Center);
            self.hit_in(b, view, act(move |a| a.name_one(n)));
            end = b.x - self.p(6);
            self.canvas.text(R::new(end - self.p(50), r.y, self.p(50), row), pak, Font::Small, th().dim, Align::Right);
            end -= self.p(60);
            let nx = r.x + pad + self.p(42);
            self.canvas.text(R::new(nx, r.y, end - nx, row), guess, Font::Normal, th().text, Align::Left);
        }
        let skip = strange.len() as i32;
        for (n, (pos, id, on)) in list.iter().enumerate() {
            let r = R::new(view.x, view.y + (skip + n as i32) * row - self.scroll, view.w, row);
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            let Some(m) = self.core.state.mods.get(id) else { continue };
            let (name, hero) = (m.name.clone(), m.hero.clone());
            let second = detailed.then(|| match m.about.trim() {
                "" => m.units.iter().filter(|u| u.on).map(|u| u.label.as_str()).collect::<Vec<_>>().join(", "),
                about => about.to_string(),
            });
            self.rows.push((r, id.clone(), *pos));
            if self.hover(r) || self.drag.as_ref().is_some_and(|d| &d.id == id && d.moving) {
                self.canvas.fill(r, th().panel);
            }
            let cy = r.y + row / 2;
            let (i, on) = (id.clone(), *on);
            self.switch(r.x + pad + self.p(2), cy, on, view, act(move |a| {
                let i = i.clone();
                a.edit(move |c| c.set_on(&i, !on));
            }));

            let mut end = r.x + r.w - pad;
            let (bh, by) = (self.p(ROW - 6), cy - self.p(ROW - 6) / 2);
            let dots = R::new(end - self.p(26), by, self.p(26), bh);
            let i = id.clone();
            self.dots(dots, view, act(move |a| a.row_menu(&i)));
            end = dots.x - self.p(8);
            // The file it is in the game folder: pak03_dir.vpk.
            let pw = self.p(50);
            if let Some(n) = paks.get(id) {
                let label = format!("pak{:02}{}", n[0], if n.len() > 1 { format!(" +{}", n.len() - 1) } else { String::new() });
                self.canvas.text(R::new(end - pw, r.y, pw, row), &label, Font::Small, th().dim, Align::Right);
            }
            end -= pw + self.p(10);
            if self.updates.contains_key(id) && !self.pending.contains(id) {
                let bw = self.text_width("Update");
                let b = R::new(end - bw, by, bw, bh);
                let rad = self.p(4);
                self.canvas.round(b, rad, th().accent);
                self.canvas.text(b, "Update", Font::Bold, th().on_accent, Align::Center);
                let i = id.clone();
                self.hit_in(b, view, act(move |a| a.update_mod(&i)));
                end = b.x - self.p(10);
            }
            if let Some(h) = &hero {
                let hw = self.p(100);
                self.canvas.text(R::new(end - hw, r.y, hw, row), h, Font::Small, th().dim, Align::Right);
                end -= hw + self.p(10);
            }
            if self.survey.missing.contains(id) {
                let cw = self.text_width("Files missing");
                let c = R::new(end - cw, r.y, cw, row);
                self.canvas.text(c, "Files missing", Font::Small, th().bad, Align::Center);
                self.hit_in(c, view, act(|a| a.alert("This mod's files are gone from the app folder. Delete it and add it again.")));
                end = c.x - self.p(6);
            } else if self.survey.conflicts.contains_key(id) {
                let cw = self.text_width("Conflict");
                let c = R::new(end - cw, r.y, cw, row);
                if self.hover(c) && view.has(self.mouse.0, self.mouse.1) {
                    self.canvas.glow(c, "Conflict", Font::Small, th().warn);
                } else {
                    self.canvas.text(c, "Conflict", Font::Small, th().warn, Align::Center);
                }
                let i = id.clone();
                self.hit_in(c, view, act(move |a| a.explain_conflict(&i)));
                end = c.x - self.p(6);
            }
            let nx = r.x + pad + self.p(42);
            let color = if on { th().text } else { th().dim };
            match second {
                Some(s) => {
                    self.canvas.text(R::new(nx, r.y + self.p(5), end - nx, self.p(19)), &name, Font::Bold, color, Align::Left);
                    self.canvas.text(R::new(nx, r.y + self.p(23), end - nx, self.p(17)), &s, Font::Small, th().dim, Align::Left);
                }
                None => self.canvas.text(R::new(nx, r.y, end - nx, row), &name, Font::Normal, color, Align::Left),
            }
        }
        if self.drag.as_ref().is_some_and(|d| d.moving) && filter.is_empty() {
            if let Some((_, y)) = self.drop_target() {
                self.canvas.fill(R::new(view.x + pad, y - 1, view.w - pad * 2, self.p(2)), th().accent);
            }
        }
        self.scrollbar(view, (skip + list.len() as i32) * row);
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
            self.canvas.text(R::new(pad, y, label_w, chip_h), &hero, Font::Bold, th().text, Align::Left);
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
                self.canvas.round(r, rad, if on { th().accent } else if hover { th().hover } else { th().raised });
                self.canvas.text(R::new(r.x + self.p(8), r.y, r.w - self.p(16), r.h), &name, Font::Normal, if on { th().on_accent } else { th().text }, Align::Center);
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
            self.canvas.fill(R::new(pad, y, view.w - pad * 2, 1), th().line);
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
                self.canvas.fill(r, th().panel);
            }
            let open = item.clone();
            self.hit_in(r, view, act(move |a| a.open_detail(open.clone())));
            let t = R::new(r.x + pad, r.y + self.p(4), self.p(80), self.p(45));
            match item.thumb.as_ref().and_then(|u| self.thumbs.get(u)).and_then(Option::as_ref) {
                Some(img) => self.canvas.image(t.x, t.y, img),
                None => {
                    self.canvas.fill(t, th().raised);
                    if item.mature {
                        self.canvas.text(t, "18+", Font::Small, th().dim, Align::Center);
                    }
                }
            }
            let bw = self.p(92);
            let b = R::new(r.x + r.w - pad - bw, r.y + (row - bh) / 2, bw, bh);
            if !configs && self.installed(&item.kind, item.id) {
                self.canvas.text(b, "Installed", Font::Small, th().accent, Align::Center);
            } else if self.pending.contains(&format!("{}/{}", item.kind, item.id)) {
                self.canvas.text(b, "Installing", Font::Small, th().dim, Align::Center);
                // A double-click shouldn't also open the mod's page.
                self.hit_in(b, view, act(|_| {}));
            } else {
                let (kind, id) = (item.kind.clone(), item.id);
                self.install_button(b, view, kind, id, configs, false);
            }
            let tx = t.x + t.w + self.p(10);
            let tw = b.x - tx - pad;
            self.canvas.text(R::new(tx, r.y + self.p(7), tw, self.p(20)), &item.name, Font::Bold, th().text, Align::Left);
            let mut info = vec![item.author.clone(), item.category.clone()];
            if item.downloads > 0 {
                info.push(format!("{} downloads", item.downloads));
            } else if item.likes > 0 {
                info.push(format!("{} likes", item.likes));
            }
            info.retain(|s| !s.is_empty());
            let info = info.join(" · ");
            let line = R::new(tx, r.y + self.p(27), tw, self.p(18));
            self.canvas.text(line, &info, Font::Small, th().dim, Align::Left);
            let iw = self.canvas.width(&info, Font::Small) + self.p(12);
            let (when, old) = age_label(&item);
            self.canvas.text(R::new(line.x + iw, line.y, line.w - iw, line.h), &when, Font::Small, if old { th().warn } else { th().dim }, Align::Left);
        }
        let mut content = self.browse.items.len() as i32 * row;
        if self.browse.more {
            let label = if self.browse.loading { "Loading" } else { "Load more" };
            let w = self.text_width(label).max(self.p(100));
            let b = R::new(view.x + (view.w - w) / 2, view.y + content - self.scroll + self.p(8), w, bh);
            let rad = self.p(4);
            self.canvas.round(b, rad, th().raised);
            self.canvas.text(b, label, Font::Normal, th().text, Align::Center);
            if !self.browse.loading {
                self.hit_in(b, view, act(|a| a.load_page()));
            }
            content += bh + self.p(16);
        }
        self.scrollbar(view, content);
        Some(search)
    }

    /// "Install", with an arrow for the other ways to do it.
    fn install_button(&mut self, r: R, view: R, kind: String, id: u64, config: bool, primary: bool) {
        let rad = self.p(4);
        let arrow = if config { 0 } else { self.p(24) };
        let (main, side) = (R::new(r.x, r.y, r.w - arrow, r.h), R::new(r.x + r.w - arrow, r.y, arrow, r.h));
        let (bg, lit, ink) = if primary { (th().accent, th().accent_hover, th().on_accent) } else { (th().raised, th().hover, th().text) };
        self.canvas.round(r, rad, bg);
        for part in [main, side] {
            if part.w > 0 && self.hover(part) {
                self.canvas.round(part, rad, lit);
            }
        }
        self.canvas.text(main, if config { "Add config" } else { "Install" }, if primary { Font::Bold } else { Font::Normal }, ink, Align::Center);
        let k = kind.clone();
        let on = dmm::model::Place { profile: None, on: true };
        self.hit_in(main, view, act(move |a| a.install(k.clone(), id, on.clone())));
        if arrow > 0 {
            self.canvas.fill(R::new(side.x, side.y + self.p(5), 1, side.h - self.p(10)), th().off);
            self.arrow(side.x + side.w / 2, side.y + side.h / 2 - self.p(1), ink);
            self.hit_in(side, view, act(move |a| a.install_menu(kind.clone(), id)));
        }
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
            self.canvas.text(R::new(x, by, iw, bh), "Installed", Font::Normal, th().accent, Align::Center);
        } else if self.pending.contains(&format!("{}/{}", item.kind, item.id)) {
            self.canvas.text(R::new(x, by, iw, bh), "Installing", Font::Normal, th().dim, Align::Center);
        } else {
            let (kind, id) = (item.kind.clone(), item.id);
            self.install_button(R::new(x, by, iw, bh), body, kind, id, configs, true);
        }
        x += iw + gap;
        let ow = self.text_width("Open on GameBanana");
        let url = gb::page_url(&item.kind, item.id);
        self.button(R::new(x, by, ow, bh), "Open on GameBanana", false, act(move |_| {
            sys::open(&url);
        }));

        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        self.canvas.clip(view);
        let (tx, tw) = (self.p(12), view.w - self.p(24));
        let mut y = view.y + self.p(4) - self.scroll;
        y += self.canvas.paragraph(R::new(tx, y, tw, 0), &item.name, Font::Bold, th().text) + self.p(2);
        let mut info = format!("{} · {} likes", item.author, item.likes);
        if item.downloads > 0 {
            info.push_str(&format!(" · {} downloads", item.downloads));
        }
        y += self.canvas.paragraph(R::new(tx, y, tw, 0), &info, Font::Small, th().dim) + self.p(2);
        let (when, old) = age_label(&item);
        y += self.canvas.paragraph(R::new(tx, y, tw, 0), &when, Font::Small, if old { th().warn } else { th().dim }) + self.p(8);
        if let Some(e) = error {
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), &e, Font::Normal, th().bad);
        } else if !loaded {
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), "Loading", Font::Normal, th().dim);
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
            y += self.canvas.paragraph(R::new(tx, y, tw, 0), &about, Font::Normal, th().text) + self.p(12);
        }
        match posts {
            Some(posts) if !posts.is_empty() => {
                self.canvas.fill(R::new(tx, y, tw, 1), th().line);
                y += self.p(8);
                y += self.canvas.paragraph(R::new(tx, y, tw, 0), "Comments", Font::Bold, th().text) + self.p(6);
                for (who, said) in posts {
                    y += self.canvas.paragraph(R::new(tx, y, tw, 0), &who, Font::Small, th().accent) + self.p(1);
                    let said: String = said.chars().take(1200).collect();
                    y += self.canvas.paragraph(R::new(tx, y, tw, 0), &said, Font::Normal, th().text) + self.p(10);
                }
            }
            _ => {}
        }
        let content = y + self.scroll - view.y + self.p(8);
        self.scrollbar(view, content);
    }

    fn paint_downloads(&mut self, view: R) {
        if self.downloads.is_empty() {
            return self.empty(view, "No downloads yet", Some(("Browse mods", act(|a| a.open_tab(Tab::Browse)))));
        }
        self.canvas.clip(view);
        let (pad, row, bh) = (self.p(8), self.p(46), self.p(24));
        let over = self.downloads.iter().any(|d| !d.active());
        // Newest first.
        for n in (0..self.downloads.len()).rev() {
            let d = &self.downloads[n];
            let r = R::new(view.x, view.y + (self.downloads.len() - 1 - n) as i32 * row - self.scroll, view.w, row);
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            let (name, active, paused, can_pause) = (d.name.clone(), d.active(), d.paused(), d.can_pause());
            let (done, total) = (d.done, d.total);
            use dmm::util::size as show;
            let size = format!("{} of {}", show(done), show(total));
            let (line, color) = match &d.phase {
                _ if d.held() => ("Waiting for Deadlock to close".to_string(), th().warn),
                _ if paused => (format!("Paused, {size}"), th().warn),
                Phase::Waiting => ("Waiting".to_string(), th().dim),
                Phase::Running if d.speed > 0 => (format!("{size}, {}/s", show(d.speed)), th().dim),
                Phase::Running => (size, th().dim),
                Phase::Unpacking => ("Unpacking".to_string(), th().dim),
                Phase::Done => (format!("Done, {}", show(total)), th().accent),
                Phase::Failed(e) => (e.clone(), if e == super::downloads::CANCELLED { th().dim } else { th().bad }),
            };
            let mut end = r.x + r.w - pad;
            if active {
                let w = self.text_width("Cancel");
                end -= w;
                let b = R::new(end, r.y + (row - bh) / 2, w, bh);
                self.button(b, "Cancel", false, act(move |a| a.cancel_download(n)));
                if can_pause {
                    let w = self.text_width("Resume");
                    end -= w + self.p(6);
                    let b = R::new(end, b.y, w, bh);
                    self.button(b, if paused { "Resume" } else { "Pause" }, false, act(move |a| a.pause_download(n)));
                }
            }
            let (x, w) = (pad + self.p(4), end - pad - self.p(16));
            self.canvas.text(R::new(x, r.y + self.p(4), w / 2, self.p(20)), &name, Font::Normal, th().text, Align::Left);
            self.canvas.text(R::new(x + w / 2, r.y + self.p(4), w - w / 2, self.p(20)), &line, Font::Small, color, Align::Right);
            if active {
                let bar = R::new(x, r.y + self.p(30), w, self.p(4));
                self.canvas.round(bar, self.canvas.px(2), th().raised);
                let filled = (w as u64 * done.min(total) / total.max(1)) as i32;
                if filled > 0 {
                    self.canvas.round(R::new(filled.min(w) - filled + x, bar.y, filled, bar.h), self.canvas.px(2), if paused { th().warn } else { th().accent });
                }
            }
        }
        let mut content = self.downloads.len() as i32 * row;
        if over {
            let w = self.text_width("Clear finished");
            let b = R::new(view.x + view.w - pad - w, view.y + content - self.scroll + self.p(6), w, bh);
            self.button(b, "Clear finished", false, act(|a| a.downloads.retain(|d| d.active())));
            content += bh + self.p(12);
        }
        self.scrollbar(view, content);
    }

    fn paint_settings(&mut self, view: R) {
        let s = self.core.state.settings.clone();
        let game = self.core.state.game.as_ref().map_or("Not found".to_string(), |g| g.display().to_string());
        let data = self.core.data.display().to_string();
        // (label, value or dropdown, button)
        let mut rows: Vec<(&str, String, bool, Option<&str>, Act)> = vec![
            ("Theme", th().name.to_string(), true, None, act(|a| a.theme_menu())),
            ("Mod list", if s.detailed { "Detailed" } else { "Compact" }.to_string(), true, None, act(|a| a.view_menu())),
            ("Speed limit", super::actions::limit_label(s.limit_kb), true, None, act(|a| a.limit_menu())),
            ("Game folder", game, false, Some("Change"), act(|a| a.choose_game())),
            ("App folder", data, false, Some("Open"), act(|a| {
                sys::open(&a.core.data);
            })),
        ];
        if !self.dmm_dirs.is_empty() {
            rows.push(("Import", "Deadlock Mod Manager".into(), false, Some("Import"), act(|a| a.import_dmm())));
        }
        rows.push(("Version", env!("CARGO_PKG_VERSION").to_string(), false, None, act(|_| {})));
        let (row, label_w, bh) = (self.p(36), self.p(110), self.p(26));
        let x = self.p(16);
        for (n, (label, value, drop, button, f)) in rows.into_iter().enumerate() {
            let y = view.y + self.p(8) + n as i32 * row;
            self.canvas.text(R::new(x, y, label_w, bh), label, Font::Normal, th().dim, Align::Left);
            let vx = x + label_w;
            if drop {
                self.dropdown(R::new(vx, y, self.p(130), bh), &value, f);
                continue;
            }
            let mut end = view.w - x;
            if let Some(b) = button {
                let w = self.text_width(b).max(self.p(70));
                end -= w;
                self.button(R::new(end, y, w, bh), b, false, f);
                end -= self.p(10);
            }
            self.canvas.text(R::new(vx, y, end - vx, bh), &value, Font::Normal, th().text, Align::Left);
        }
        self.scrollbar(view, 0);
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
        if self.core.state.config_on.is_some() || self.survey.custom_base {
            let w = self.text_width("Restore original");
            self.button(R::new(x, by, w, bh), "Restore original", false, act(|a| {
                a.restore_original();
            }));
        }
        let strange = self.core.state.config_on.is_none() && self.survey.custom_base;
        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        if self.core.state.configs.is_empty() && !strange {
            return self.empty(view, "Drop a gameinfo.gi config here", None);
        }
        self.canvas.clip(view);
        let row = self.p(ROW);
        let configs = self.core.state.configs.clone();
        if strange {
            let r = R::new(view.x, view.y - self.scroll, view.w, row);
            if self.hover(r) {
                self.canvas.fill(r, th().panel);
            }
            self.canvas.info(r.x + pad + self.p(10), r.y + row / 2, th().warn, th().bg);
            self.hit_in(r, view, act(|a| a.alert("Your gameinfo.gi has settings that aren't Valve's, from before this app. It's in use and wasn't changed. Add it to give it a name.")));
            let w = self.text_width("Add");
            let b = R::new(r.x + r.w - pad - w, r.y + self.p(3), w, row - self.p(6));
            let rad = self.p(4);
            let bg = if self.hover(b) { th().hover } else { th().raised };
            self.canvas.round(b, rad, bg);
            self.canvas.text(b, "Add", Font::Normal, th().text, Align::Center);
            self.hit_in(b, view, act(|a| a.name_config()));
            let nx = r.x + pad + self.p(26);
            self.canvas.text(R::new(nx, r.y, b.x - nx - pad, row), "Unknown config, in use", Font::Normal, th().text, Align::Left);
        }
        let skip = strange as i32;
        for (n, c) in configs.iter().enumerate() {
            let r = R::new(view.x, view.y + (skip + n as i32) * row - self.scroll, view.w, row);
            if self.hover(r) {
                self.canvas.fill(r, th().panel);
            }
            let on = self.core.state.config_on.as_deref() == Some(&c.id);
            let outdated = self.survey.outdated.contains(&c.id);
            let id = c.id.clone();
            self.hit_in(r, view, act(move |a| {
                if on {
                    a.restore_original();
                } else {
                    a.use_config(&id, outdated);
                }
            }));
            self.radio(r.x + pad + self.p(4), r.y + row / 2, on);
            let dw = self.text_width("Delete");
            let d = R::new(r.x + r.w - pad - dw, r.y + self.p(3), dw, row - self.p(6));
            let hover = self.hover(d);
            self.canvas.text(d, "Delete", Font::Small, if hover { th().bad } else { th().dim }, Align::Center);
            let (id, name) = (c.id.clone(), c.name.clone());
            self.hit_in(d, view, act(move |a| {
                let id = id.clone();
                a.confirm(&format!("Delete config \"{name}\"?"), "Delete", move |a| {
                    let id = id.clone();
                    a.edit(move |c| c.delete_config(&id));
                });
            }));
            let mut end = d.x - self.p(4);
            let rw = self.text_width("Rename");
            let b = R::new(end - rw, d.y, rw, d.h);
            let color = if self.hover(b) { th().text } else { th().dim };
            self.canvas.text(b, "Rename", Font::Small, color, Align::Center);
            let (id, name) = (c.id.clone(), c.name.clone());
            self.hit_in(b, view, act(move |a| a.rename_config(&id, &name)));
            end = b.x - self.p(8);
            if outdated {
                let ow = self.text_width("Outdated");
                self.canvas.text(R::new(end - ow, r.y, ow, row), "Outdated", Font::Small, th().warn, Align::Center);
                end -= ow + self.p(8);
            }
            let nx = r.x + pad + self.p(26);
            self.canvas.text(R::new(nx, r.y, end - nx, row), &c.name, Font::Normal, th().text, Align::Left);
        }
        self.scrollbar(view, (skip + configs.len() as i32) * row);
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
        self.canvas.round(R::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), rad, th().edge);
        self.canvas.round(r, rad, th().panel);
        // Swallow clicks on the menu's own padding.
        self.hit(r, act(|_| {}));
        let row = self.p(24);
        let cw = r.w / items.len().div_ceil(per).max(1) as i32;
        for (i, (label, checked, f)) in items.into_iter().enumerate() {
            let ir = R::new(r.x + (i / per) as i32 * cw, r.y + self.p(4) + (i % per) as i32 * row, cw, row);
            if ir.has(self.mouse.0, self.mouse.1) {
                self.canvas.fill(R::new(ir.x + self.p(3), ir.y, ir.w - self.p(6), ir.h), th().hover);
            }
            if checked {
                let d = self.p(6);
                self.canvas.round(R::new(ir.x + self.p(10), ir.y + (row - d) / 2, d, d), d, th().accent);
            }
            self.canvas.text(R::new(ir.x + self.p(22), ir.y, ir.w - self.p(28), row), &label, Font::Normal, th().text, Align::Left);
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
        let measured = self.canvas.paragraph(R::new(0, -100_000, inner, 0), &text, Font::Normal, th().text);
        let extra = if has_input { self.p(36) } else { 0 };
        let h = measured + extra + self.p(68);
        let r = R::new((self.canvas.w - w) / 2, (self.canvas.h - h) / 2, w, h);
        let rad = self.p(8);
        self.canvas.round(R::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), rad, th().edge);
        self.canvas.round(r, rad, th().panel);
        self.canvas.paragraph(R::new(r.x + self.p(14), r.y + self.p(14), inner, 0), &text, Font::Normal, th().text);
        let field = has_input.then(|| R::new(r.x + self.p(14), r.y + self.p(20) + measured, inner, self.p(28)));
        let shown = unsafe { IsWindowVisible(input) != 0 };
        self.place_edit(input, field);
        if has_input && !shown {
            // Set again at its real width, or the start stays scrolled away.
            let text = sys::wide(window_text(input));
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(input);
                SetWindowTextW(input, text.as_ptr());
                SendMessageW(input, 0x00B1, 0, -1);
            }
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

/// "Updated 5 months ago", and whether that is worth a warning.
fn age_label(item: &gb::Item) -> (String, bool) {
    let now = dmm::util::now();
    if item.obsolete {
        return ("Marked obsolete by its author".into(), true);
    }
    if item.updated == 0 {
        return Default::default();
    }
    let old = gb::is_old(item.updated, now);
    let age = gb::age(item.updated, now);
    (if old { format!("Updated {age} ago, may be outdated") } else { format!("Updated {age} ago") }, old)
}
