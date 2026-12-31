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

pub const BG: u32 = 0x131417;
pub const PANEL: u32 = 0x1b1d21;
pub const RAISED: u32 = 0x26292f;
pub const HOVER: u32 = 0x2f333a;
pub const LINE: u32 = 0x2a2d33;
pub const TEXT: u32 = 0xe4e5e8;
pub const DIM: u32 = 0x8b9099;
pub const ACCENT: u32 = 0x4fa88b;
pub const WARN: u32 = 0xe0a84e;
pub const BAD: u32 = 0xd9645c;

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
                let i = (y * w + x) as usize;
                if cover >= 1.0 {
                    p[i] = color;
                } else if cover > 0.0 {
                    let mix = |s: u32| {
                        let a = (p[i] >> s & 0xff) as f32;
                        let b = (color >> s & 0xff) as f32;
                        ((a + (b - a) * cover) as u32) << s
                    };
                    p[i] = mix(16) | mix(8) | mix(0);
                }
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
