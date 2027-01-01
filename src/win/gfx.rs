//! A tiny drawing layer: a 32-bit bitmap for shapes, GDI for text.
use super::img::Img;
use super::sys::wide;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, Default, Debug)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl R {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> R {
        R { x, y, w, h }
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn rect(&self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    pub bg: u32,
    pub panel: u32,
    pub raised: u32,
    pub hover: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub on_accent: u32,
    pub warn: u32,
    pub warn_bg: u32,
    pub bad: u32,
    /// A switch that is off, a scrollbar, an unpicked radio button.
    pub off: u32,
    /// The outline of menus and dialogs.
    pub edge: u32,
}

const DARK: Theme = Theme { name: "Dark", dark: true, bg: 0x131417, panel: 0x1b1d21, raised: 0x26292f, hover: 0x2f333a, line: 0x2a2d33, text: 0xe4e5e8, dim: 0x8b9099, accent: 0x4fa88b, accent_hover: 0x5fbc9d, on_accent: 0x0c1a15, warn: 0xe0a84e, warn_bg: 0x3a3020, bad: 0xd9645c, off: 0x454a53, edge: 0x444955 };

pub static THEMES: [Theme; 5] = [
    DARK,
    Theme { name: "Midnight", bg: 0x0e1320, panel: 0x151c2d, raised: 0x1f2940, hover: 0x283450, line: 0x222d45, text: 0xe1e7f5, dim: 0x8592b0, accent: 0x6ea0f5, accent_hover: 0x86b1ff, on_accent: 0x0a1428, off: 0x3c4968, edge: 0x3d4b6e, ..DARK },
    Theme { name: "Ember", bg: 0x171210, panel: 0x211a17, raised: 0x2f2520, hover: 0x3a2e28, line: 0x342924, text: 0xf0e6df, dim: 0xa39186, accent: 0xe08a4f, accent_hover: 0xf09c62, on_accent: 0x211005, warn: 0xe6c15a, off: 0x54453c, edge: 0x58473d, ..DARK },
    Theme { name: "Violet", bg: 0x151219, panel: 0x1e1a25, raised: 0x2b2536, hover: 0x362f44, line: 0x2f283b, text: 0xe9e4f0, dim: 0x9890a6, accent: 0xb08ae6, accent_hover: 0xc19ef5, on_accent: 0x170c26, off: 0x4b4259, edge: 0x504660, ..DARK },
    Theme { name: "Light", dark: false, bg: 0xf7f7f8, panel: 0xececef, raised: 0xdfe0e4, hover: 0xd2d4d9, line: 0xd6d7db, text: 0x1d1f23, dim: 0x62666e, accent: 0x2c8468, accent_hover: 0x24705a, on_accent: 0xffffff, warn: 0x94600a, warn_bg: 0xf5e6c8, bad: 0xb83a32, off: 0xa9adb5, edge: 0xb4b7be },
];

static CURRENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The colours in use.
pub fn th() -> &'static Theme {
    &THEMES[CURRENT.load(std::sync::atomic::Ordering::Relaxed)]
}

pub fn set_theme(name: &str) {
    let i = THEMES.iter().position(|t| t.name == name).unwrap_or(0);
    CURRENT.store(i, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    Normal,
    Bold,
    Small,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// GDI wants 0x00BBGGRR; the bitmap holds 0x00RRGGBB.
pub fn colorref(c: u32) -> u32 {
    (c & 0xff) << 16 | c & 0xff00 | c >> 16
}

pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
    fonts: [HFONT; 3],
    pub scale: f32,
    clip: R,
}

fn font(px: i32, weight: i32) -> HFONT {
    unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, CLEARTYPE_QUALITY as _, 0, wide("Segoe UI").as_ptr()) }
}

fn blend(p: &mut u32, color: u32, cover: f32) {
    if cover >= 1.0 {
        *p = color;
    } else if cover > 0.0 {
        let mix = |s: u32| {
            let a = (*p >> s & 0xff) as f32;
            let b = (color >> s & 0xff) as f32;
            ((a + (b - a) * cover) as u32) << s
        };
        *p = mix(16) | mix(8) | mix(0);
    }
}

