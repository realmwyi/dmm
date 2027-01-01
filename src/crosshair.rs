//! Deadlock's reticle: its share codes, how it is drawn, and the file the game
//! keeps it in.
use crate::core::{unique_id, Core};
use crate::model::Crosshair;
use crate::util::{self, io};
use crate::Result;

/// Name inside the game, default, and the range of the game's own slider.
pub const KEYS: [(&str, f32, f32, f32); 21] = [
    ("themed", 0.0, 0.0, 1.0),
    ("pip_gap_static", 0.0, 0.0, 1.0),
    ("pip_gap_collapse", 0.0, 0.0, 1.0),
    ("pip_width", 2.0, 1.0, 50.0),
    ("pip_height", 16.0, 1.0, 50.0),
    ("pip_gap", 4.0, -40.0, 50.0),
    ("pip_opacity", 0.5, 0.0, 1.0),
    ("pip_outline_border", 1.0, 0.0, 10.0),
    ("pip_outline_gap", 0.0, 0.0, 100.0),
    ("pip_outline_opacity", 0.7, 0.0, 1.0),
    ("dot_size", 4.0, 1.0, 100.0),
    ("dot_opacity", 0.7, 0.0, 1.0),
    ("dot_outline_border", 2.0, 0.0, 10.0),
    ("dot_outline_gap", 0.0, 0.0, 100.0),
    ("dot_outline_opacity", 0.7, 0.0, 1.0),
    ("color_r", 255.0, 0.0, 255.0),
    ("color_g", 255.0, 0.0, 255.0),
    ("color_b", 255.0, 0.0, 255.0),
    ("outline_color_r", 0.0, 0.0, 255.0),
    ("outline_color_g", 0.0, 0.0, 255.0),
    ("outline_color_b", 0.0, 0.0, 255.0),
];
/// The game stores this one the wrong way round: "crosshair_themed" is the value
/// of its "disable hero specific crosshairs", so "true" means plain.
pub const PLAIN: usize = 0;
pub const STATIC: usize = 1;
pub const COLLAPSE: usize = 2;
pub const WIDTH: usize = 3;
pub const HEIGHT: usize = 4;
pub const GAP: usize = 5;
pub const OPACITY: usize = 6;
pub const BORDER: usize = 7;
pub const BORDER_GAP: usize = 8;
pub const BORDER_OPACITY: usize = 9;
pub const DOT: usize = 10;
pub const DOT_OPACITY: usize = 11;
pub const DOT_BORDER: usize = 12;
pub const DOT_BORDER_GAP: usize = 13;
pub const DOT_BORDER_OPACITY: usize = 14;
pub const COLOR: usize = 15;
pub const BORDER_COLOR: usize = 18;

/// From the centre to the middle of a line at gap 0. The game adds a gap of
/// its own, which moves with the gun unless motion is off, and "collapse"
/// takes it away.
const BASE_STATIC: f32 = 11.0;
const BASE_MOVING: f32 = 13.5;

/// Game build that wrote the codes this was checked against, and the one that
/// brought "collapse".
const BUILD: u32 = 6712;
const BUILD_COLLAPSE: u32 = 6753;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// In the order of `KEYS`; switches are 0 or 1.
    pub v: [f32; 21],
    /// Settings a newer game put in the code, kept as they are.
    extra: Vec<(Vec<u8>, Vec<u8>)>,
    build: u32,
}

impl Default for Look {
    fn default() -> Look {
        Look { v: KEYS.map(|k| k.1), extra: Vec::new(), build: BUILD }
    }
}

fn is_switch(i: usize) -> bool {
    i <= COLLAPSE
}

/// The hash the game names settings by: MurmurHash2, seeded with "TESD".
fn hash(key: usize) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let name = format!("crosshair_{}", KEYS[key].0);
    let mut h = 0x4453_4554 ^ name.len() as u32;
    let mut chunks = name.as_bytes().chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]).wrapping_mul(M);
        k ^= k >> 24;
        h = h.wrapping_mul(M) ^ k.wrapping_mul(M);
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        rest.iter().enumerate().for_each(|(i, b)| h ^= (*b as u32) << (8 * i));
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^ h >> 15
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, b| {
        c ^= *b as u32;
        for _ in 0..8 {
            c = c >> 1 ^ if c & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
        c
    })
}

