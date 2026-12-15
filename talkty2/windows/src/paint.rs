//! Small, double-buffered native surface. UI dimensions are logical 96-DPI units.
use anyhow::{Result, ensure};
use std::{collections::HashMap, path::Path, ptr::null_mut};
use talkty::desktop::wide;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};
pub type Box2 = [i32; 4];
pub const LILAC: u32 = 0xb3a0ff;
pub const BG: u32 = 0x101114;
pub const CARD: u32 = 0x191b20;
pub const HOVER: u32 = 0x23252c;
pub const EDGE: u32 = 0x292b31;
pub const INPUT: u32 = 0x1b1d22;
pub const WHITE: u32 = 0xf5f5f7;
pub const LIGHT: u32 = 0xc4c7d2;
pub const DIM: u32 = 0x9c9fa9;
pub const RED: u32 = 0xff7270;
pub const GREEN: u32 = 0x72d9ab;
pub const AMBER: u32 = 0xf5bd6a;
pub const DARK_RED: u32 = 0x382226;
pub const W: i32 = 540;
pub const H: i32 = 648;
// The painted surface is 122 by 34 logical pixels. The rest is soft shadow.
pub const PILL_W: i32 = 142;
pub const PILL_H: i32 = 54;
pub fn color(rgb: u32) -> u32 {
    (rgb & 255) << 16 | (rgb & 0xff00) | rgb >> 16
}
pub fn scale(dpi: u32, x: i32) -> i32 {
    (x * dpi as i32 + 48) / 96
}
pub fn inside([x, y, w, h]: Box2, pt: (i32, i32)) -> bool {
    pt.0 >= x && pt.0 < x + w && pt.1 >= y && pt.1 < y + h
}
pub fn font(dpi: u32, size: i32, weight: i32, face: &str) -> HFONT {
    unsafe {
        CreateFontW(
            -scale(dpi, size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide(face).as_ptr(),
        )
    }
}
pub struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
    dpi: u32,
    fonts: HashMap<(i32, i32, bool), HFONT>,
    plate: Vec<u32>,
    alpha: Vec<u8>,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
            for f in self.fonts.values() {
                DeleteObject(*f);
            }
        }
    }
}
impl Canvas {
    pub fn new(w: i32, h: i32, dpi: u32) -> Result<Self> {
        let width = scale(dpi, w);
        let height = scale(dpi, h);
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            ensure!(!dc.is_null(), "Cannot open drawing context");
            let desc = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &desc, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                anyhow::bail!("Cannot allocate drawing surface")
            }
            let previous = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            Ok(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
                dpi,
                fonts: HashMap::new(),
                plate: Vec::new(),
                alpha: Vec::new(),
            })
        }
    }
    pub fn blit(&self, dest: HDC) {
        unsafe {
            BitBlt(dest, 0, 0, self.width, self.height, self.dc, 0, 0, SRCCOPY);
        }
    }
    pub fn show(&self, w: HWND) {
        unsafe {
            let dest = GetDC(w);
            self.blit(dest);
            ReleaseDC(w, dest);
        }
    }
    pub fn include_edit(&self, child: HWND, x: i32, y: i32) {
        unsafe {
            let mut r = RECT::default();
            GetClientRect(child, &mut r);
            let temp = CreateCompatibleDC(self.dc);
            let bitmap = CreateCompatibleBitmap(self.dc, r.right, r.bottom);
            let prev = SelectObject(temp, bitmap);
            UpdateWindow(child);
            IntersectClipRect(temp, 0, 0, r.right, r.bottom);
            SendMessageW(
                child,
                WM_PRINTCLIENT,
                temp as usize,
                (PRF_CLIENT | PRF_ERASEBKGND) as isize,
            );
            SendMessageW(child, WM_PAINT, temp as usize, 0);
            BitBlt(
                self.dc,
                scale(self.dpi, x),
                scale(self.dpi, y),
                r.right,
                r.bottom,
                temp,
                0,
                0,
                SRCCOPY,
            );
            SelectObject(temp, prev);
            DeleteObject(bitmap);
            DeleteDC(temp);
        }
    }
    pub fn png(&self, path: &Path) -> Result<()> {
        unsafe {
            GdiFlush();
        }
        let layered = !self.alpha.is_empty();
        let mut rgb =
            Vec::with_capacity((self.width * self.height * (if layered { 4 } else { 3 })) as usize);
        // SAFETY: the top-down 32-bit DIB is still selected and GDI is flushed.
        let data = unsafe {
            std::slice::from_raw_parts(self.bits, (self.width * self.height * 4) as usize)
        };
        for (index, px) in data.chunks_exact(4).enumerate() {
            rgb.extend([px[2], px[1], px[0]]);
            if layered {
                rgb.push(self.alpha[index])
            }
        }
        let mut enc = png::Encoder::new(
            std::fs::File::create(path)?,
            self.width as u32,
            self.height as u32,
        );
        enc.set_color(if layered {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgb)?;
        Ok(())
    }
    pub fn rect(&self, [x, y, w, h]: Box2, radius: i32, fill: u32) {
        let d = self.dpi;
        let x1 = scale(d, x);
        let y1 = scale(d, y);
        let x2 = scale(d, x + w);
        let y2 = scale(d, y + h);
        let r = scale(d, radius).min((x2 - x1) / 2).min((y2 - y1) / 2);
        assert!(
            x1 >= 0 && y1 >= 0 && x2 <= self.width && y2 <= self.height && x2 >= x1 && y2 >= y1,
            "surface bounds {x} {y} {w} {h}"
        );
        unsafe {
            if r == 0 {
                let brush = CreateSolidBrush(color(fill));
                FillRect(
                    self.dc,
                    &RECT {
                        left: x1,
                        top: y1,
                        right: x2,
                        bottom: y2,
                    },
                    brush,
                );
                DeleteObject(brush);
                return;
            }
            // Draw the center once and blend corner coverage on the backing DIB.
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(
                self.bits.cast::<u32>(),
                (self.width * self.height) as usize,
            );
            for row in y1..y2 {
                let base = (row * self.width) as usize;
                let dy = (r - (row - y1).min(y2 - 1 - row)).max(0);
                let inset = if dy == 0 {
                    0.
                } else {
                    r as f32 - ((r * r) as f32 - (dy as f32 - 0.5).powi(2)).max(0.).sqrt()
                };
                let a = inset.floor() as i32;
                let start = base + (x1 + a) as usize;
                let end = base + (x2 - a) as usize;
                if start >= end {
                    continue;
                }
                if inset.fract() > 0. {
                    let k = (inset.fract() * 256.) as u32;
                    for idx in [start, end - 1] {
                        let bg = pixels[idx];
                        let mut v = 0;
                        for shift in [0, 8, 16] {
                            v |= ((((bg >> shift) & 255) * k + ((fill >> shift) & 255) * (256 - k))
                                >> 8)
                                << shift
                        }
                        pixels[idx] = v;
                    }
                    if end > start + 2 {
                        pixels[start + 1..end - 1].fill(fill)
                    }
                } else {
                    pixels[start..end].fill(fill)
                }
            }
        }
    }
    pub fn rule(&self, y: i32) {
        self.rect([24, y, W - 48, 1], 0, EDGE)
    }
    fn label(&mut self, t: &str, [x, y, w, h]: Box2, size: i32, weight: i32, col: u32, style: u32) {
        let icon = weight == 0;
        let d = self.dpi;
        let f = *self.fonts.entry((size, weight, icon)).or_insert_with(|| {
            font(
                d,
                size,
                if icon { 400 } else { weight },
                if icon {
                    "Segoe MDL2 Assets"
                } else {
                    "Segoe UI Variable Text"
                },
            )
        });
        let mut r = RECT {
            left: scale(d, x),
            top: scale(d, y),
            right: scale(d, x + w),
            bottom: scale(d, y + h),
        };
        let t = wide(t);
        unsafe {
            let prev = SelectObject(self.dc, f);
            SetTextColor(self.dc, color(col));
            DrawTextW(
                self.dc,
                t.as_ptr(),
                t.len() as i32 - 1,
                &mut r,
                style | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(self.dc, prev);
        }
    }
    pub fn text(&mut self, t: &str, b: Box2, size: i32, weight: i32, col: u32) {
        self.label(t, b, size, weight, col, DT_VCENTER | DT_SINGLELINE)
    }
    pub fn middle(&mut self, t: &str, b: Box2, size: i32, weight: i32, col: u32) {
        self.label(
            t,
            b,
            size,
            weight,
            col,
            DT_VCENTER | DT_SINGLELINE | DT_CENTER,
        )
    }
    pub fn wrap(&mut self, t: &str, b: Box2, size: i32, col: u32) {
        self.label(t, b, size, 400, col, DT_WORDBREAK | DT_EDITCONTROL)
    }
    pub fn brand(&self, x: i32, y: i32) {
        for (i, h) in [13, 23, 17].iter().enumerate() {
            self.rect([x + i as i32 * 7, y + (24 - h) / 2, 5, *h], 3, RED)
        }
    }
}

pub fn blend(a: u32, b: u32, k: f32) -> u32 {
    let t = (k.clamp(0., 1.) * 256.) as u32;
    let mut out = 0;
    for shift in [0, 8, 16] {
        out |= ((((a >> shift) & 255) * (256 - t) + ((b >> shift) & 255) * t) >> 8) << shift;
    }
    out
}
impl Canvas {
    pub fn at_dpi(&self, dpi: u32) -> bool {
        self.dpi == dpi
    }
    // Rounded line segments in logical coordinates with coverage-based edges.
    pub fn stroke(&self, pts: &[(f32, f32)], width: f32, col: u32) {
        let s = self.dpi as f32 / 96.;
        let r = width * s * 0.5;
        let edge = r + 0.5;
        let stride = self.width as usize;
        let pixels = unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits.cast::<u32>(), stride * self.height as usize)
        };
        for ab in pts.windows(2) {
            let (ax, ay) = (ab[0].0 * s, ab[0].1 * s);
            let (bx, by) = (ab[1].0 * s, ab[1].1 * s);
            let (dx, dy) = (bx - ax, by - ay);
            let len = (dx * dx + dy * dy).max(0.0001);
            let left = ((ax.min(bx) - edge).floor() as i32).max(0);
            let top = ((ay.min(by) - edge).floor() as i32).max(0);
            let right = ((ax.max(bx) + edge).ceil() as i32).min(self.width);
            let bottom = ((ay.max(by) + edge).ceil() as i32).min(self.height);
            for y in top..bottom {
                for x in left..right {
                    let (u, v) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
                    let t = ((u * dx + v * dy) / len).clamp(0., 1.);
                    let (u, v) = (u - dx * t, v - dy * t);
                    let d = u * u + v * v;
                    if d < edge * edge {
                        let index = y as usize * stride + x as usize;
                        pixels[index] = blend(pixels[index], col, edge - d.sqrt());
                    }
                }
            }
        }
    }
    pub fn arc(&self, center: (f32, f32), r: f32, range: (f32, f32), width: f32, col: u32) {
        let n = ((range.1 - range.0).abs() * r / 3.).ceil().max(8.) as usize;
        let mut points = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let t = range.0 + (range.1 - range.0) * i as f32 / n as f32;
            points.push((center.0 + t.cos() * r, center.1 + t.sin() * r))
        }
        self.stroke(&points, width, col)
    }
}

