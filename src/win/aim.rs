//! The Crosshair tab: the list, the editor and its preview.
use super::gfx::*;
use super::{act, sys, App};
use dmm::crosshair::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture;

/// Sliders, named as in the game's own settings.
const SLIDERS: [(usize, &str); 12] = [
    (WIDTH, "Line width"),
    (HEIGHT, "Line height"),
    (GAP, "Line gap"),
    (OPACITY, "Line opacity"),
    (BORDER, "Line border"),
    (BORDER_GAP, "Line border gap"),
    (BORDER_OPACITY, "Line border opacity"),
    (DOT, "Dot size"),
    (DOT_OPACITY, "Dot opacity"),
    (DOT_BORDER, "Dot border"),
    (DOT_BORDER_GAP, "Dot border gap"),
    (DOT_BORDER_OPACITY, "Dot border opacity"),
];
const SWATCHES: [u32; 8] = [0xffffff, 0x000000, 0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0080ff, 0xff00ff];
/// Dark street, pale wall, plain grey.
const BACKDROPS: [u32; 3] = [0x3a3f45, 0xc9c2b4, 0x808080];

fn shown(i: usize, v: f32) -> String {
    if KEYS[i].3 == 1.0 { format!("{}%", (v * 100.0).round()) } else { format!("{v} px") }
}

impl App {
    /// Opens the first crosshair if none is open.
    fn check_aim(&mut self) {
        let list = &self.core.state.crosshairs;
        if !list.iter().any(|c| c.id == self.aim.id) {
            let first = list.first().map(|c| c.id.clone()).unwrap_or_default();
            self.open_aim(&first);
        }
    }

    fn open_aim(&mut self, id: &str) {
        self.aim.id = id.to_string();
        self.aim.look = self.core.state.crosshairs.iter().find(|c| c.id == id).and_then(|c| Look::from_code(&c.code).ok()).unwrap_or_default();
    }

    /// Saves what the editor shows.
    pub fn keep_aim(&mut self) {
        let (id, look) = (self.aim.id.clone(), self.aim.look.clone());
        self.edit(move |c| c.save_crosshair(&id, &look));
    }

    pub fn slide_to(&mut self, x: i32) {
        let Some((i, track)) = self.aim.slide else { return };
        let (_, _, low, high) = KEYS[i];
        let part = ((x - track.x) as f32 / track.w.max(1) as f32).clamp(0.0, 1.0);
        self.aim.look.set(i, low + part * (high - low));
        self.redraw();
    }

    fn add_aims(&mut self, looks: Vec<(String, Look)>) {
        self.change(
            move |c| {
                let mut last = String::new();
                for (name, look) in &looks {
                    last = c.add_crosshair(name, look)?;
                }
                Ok(last)
            },
            |a, r| match r {
                Ok(id) => a.open_aim(&id),
                Err(e) => a.alert(&e),
            },
        );
    }

    fn paste_aim(&mut self) {
        let found = Look::find(&sys::clipboard(self.hwnd)).map(|mut looks| {
            // Shared codes rarely say so, but without this the game shows some
            // heroes' themed crosshair instead of the one pasted.
            looks.iter_mut().for_each(|l| l.set(PLAIN, 1.0));
            looks
        });
        match found {
            Err(e) => self.alert(&e),
            Ok(looks) if looks.len() == 1 => {
                let name = self.core.free_crosshair_name();
                self.ask("Name this crosshair", &name, "Add", move |a, name| a.add_aims(vec![(name, looks[0].clone())]));
            }
            Ok(looks) => self.add_aims(looks.into_iter().map(|l| (String::new(), l)).collect()),
        }
    }

    fn copy_aim(&mut self, text: &str) {
        let ok = sys::set_clipboard(self.hwnd, text);
        self.status = if ok { "Code copied. Paste it in Deadlock under Settings > Game > Reticle" } else { "Couldn't reach the clipboard" }.into();
    }

    fn apply_aim(&mut self) {
        let look = self.aim.look.clone();
        self.change(
            move |c| {
                // Someone else may have signed in since.
                c.settings = sys::deadlock_settings();
                c.use_crosshair(&look)
            },
            |a, r| match r {
                Err(e) => a.alert(&e),
                Ok(own) => {
                    a.status = "Crosshair applied".into();
                    if own && !a.aim.told {
                        a.aim.told = true;
                        a.alert("Applied. Heroes with their own settings in Deadlock keep their own crosshair.");
                    }
                }
            },
        );
    }