impl Canvas {
    pub fn new(scale: f32) -> Canvas {
        let px = |v: f32| (v * scale).round() as i32;
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            SetBkMode(dc, TRANSPARENT as _);
            Canvas { dc, bitmap: null_mut(), bits: null_mut(), w: 0, h: 0, fonts: [font(px(13.0), 400), font(px(13.0), 600), font(px(11.0), 400)], scale, clip: R::default() }
        }
    }

    pub fn px(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }

    pub fn font(&self, f: Font) -> HFONT {
        self.fonts[f as usize]
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        if (w, h) != (self.w, self.h) && w > 0 && h > 0 {
            unsafe {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = w;
                info.bmiHeader.biHeight = -h;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() {
                    return;
                }
                SelectObject(self.dc, bitmap);
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
                self.bitmap = bitmap;
                self.bits = bits.cast();
                (self.w, self.h) = (w, h);
            }
        }
        self.unclip();
    }

    pub fn clip(&mut self, r: R) {
        self.clip = r;
        unsafe {
            SelectClipRgn(self.dc, null_mut());
            IntersectClipRect(self.dc, r.x, r.y, r.x + r.w, r.y + r.h);
        }
    }

    /// Narrows drawing to part of the current area; returns that area.
    pub fn clip_to(&mut self, r: R) -> R {
        let old = self.clip;
        let (x0, y0, x1, y1) = self.bounds(r);
        self.clip(R::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)));
        old
    }

    /// Lays one pixel of color over what's there.
    pub fn dot(&mut self, x: i32, y: i32, color: u32, cover: f32) {
        let c = self.clip;
        if c.has(x, y) && x >= 0 && y >= 0 && x < self.w && y < self.h && !self.bits.is_null() {
            unsafe { blend(&mut *self.bits.add((y * self.w + x) as usize), color, cover) };
        }
    }

    pub fn unclip(&mut self) {
        self.clip = R::new(0, 0, self.w, self.h);
        unsafe { SelectClipRgn(self.dc, null_mut()) };
    }

    fn pixels(&mut self) -> &mut [u32] {
        if self.bits.is_null() {
            return &mut [];
        }
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }

    fn bounds(&self, r: R) -> (i32, i32, i32, i32) {
        let c = self.clip;
        (r.x.max(c.x).max(0), r.y.max(c.y).max(0), (r.x + r.w).min(c.x + c.w).min(self.w), (r.y + r.h).min(c.y + c.h).min(self.h))
    }

    pub fn fill(&mut self, r: R, color: u32) {
        let (x0, y0, x1, y1) = self.bounds(r);
        let w = self.w;
        let p = self.pixels();
        if x1 <= x0 {
            return;
        }
        for y in y0..y1 {
            p[(y * w + x0) as usize..(y * w + x1) as usize].fill(color);
        }
    }

    /// Darkens everything, behind a dialog.
    pub fn dim(&mut self) {
        self.pixels().iter_mut().for_each(|p| *p = (*p >> 1) & 0x7f7f7f);
    }

    /// A rounded rectangle with smooth edges.
    pub fn round(&mut self, r: R, radius: i32, color: u32) {
        let rad = radius.min(r.w / 2).min(r.h / 2) as f32;
        let (x0, y0, x1, y1) = self.bounds(r);
        let w = self.w;
        let p = self.pixels();
        for y in y0..y1 {
            for x in x0..x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (r.x as f32 + rad - fx).max(fx - ((r.x + r.w) as f32 - rad)).max(0.0);
                let dy = (r.y as f32 + rad - fy).max(fy - ((r.y + r.h) as f32 - rad)).max(0.0);
                let cover = if dx > 0.0 && dy > 0.0 { (rad - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) } else { 1.0 };
                blend(&mut p[(y * w + x) as usize], color, cover);
            }
        }
    }

    /// A small "i" in a circle.
    pub fn info(&mut self, cx: i32, cy: i32, color: u32, behind: u32) {
        let d = self.px(15);
        self.round(R::new(cx - d / 2, cy - d / 2, d, d), d, color);
        let w = self.px(2);
        self.fill(R::new(cx - w / 2, cy - self.px(4), w, w), behind);
        self.fill(R::new(cx - w / 2, cy - self.px(1), w, self.px(5)), behind);
    }

    /// A cog wheel `size` across, centred on (cx, cy).
    pub fn cog(&mut self, cx: i32, cy: i32, size: i32, color: u32) {
        let half = size as f32 / 2.0;
        let (x0, y0, x1, y1) = self.bounds(R::new(cx - size / 2 - 1, cy - size / 2 - 1, size + 2, size + 2));
        let w = self.w;
        let p = self.pixels();
        for y in y0..y1 {
            for x in x0..x1 {
                let inside = (0..16).filter(|i| {
                    let fx = x as f32 - cx as f32 + (i % 4) as f32 / 4.0 + 0.125;
                    let fy = y as f32 - cy as f32 + (i / 4) as f32 / 4.0 + 0.125;
                    let far = (fx * fx + fy * fy).sqrt() / half;
                    // Eight teeth.
                    let tooth = (fy.atan2(fx) * 8.0).cos() > -0.1;
                    far > 0.36 && far < if tooth { 1.0 } else { 0.74 }
                });
                blend(&mut p[(y * w + x) as usize], color, inside.count() as f32 / 16.0);
            }
        }
    }

    pub fn image(&mut self, x: i32, y: i32, img: &Img) {
        let (x0, y0, x1, y1) = self.bounds(R::new(x, y, img.w as i32, img.h as i32));
        let w = self.w;
        let p = self.pixels();
        for py in y0..y1 {
            for px in x0..x1 {
                p[(py * w + px) as usize] = img.px[(py - y) as usize * img.w + (px - x) as usize];
            }
        }
    }

    fn draw(&self, r: R, s: &str, f: Font, color: u32, flags: u32) {
        let text = wide(s);
        let mut rc = r.rect();
        unsafe {
            SelectObject(self.dc, self.fonts[f as usize]);
            SetTextColor(self.dc, colorref(color));
            DrawTextW(self.dc, text.as_ptr(), text.len() as i32 - 1, &mut rc, flags | DT_NOPREFIX);
        }
    }

    /// One line, centred vertically, cut off with "…".
    pub fn text(&self, r: R, s: &str, f: Font, color: u32, align: Align) {
        if r.w <= 0 {
            return;
        }
        let a = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        self.draw(r, s, f, color, a | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }

    /// Brightened, centred text with a soft halo in its own color.
    pub fn glow(&self, r: R, s: &str, f: Font, color: u32) {
        let mix = |a: u32, b: u32, part: f32| {
            let mut c = a;
            blend(&mut c, b, part);
            c
        };
        let at = |x: i32, y: i32, c: u32| self.text(R::new(r.x + x, r.y + y, r.w, r.h), s, f, c, Align::Center);
        // Faintest ring first, so the nearer ones cover it.
        let step = (self.scale.round() as i32).max(1);
        for (ring, part) in [(2, 0.22), (1, 0.45)] {
            let (d, c) = (ring * step, mix(th().bg, color, part));
            for (x, y) in [(-d, 0), (d, 0), (0, -d), (0, d), (-d, -d), (d, -d), (-d, d), (d, d)] {
                at(x, y, c);
            }
        }
        at(0, 0, mix(color, th().text, 0.5));
    }

    /// Wrapped text; returns the height used.
    pub fn paragraph(&self, r: R, s: &str, f: Font, color: u32) -> i32 {
        let text = wide(s);
        let mut rc = RECT { left: r.x, top: 0, right: r.x + r.w, bottom: 0 };
        unsafe {
            SelectObject(self.dc, self.fonts[f as usize]);
            DrawTextW(self.dc, text.as_ptr(), text.len() as i32 - 1, &mut rc, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
        }
        let h = rc.bottom;
        // GDI misdraws coordinates past 32k, so skip what is far off screen.
        if r.y + h > 0 && r.y < self.h {
            self.draw(R::new(r.x, r.y, r.w, h), s, f, color, DT_WORDBREAK);
        }
        h
    }

    pub fn width(&self, s: &str, f: Font) -> i32 {
        let text = wide(s);
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            SelectObject(self.dc, self.fonts[f as usize]);
            GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32 - 1, &mut size);
        }
        size.cx
    }

    pub fn present(&self, to: HDC) {
        unsafe { BitBlt(to, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
            self.fonts.iter().for_each(|&f| {
                DeleteObject(f);
            });
        }
    }
}