fn varint(mut n: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        out.push(if n > 0 { b | 128 } else { b });
        if n == 0 {
            return out;
        }
    }
}

fn read_varint(b: &mut &[u8]) -> Option<u32> {
    let mut n = 0u64;
    for i in 0..5 {
        let (&first, rest) = b.split_first()?;
        *b = rest;
        n |= ((first & 127) as u64) << (7 * i);
        if first < 128 {
            return u32::try_from(n).ok();
        }
    }
    None
}

/// One field: a tag, a length, and that many bytes.
fn field<'a>(b: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    let (&t, rest) = b.split_first()?;
    *b = rest;
    let n = read_varint(b)? as usize;
    if t != tag || n > b.len() {
        return None;
    }
    let (data, rest) = b.split_at(n);
    *b = rest;
    Some(data)
}

fn put(out: &mut Vec<u8>, tag: u8, data: &[u8]) {
    out.push(tag);
    out.extend(varint(data.len() as u32));
    out.extend(data);
}

/// A value as the game writes it: no more than two decimals, none if whole.
fn number(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn show(i: usize, v: f32) -> String {
    if is_switch(i) { (v != 0.0).to_string() } else { number(v) }
}

/// Reads a value. The console takes some beyond the sliders; those stay, but
/// nothing absurd gets through.
fn parse(i: usize, s: &str) -> Option<f32> {
    let s = s.trim().trim_matches('"');
    if is_switch(i) {
        return match s {
            "true" | "1" => Some(1.0),
            "false" | "0" => Some(0.0),
            _ => None,
        };
    }
    let v: f32 = s.parse().ok().filter(|v: &f32| v.is_finite())?;
    let (_, _, low, high) = KEYS[i];
    Some(if high == 1.0 || high == 255.0 { v.clamp(low, high) } else { v.clamp(if i == GAP { -500.0 } else { 0.0 }, 500.0) })
}

impl Look {
    /// What a new crosshair starts as: a small green cross that holds still and
    /// looks the same on every hero. `default` is the game's own.
    pub fn starter() -> Look {
        let mut look = Look::default();
        for (i, v) in [(PLAIN, 1.0), (STATIC, 1.0), (HEIGHT, 8.0), (GAP, -3.0), (OPACITY, 1.0), (BORDER, 0.0), (DOT_OPACITY, 0.0), (DOT_BORDER, 0.0)] {
            look.set(i, v);
        }
        look.set_color(COLOR, 0x00ff00);
        look
    }

    pub fn on(&self, i: usize) -> bool {
        self.v[i] != 0.0
    }

    /// Sets a value from a slider or typed by hand, within the game's range.
    pub fn set(&mut self, i: usize, v: f32) {
        let (_, _, low, high) = KEYS[i];
        let step = if high == 1.0 && !is_switch(i) { 100.0 } else { 1.0 };
        self.v[i] = ((v * step).round() / step).clamp(low, high);
    }

    pub fn color(&self, at: usize) -> u32 {
        (self.v[at] as u32) << 16 | (self.v[at + 1] as u32) << 8 | self.v[at + 2] as u32
    }

    pub fn set_color(&mut self, at: usize, rgb: u32) {
        for (i, shift) in [16, 8, 0].into_iter().enumerate() {
            self.v[at + i] = (rgb >> shift & 255) as f32;
        }
    }

    /// The code that "Paste & apply code" in the game takes.
    pub fn code(&self) -> String {
        let mut entries = Vec::new();
        let mut add = |name: &[u8], value: &[u8]| {
            let mut e = Vec::new();
            put(&mut e, 1, name);
            put(&mut e, 2, value);
            put(&mut entries, 2, &e);
        };
        for (i, v) in self.v.iter().enumerate() {
            // Left out unless needed, so older codes stay as they were.
            if i != COLLAPSE || *v != 0.0 || self.build >= BUILD_COLLAPSE {
                add(&varint(hash(i)), show(i, *v).as_bytes());
            }
        }
        self.extra.iter().for_each(|(n, v)| add(n, v));
        let build = if self.on(COLLAPSE) { self.build.max(BUILD_COLLAPSE) } else { self.build };
        let mut body = Vec::new();
        put(&mut body, 1, &varint(build));
        put(&mut body, 2, &entries);
        let mut raw = vec![1, 0];
        raw.extend(crc32(&body).to_le_bytes());
        raw.extend(body);
        let mut text = util::b64_encode(&raw).replace('-', ".");
        while text.len() % 4 != 0 {
            text.push('=');
        }
        format!("DL.{text}")
    }

    pub fn from_code(code: &str) -> Result<Look> {
        let bad = || "That crosshair code is incomplete. Copy it again.".to_string();
        let body = code.trim().strip_prefix("DL.").filter(|b| b.len() < 8192 && !b.contains('-')).ok_or_else(bad)?;
        let raw = util::b64_decode(&body.replace('.', "-")).ok_or_else(bad)?;
        if raw.len() < 6 || crc32(&raw[6..]).to_le_bytes() != raw[2..6] {
            return Err(bad());
        }
        if raw[..2] != [1, 0] {
            return Err("That crosshair code is from a newer Deadlock".into());
        }
        let read = || -> Option<Look> {
            let mut b = &raw[6..];
            let build = read_varint(&mut field(&mut b, 1)?)?;
            let mut entries = field(&mut b, 2)?;
            let mut look = Look { build, ..Look::default() };
            while !entries.is_empty() {
                let mut e = field(&mut entries, 2)?;
                let (name, value) = (field(&mut e, 1)?, field(&mut e, 2)?);
                let id = read_varint(&mut &name[..])?;
                match (0..KEYS.len()).find(|i| hash(*i) == id) {
                    Some(i) => look.v[i] = parse(i, std::str::from_utf8(value).ok()?)?,
                    None => look.extra.push((name.to_vec(), value.to_vec())),
                }
            }
            Some(look)
        };
        // The checksum fits, so this is a code for something else.
        read().ok_or_else(|| "That code isn't for a crosshair".into())
    }

    /// Every crosshair in some text: codes, or a list of console commands.
    pub fn find(text: &str) -> Result<Vec<Look>> {
        let codes: Vec<&str> = text.split(|c: char| c.is_whitespace() || "\"'`,;<>()[]".contains(c)).filter(|w| w.starts_with("DL.")).collect();
        if !codes.is_empty() {
            return codes.into_iter().map(Look::from_code).collect();
        }
        let mut look = Look::default();
        let mut any = false;
        for c in text.split(['\n', ';']) {
            let mut words = c.split_whitespace();
            let Some(name) = words.next().and_then(|n| n.strip_prefix("citadel_crosshair_")) else { continue };
            let Some(value) = words.next() else { continue };
            let name = if name == "disable_hero_specific_crosshairs" { "themed" } else { name };
            if let Some((i, v)) = KEYS.iter().position(|k| k.0 == name).and_then(|i| Some((i, parse(i, value)?))) {
                look.v[i] = v;
                any = true;
            }
        }
        if any { Ok(vec![look]) } else { Err("Copy a crosshair code first. It starts with DL.".into()) }
    }

    /// How far the middle of each line is from the centre.
    fn reach(&self) -> f32 {
        let base = match (self.on(STATIC), self.on(COLLAPSE)) {
            (true, true) => 0.0,
            (true, false) => BASE_STATIC,
            _ => BASE_MOVING,
        };
        base + self.v[GAP]
    }

    /// Half the width of everything drawn, in the game's pixels.
    pub fn radius(&self) -> f32 {
        let line = self.reach().abs() + self.v[HEIGHT].max(self.v[WIDTH]) / 2.0 + self.v[BORDER_GAP] + self.v[BORDER];
        line.max(self.v[DOT] / 2.0 + self.v[DOT_BORDER_GAP] + self.v[DOT_BORDER])
    }

    /// Draws it the way the game stacks it: the dot's border, the dot, then
    /// each line and its border. `paint` gets x, y, colour and coverage for
    /// pixels around a centre that lies between four of them.
    pub fn draw(&self, zoom: f32, limit: i32, mut paint: impl FnMut(i32, i32, u32, f32)) {
        let n = ((self.radius() * zoom).ceil() as i32 + 1).min(limit);
        let (fill, edge) = (self.color(COLOR), self.color(BORDER_COLOR));
        let dot = self.v[DOT] / 2.0 * zoom;
        let inner = dot + self.v[DOT_BORDER_GAP] * zoom;
        let outer = inner + self.v[DOT_BORDER] * zoom;
        let m = (outer.ceil() as i32 + 1).min(n);
        for (r0, r1, color, opacity) in [(inner, outer, edge, self.v[DOT_BORDER_OPACITY]), (0.0, dot, fill, self.v[DOT_OPACITY])] {
            if opacity <= 0.0 || r1 <= r0 {
                continue;
            }
            for y in -m..m {
                for x in -m..m {
                    let part = disc(x, y, r1) - if r0 > 0.0 { disc(x, y, r0) } else { 0.0 };
                    if part > 0.0 {
                        paint(x, y, color, part * opacity);
                    }
                }
            }
        }
        let (w, h, reach) = (self.v[WIDTH] * zoom, self.v[HEIGHT] * zoom, self.reach() * zoom);
        let (gap, border) = (self.v[BORDER_GAP] * zoom, self.v[BORDER] * zoom);
        for (cx, cy, w, h) in [(0.0, -reach, w, h), (reach, 0.0, h, w), (0.0, reach, w, h), (-reach, 0.0, h, w)] {
            let area = |x: i32, y: i32, grow: f32| span(x, cx - w / 2.0 - grow, cx + w / 2.0 + grow) * span(y, cy - h / 2.0 - grow, cy + h / 2.0 + grow);
            let full = gap + border;
            let side = |c: f32, half: f32| (((c - half - full).floor() as i32).max(-n), ((c + half + full).ceil() as i32).min(n));
            let ((x0, x1), (y0, y1)) = (side(cx, w / 2.0), side(cy, h / 2.0));
            for y in y0..y1 {
                for x in x0..x1 {
                    let part = area(x, y, 0.0) * self.v[OPACITY];
                    if part > 0.0 {
                        paint(x, y, fill, part);
                    }
                    let part = (area(x, y, full) - area(x, y, gap)) * self.v[BORDER_OPACITY];
                    if part > 0.0 {
                        paint(x, y, edge, part);
                    }
                }
            }
        }
    }
}

/// How much of pixel `p` lies between two edges.
fn span(p: i32, from: f32, to: f32) -> f32 {
    ((p + 1) as f32).min(to) - (p as f32).max(from).min((p + 1) as f32).min(to)
}

/// How much of a pixel a circle around the centre covers.
fn disc(x: i32, y: i32, r: f32) -> f32 {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let far = (fx * fx + fy * fy).sqrt();
    if far > r + 0.71 {
        return 0.0;
    }
    if far < r - 0.71 {
        return 1.0;
    }
    const N: i32 = 16;
    let inside = (0..N * N).filter(|i| {
        let sx = x as f32 + ((i % N) as f32 + 0.5) / N as f32;
        let sy = y as f32 + ((i / N) as f32 + 0.5) / N as f32;
        sx * sx + sy * sy <= r * r
    });
    inside.count() as f32 / (N * N) as f32
}

/// The crosshair lines for all heroes in the game's settings file: the byte
/// range of each one's value and its place in `KEYS`, and where that block ends.
fn base_lines(text: &str) -> Option<(Vec<(std::ops::Range<usize>, usize)>, usize)> {
    if !text.starts_with("<!-- kv3 encoding:text") {
        return None;
    }
    let (mut found, mut depth, mut at, mut inside) = (Vec::new(), 0, 0, false);
    for line in text.split_inclusive('\n') {
        let body = line.trim();
        let start = at;
        at += line.len();
        match body {
            "{" => depth += 1,
            "}" if inside && depth == 2 => return Some((found, start)),
            "}" => depth -= 1,
            _ if depth == 1 => inside = body.replace(' ', "") == "base=",
            _ if inside && depth == 2 => {
                let Some((name, value)) = body.split_once('=') else { continue };
                let (name, value) = (name.trim(), value.trim());
                let Some(i) = name.strip_prefix("crosshair_").and_then(|n| KEYS.iter().position(|k| k.0 == n)) else { continue };
                // Anything but a plain value means this isn't the file we know.
                if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') || value[1..value.len() - 1].contains(['"', '\\']) {
                    return None;
                }
                let from = start + line.find('"')? + 1;
                found.push((from..from + value.len() - 2, i));
            }
            _ => {}
        }
    }
    None
}