    fn aim_menu(&mut self, id: &str) {
        let Some(c) = self.core.state.crosshairs.iter().find(|c| c.id == id).cloned() else { return };
        let look = Look::from_code(&c.code).unwrap_or_default();
        let (i, name) = (c.id.clone(), c.name.clone());
        let rename = act(move |a| {
            let i = i.clone();
            a.ask("Name this crosshair", &name, "Save", move |a, name| {
                let i = i.clone();
                a.edit(move |c| c.rename_crosshair(&i, &name));
            });
        });
        let (n, l) = (format!("{} copy", c.name), look);
        let twin = act(move |a| a.add_aims(vec![(n.clone(), l.clone())]));
        let code = c.code.clone();
        let copy = act(move |a| a.copy_aim(&code));
        let (i, name) = (c.id.clone(), c.name.clone());
        let delete = act(move |a| {
            let i = i.clone();
            a.confirm(&format!("Delete crosshair \"{name}\"?"), "Delete", move |a| {
                let i = i.clone();
                a.edit(move |c| c.delete_crosshair(&i));
            });
        });
        self.open_menu(vec![("Rename".into(), false, rename), ("Duplicate".into(), false, twin), ("Copy code".into(), false, copy), ("Delete".into(), false, delete)]);
    }

    fn draw_look(&mut self, look: &Look, r: R, zoom: f32) {
        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
        let old = self.canvas.clip_to(r);
        let canvas = &mut self.canvas;
        look.draw(zoom, r.w.max(r.h) / 2 + 1, |x, y, color, part| canvas.dot(cx + x, cy + y, color, part));
        self.canvas.clip(old);
    }

    pub fn paint_aim(&mut self, body: R) {
        self.check_aim();
        let (pad, bar, bh, gap) = (self.p(8), self.p(36), self.p(26), self.p(6));
        let by = body.y + (bar - bh) / 2;
        let list = self.core.state.crosshairs.clone();
        let in_use = self.survey.crosshair.clone();
        let mut x = pad;
        let new = act(|a| a.add_aims(vec![(String::new(), Look::starter())]));
        let mut left = vec![("New", new.clone()), ("Paste code", act(|a| a.paste_aim()))];
        // Only while the game has one that isn't in the list.
        if let Some(l) = in_use.clone().filter(|l| !list.iter().any(|c| Look::from_code(&c.code).is_ok_and(|o| o.v == l.v))) {
            left.push(("Add from game", act(move |a| a.add_aims(vec![("From game".into(), l.clone())]))));
        }
        for (label, f) in left {
            let w = self.text_width(label);
            self.button(R::new(x, by, w, bh), label, false, f);
            x += w + gap;
        }
        let view = R::new(body.x, body.y + bar, body.w, body.h - bar);
        let shown_on = in_use.as_ref().is_some_and(|l| l.v == self.aim.look.v);
        let mut right: Vec<(&str, bool, super::Act)> = Vec::new();
        if !list.is_empty() && !shown_on {
            right.push(("Apply", true, act(|a| a.apply_aim())));
        }
        if !list.is_empty() {
            right.push(("Copy code", false, act(|a| a.copy_aim(&a.aim.look.code()))));
        }
        let mut end = body.w - pad;
        for (label, main, f) in right {
            let w = self.text_width(label);
            self.button(R::new(end - w, by, w, bh), label, main, f);
            end -= w + gap;
        }
        if list.is_empty() {
            return self.empty(view, "No crosshairs yet", Some(("New", new)));
        }

        // The list. Both halves scroll together, each as far as it needs.
        let wide = self.p(210);
        let left = R::new(view.x, view.y, wide, view.h);
        let row = self.p(36);
        let tall = self.editor_height();
        let most = (list.len() as i32 * row).max(tall);
        self.scrollbar(view, most);
        let down = self.scroll.min((list.len() as i32 * row - view.h).max(0));
        self.canvas.clip(left);
        for (n, c) in list.iter().enumerate() {
            let r = R::new(left.x, left.y + n as i32 * row - down, left.w, row);
            if r.y + r.h < left.y || r.y > left.y + left.h {
                continue;
            }
            let open = c.id == self.aim.id;
            if open || self.hover(r) {
                self.canvas.fill(r, if open { th().raised } else { th().panel });
            }
            let id = c.id.clone();
            self.hit_in(r, left, act(move |a| a.open_aim(&id)));
            let look = if open { self.aim.look.clone() } else { Look::from_code(&c.code).unwrap_or_default() };
            let pic = R::new(r.x + pad, r.y + self.p(3), self.p(30), row - self.p(6));
            self.canvas.fill(pic, BACKDROPS[0]);
            let zoom = (pic.w as f32 / 2.0 / look.radius()).min(1.0);
            self.draw_look(&look, pic, zoom);
            self.canvas.clip(left);
            let m = R::new(r.x + r.w - self.p(28), r.y, self.p(24), row);
            let id = c.id.clone();
            self.dots(m, left, act(move |a| a.aim_menu(&id)));
            let mut to = m.x;
            if in_use.as_ref().is_some_and(|l| l.v == look.v) {
                let w = self.canvas.width("In use", Font::Small);
                self.canvas.text(R::new(to - w, r.y, w, row), "In use", Font::Small, th().accent, Align::Right);
                to -= w + self.p(6);
            }
            let nx = pic.x + pic.w + pad;
            self.canvas.text(R::new(nx, r.y, to - nx, row), &c.name, Font::Normal, th().text, Align::Left);
        }

        let side = R::new(left.x + wide, view.y, view.w - wide, view.h);
        self.canvas.clip(side);
        self.canvas.fill(R::new(side.x, side.y, 1, side.h), th().line);
        let down = self.scroll.min((tall - view.h).max(0));
        self.paint_editor(side, down);
    }