impl Canvas {
    // Precompute the small capsule's subpixel edge, inner hairline and shadow
    // once per DPI. GDI text drawing does not preserve the DIB's alpha byte.
    pub fn capsule(&mut self) {
        if self.plate.is_empty() {
            let scale = self.dpi as f32 / 96.;
            let w = self.width as f32 / scale;
            let radius = 17.;
            let center_y = 25.;
            for y in 0..self.height {
                let v = (y as f32 + 0.5) / scale - center_y;
                for x in 0..self.width {
                    let u = (((x as f32 + 0.5) / scale - w * 0.5).abs() - (w * 0.5 - radius - 10.))
                        .max(0.);
                    let distance = (u * u + v * v).sqrt() - radius;
                    let edge = (0.5 - distance * scale).clamp(0., 1.);
                    let shadow_depth = ((u * u + (v - 2.7).powi(2)).sqrt() - radius).max(0.);
                    let shadow = 0.22 * (-shadow_depth * shadow_depth / 36.).exp();
                    let a = edge * 0.96 + (1. - edge) * shadow;
                    let sheen = (1. - (v + radius) / (2. * radius)).clamp(0., 1.);
                    let base = blend(0x17181c, 0x24252a, sheen);
                    let edge_light = (1.15 + distance * scale).clamp(0., 1.);
                    let tint = blend(base, 0xffffff, edge_light * (0.075 + 0.067 * sheen));
                    self.plate
                        .push(blend(0x000000, tint, edge * 0.96 / a.max(0.001)));
                    self.alpha.push((a * 255.).round() as u8);
                }
            }
        }
        // SAFETY: the top-down 32-bit DIB owns width*height pixels and
        // all pending GDI draws are flushed before CPU writes.
        unsafe {
            GdiFlush();
            std::ptr::copy_nonoverlapping(
                self.plate.as_ptr(),
                self.bits.cast::<u32>(),
                self.plate.len(),
            );
        }
    }
    pub fn level_bar(&self, x: f32, cy: f32, height: f32, color: u32) {
        let s = self.dpi as f32 / 96.;
        let width = (2.25 * s).round().max(2.);
        let x = ((x * s - width / 2.).round() + width / 2.) / s;
        let half = ((height * s).round().max(width) - width).max(0.05) / (2. * s);
        self.stroke(&[(x, cy - half), (x, cy + half)], width / s, color)
    }
    pub fn show_layer(&mut self, w: HWND, x: i32, y: i32, opacity: u8) -> Result<()> {
        ensure!(
            self.alpha.len() == (self.width * self.height) as usize,
            "Missing overlay surface"
        );
        // UpdateLayeredWindow expects premultiplied BGRA. Each frame starts
        // from the immutable, unpremultiplied plate above.
        unsafe {
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(self.bits.cast::<u32>(), self.alpha.len());
            for (p, &alpha) in pixels.iter_mut().zip(self.alpha.iter()) {
                let a = alpha as u32;
                let channel = |shift: u32| ((((*p >> shift) & 255) * a + 127) / 255) << shift;
                *p = (a << 24) | channel(0) | channel(8) | channel(16);
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: opacity,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                w,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: self.width,
                    cy: self.height,
                },
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            ensure!(
                ok != 0,
                "Overlay update failed: {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }
}

impl Canvas {
    // Diagnostic reads only the client area of our isolated synthetic window.
    pub fn print_client(&self, w: HWND) {
        unsafe {
            SendMessageW(w, WM_PRINTCLIENT, self.dc as usize, PRF_CLIENT as isize);
        }
    }
    // Used only by the synthetic, transparent HUD verification path.
    pub fn fingerprint(&self) -> u64 {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits.cast::<u32>(), (self.width * self.height) as usize)
                .iter()
                .fold(0u64, |h, p| h.rotate_left(7) ^ u64::from(*p))
        }
    }
    pub fn region_fingerprint(&self, [x, y, w, h]: Box2) -> u64 {
        // Used on a synthetic client to distinguish a moving meter from an
        // unrelated spinner or status change elsewhere in the window.
        let left = scale(self.dpi, x) as usize;
        let right = scale(self.dpi, x + w) as usize;
        unsafe {
            GdiFlush();
            let pixels = std::slice::from_raw_parts(
                self.bits.cast::<u32>(),
                (self.width * self.height) as usize,
            );
            let mut hash = 0xcbf29ce484222325u64;
            for row in scale(self.dpi, y)..scale(self.dpi, y + h) {
                let base = (row * self.width) as usize;
                for pixel in &pixels[base + left..base + right] {
                    hash = (hash ^ u64::from(pixel & 0x00ff_ffff)).wrapping_mul(0x100000001b3);
                }
            }
            hash
        }
    }
    pub fn same_pixels(&self, other: &Self) -> bool {
        if self.width != other.width || self.height != other.height {
            return false;
        }
        unsafe {
            GdiFlush();
            let n = (self.width * self.height) as usize;
            let a = std::slice::from_raw_parts(self.bits.cast::<u32>(), n);
            let b = std::slice::from_raw_parts(other.bits.cast::<u32>(), n);
            a.iter().zip(b).all(|(x, y)| (x ^ y) & 0x00ff_ffff == 0)
        }
    }
}