/// The crosshair in the game's settings file.
fn read_settings(text: &str) -> Option<Look> {
    let mut look = Look::default();
    for (range, i) in base_lines(text)?.0 {
        // To the two decimals we keep, so it compares equal to ours.
        look.v[i] = number(parse(i, &text[range])?).parse().ok()?;
    }
    Some(look)
}

/// The settings file with this crosshair and not one other byte changed.
fn write_settings(text: &str, look: &Look) -> Option<String> {
    let (lines, end) = base_lines(text)?;
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for (range, i) in &lines {
        out += &text[at..range.start];
        out += &show(*i, look.v[*i]);
        at = range.end;
    }
    out += &text[at..end];
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for (i, key) in KEYS.iter().enumerate().filter(|(i, _)| !lines.iter().any(|l| l.1 == *i)) {
        out += &format!("\t\tcrosshair_{} = \"{}\"{eol}", key.0, show(i, look.v[i]));
    }
    out += &text[end..];
    read_settings(&out).is_some_and(|l| l.v == look.v).then_some(out)
}

impl Core {
    /// The crosshair the game has now.
    pub fn game_crosshair(&self) -> Option<Look> {
        read_settings(&std::fs::read_to_string(self.settings.as_ref()?).ok()?)
    }

    /// Gives the game this crosshair. The one it had is added to the list if
    /// it isn't there. Returns whether some heroes have a crosshair of their own.
    pub fn use_crosshair(&mut self, look: &Look) -> Result<bool> {
        self.check_closed()?;
        let path = self.settings.clone().filter(|p| p.is_file()).ok_or("Couldn't find Deadlock's settings in your Steam folder. Sign in to Steam, or use Copy code.")?;
        let strange = || "Deadlock's settings file looks different than expected, so it wasn't changed. Use Copy code.".to_string();
        let text = std::fs::read(&path).map_err(io("read", &path))?;
        let text = String::from_utf8(text).map_err(|_| strange())?;
        let old = read_settings(&text).ok_or_else(strange)?;
        // Codes may hold finer values than the file is compared by.
        let mut look = look.clone();
        for v in &mut look.v {
            *v = number(*v).parse().unwrap_or(*v);
        }
        let new = write_settings(&text, &look).ok_or_else(strange)?;
        let own = base_lines(&text).is_some_and(|b| text[b.1..].contains("crosshair_"));
        if new != text {
            // One that came from here and was changed since isn't the player's own.
            let known = |code: &str| Look::from_code(code).is_ok_and(|l| l.v == old.v);
            if !known(&self.state.crosshair_on) && !self.state.crosshairs.iter().any(|c| known(&c.code)) {
                self.add_crosshair("From game", &old)?;
            }
            self.backup(&path, "backups-settings", "lst")?;
            util::write_atomic(&path, new.as_bytes())?;
            self.state.crosshair_on = look.code();
            self.save()?;
        }
        // The game keeps a second copy beside itself. It doesn't decide, so
        // trouble with that one doesn't matter.
        if let Ok(game) = self.game() {
            let copy = game.join("game/citadel/cfg").join(crate::steam::SETTINGS);
            if let Some(new) = std::fs::read_to_string(&copy).ok().and_then(|t| write_settings(&t, &look).filter(|n| *n != t)) {
                let _ = util::write_atomic(&copy, new.as_bytes());
            }
        }
        Ok(own)
    }