    fn preview_height(&self) -> i32 {
        self.p(190)
    }

    fn editor_height(&self) -> i32 {
        self.preview_height() + self.p(8 * 3) + self.p(26) * 9
    }

    fn paint_editor(&mut self, side: R, down: i32) {
        let (pad, row) = (self.p(8), self.p(26));
        let look = self.aim.look.clone();
        let pic = R::new(side.x + pad, side.y + pad - down, side.w - pad * 2 - self.p(6), self.preview_height());
        let back = BACKDROPS[self.aim.backdrop % BACKDROPS.len()];
        self.canvas.fill(pic, back);
        // Twice the size it has in the game, or less if that doesn't fit.
        let zoom = (self.preview_height() as f32 / 2.0 / (look.radius() + 2.0)).min(2.0);
        // Clicking it changes what's behind, to check the crosshair shows.
        self.hit_in(pic, side, act(|a| a.aim.backdrop = (a.aim.backdrop + 1) % BACKDROPS.len()));
        let seen = R::new(pic.x, pic.y.max(side.y), pic.w, pic.h - (side.y - pic.y).max(0));
        let middle = (pic.x + pic.w / 2, pic.y + pic.h / 2);
        self.canvas.clip(seen);
        let canvas = &mut self.canvas;
        look.draw(zoom, pic.w.max(pic.h) / 2 + 1, |x, y, color, part| canvas.dot(middle.0 + x, middle.1 + y, color, part));
        self.canvas.clip(side);
        let top = pic.y + pic.h + pad;
        let col = (side.w - pad * 3) / 2;
        for (n, (i, label)) in SLIDERS.into_iter().enumerate() {
            // Lines on the left, the dot on the right, as far as it goes.
            let (c, y) = if n < 7 { (0, n) } else { (1, n - 7) };
            let r = R::new(side.x + pad + c * (col + pad), top + y as i32 * row, col - self.p(6), row);
            self.paint_slider(r, side, i, label, look.v[i]);
        }
        let x = side.x + pad * 2 + col;
        for (n, (at, label)) in [(COLOR, "Fill"), (BORDER_COLOR, "Border")].into_iter().enumerate() {
            self.paint_color(R::new(x, top + (5 + n as i32) * row, col - self.p(6), row), side, at, label, look.color(at));
        }
        let mut x = side.x + pad;
        let y = top + 7 * row + self.p(4);
        for (i, label, flip) in [(PLAIN, "Themed reticles", true), (STATIC, "Reticle motion", true), (COLLAPSE, "Collapse gap", false)] {
            // As in the game, collapsing only works on a still crosshair.
            let usable = i != COLLAPSE || look.on(STATIC);
            let on = look.on(i) != flip && usable;
            let w = self.canvas.width(label, Font::Normal) + self.p(24);
            let b = R::new(x, y, w, row);
            let flip_it = if usable {
                act(move |a: &mut App| {
                    let v = if a.aim.look.on(i) { 0.0 } else { 1.0 };
                    a.aim.look.set(i, v);
                    a.keep_aim();
                })
            } else {
                act(|_| {})
            };
            self.switch(b.x, b.y + row / 2, on, side, flip_it.clone());
            let t = R::new(b.x + self.p(34), b.y, w, row);
            self.canvas.text(t, label, Font::Normal, if usable { th().text } else { th().dim }, Align::Left);
            self.hit_in(R::new(b.x, b.y, w + self.p(14), row), side, flip_it);
            x += w + self.p(24);
        }
    }