    /// A name nothing else has yet.
    pub fn free_crosshair_name(&self) -> String {
        (1..).map(|n| format!("Crosshair {n}")).find(|n| !self.state.crosshairs.iter().any(|c| &c.name == n)).unwrap_or_default()
    }

    pub fn add_crosshair(&mut self, name: &str, look: &Look) -> Result<String> {
        let id = unique_id();
        let name = if name.trim().is_empty() { self.free_crosshair_name() } else { name.trim().chars().take(60).collect() };
        self.state.crosshairs.push(Crosshair { id: id.clone(), name, code: look.code() });
        self.save()?;
        Ok(id)
    }

    pub fn save_crosshair(&mut self, id: &str, look: &Look) -> Result<()> {
        if let Some(c) = self.state.crosshairs.iter_mut().find(|c| c.id == id) {
            c.code = look.code();
        }
        self.save()
    }

    pub fn rename_crosshair(&mut self, id: &str, name: &str) -> Result<()> {
        if let Some(c) = self.state.crosshairs.iter_mut().find(|c| c.id == id).filter(|_| !name.trim().is_empty()) {
            c.name = name.trim().chars().take(60).collect();
        }
        self.save()
    }

    pub fn delete_crosshair(&mut self, id: &str) -> Result<()> {
        self.state.crosshairs.retain(|c| c.id != id);
        self.save()
    }
}