    fn paint_slider(&mut self, r: R, view: R, i: usize, label: &str, v: f32) {
        let (_, _, low, high) = KEYS[i];
        let (lw, vw) = (self.p(112), self.p(44));
        self.canvas.text(R::new(r.x, r.y, lw, r.h), label, Font::Small, th().dim, Align::Left);
        let track = R::new(r.x + lw, r.y, (r.w - lw - vw).max(self.p(20)), r.h);
        let line = self.p(3);
        let y = r.y + (r.h - line) / 2;
        let at = track.x + ((v - low) / (high - low) * track.w as f32).round().clamp(0.0, track.w as f32) as i32;
        self.canvas.fill(R::new(track.x, y, track.w, line), th().hover);
        self.canvas.fill(R::new(track.x, y, at - track.x, line), th().accent);
        let d = self.p(11);
        self.canvas.round(R::new(at - d / 2, r.y + (r.h - d) / 2, d, d), d, th().text);
        let grab = R::new(track.x - d / 2, r.y, track.w + d, r.h);
        self.hit_in(grab, view, act(move |a| {
            a.aim.slide = Some((i, track));
            unsafe { SetCapture(a.hwnd) };
            a.slide_to(a.mouse.0);
        }));
        let b = R::new(r.x + r.w - vw, r.y, vw, r.h);
        let color = if self.hover(b) { th().accent } else { th().text };
        self.canvas.text(b, &shown(i, v), Font::Small, color, Align::Right);
        let percent = high == 1.0;
        let label = label.to_string();
        self.hit_in(b, view, act(move |a| {
            let now = if percent { (v * 100.0).round() } else { v };
            a.ask(&label, &now.to_string(), "Set", move |a, text| {
                if let Ok(n) = text.trim().trim_end_matches(['%', 'p', 'x', ' ']).replace(',', ".").parse::<f32>() {
                    if n.is_finite() {
                        a.aim.look.set(i, if percent { n / 100.0 } else { n });
                        a.keep_aim();
                    }
                }
            });
        }));
    }

    fn paint_color(&mut self, r: R, view: R, at: usize, label: &str, now: u32) {
        self.canvas.text(R::new(r.x, r.y, self.p(44), r.h), label, Font::Small, th().dim, Align::Left);
        let vw = self.p(56);
        let size = self.p(14);
        let mut x = r.x + self.p(46);
        for c in SWATCHES {
            let b = R::new(x, r.y + (r.h - size) / 2, size, size);
            if b.x + b.w > r.x + r.w - vw {
                break;
            }
            let ring = if c == now { th().accent } else { th().edge };
            self.canvas.fill(R::new(b.x - 1, b.y - 1, b.w + 2, b.h + 2), ring);
            self.canvas.fill(b, c);
            self.hit_in(R::new(x - self.p(2), r.y, size + self.p(4), r.h), view, act(move |a| {
                a.aim.look.set_color(at, c);
                a.keep_aim();
            }));
            x += size + self.p(4);
        }
        let b = R::new(r.x + r.w - vw, r.y, vw, r.h);
        let hex = format!("#{now:06X}");
        let color = if self.hover(b) { th().accent } else { th().text };
        self.canvas.text(b, &hex, Font::Small, color, Align::Right);
        let label = format!("{label} color");
        self.hit_in(b, view, act(move |a| {
            a.ask(&label, &hex, "Set", move |a, text| {
                let digits = text.trim().trim_start_matches('#');
                match u32::from_str_radix(digits, 16) {
                    Ok(c) if digits.len() == 6 => {
                        a.aim.look.set_color(at, c);
                        a.keep_aim();
                    }
                    _ => a.alert("Type a color like #00FFFF."),
                }
            });
        }));
    }
}
