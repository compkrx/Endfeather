//! Icons: the app icon from app.ico, the unread badges drawn on top of it, and
//! conversion to Windows icon handles.

use windows::Win32::{
    Graphics::Gdi::{CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS},
    UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO},
};

const ICO: &[u8] = include_bytes!("../../app.ico");
const PING_RED: [u8; 3] = [237, 66, 69];

/// An RGBA image, row-major, top row first.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    fn blank(width: u32, height: u32) -> Self {
        Self { width, height, rgba: vec![0; (width * height * 4) as usize] }
    }

    /// Paints `color` at (x, y) with coverage `a` (0..1), over what's there.
    fn blend(&mut self, x: i32, y: i32, color: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || a <= 0.0 {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 4) as usize;
        let a = a.min(1.0);
        let dst_a = self.rgba[i + 3] as f32 / 255.0;
        let out_a = a + dst_a * (1.0 - a);
        for c in 0..3 {
            let src = color[c] as f32;
            let dst = self.rgba[i + c] as f32;
            let v = if out_a > 0.0 { (src * a + dst * dst_a * (1.0 - a)) / out_a } else { 0.0 };
            self.rgba[i + c] = v.round() as u8;
        }
        self.rgba[i + 3] = (out_a * 255.0).round() as u8;
    }
}

/// The largest image in app.ico no bigger than `max` pixels.
pub fn app_icon(max: u32) -> Option<Image> {
    let dir = ico::IconDir::read(std::io::Cursor::new(ICO)).ok()?;
    let entry = dir.entries().iter().filter(|e| e.width() <= max).max_by_key(|e| e.width())?;
    let img = entry.decode().ok()?;
    Some(Image { width: img.width(), height: img.height(), rgba: img.rgba_data().to_vec() })
}

/// The ping count shown on a badge.
pub fn badge_label(count: u32) -> String {
    if count > 9 { "9+".into() } else { count.to_string() }
}

/// The 32 px tray icon with a red count in the corner.
pub fn tray_badge(base: &Image, count: u32) -> Image {
    let mut img = if base.width == 32 { base.clone() } else { Image::blank(32, 32) };
    draw_count(&mut img, 13.0, 13.0, 19.0, count);
    img
}

/// The 16 px taskbar overlay: just the red count.
pub fn overlay_badge(count: u32) -> Image {
    let mut img = Image::blank(16, 16);
    draw_count(&mut img, 0.0, 0.0, 16.0, count);
    img
}

fn draw_count(img: &mut Image, x0: f32, y0: f32, size: f32, count: u32) {
    // Anti-aliased disc.
    let (cx, cy, r) = (x0 + size / 2.0, y0 + size / 2.0, size / 2.0);
    for y in y0 as i32..(y0 + size).ceil() as i32 {
        for x in x0 as i32..(x0 + size).ceil() as i32 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            img.blend(x, y, PING_RED, (r - d + 0.5).clamp(0.0, 1.0));
        }
    }
    // White digits from a 3x5 font, scaled to fit.
    let label = badge_label(count);
    let glyphs: Vec<&[u8; 5]> = label.chars().filter_map(glyph).collect();
    let scale = if glyphs.len() == 1 && size >= 16.0 { (size / 8.0).floor().max(1.0) as i32 } else { (size / 12.0).floor().max(1.0) as i32 };
    let w = glyphs.len() as i32 * 3 * scale + (glyphs.len() as i32 - 1) * scale;
    let h = 5 * scale;
    let left = (cx - w as f32 / 2.0).round() as i32;
    let top = (cy - h as f32 / 2.0).round() as i32;
    for (gi, g) in glyphs.iter().enumerate() {
        let gx = left + gi as i32 * 4 * scale;
        for (row, bits) in g.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.blend(gx + col * scale + dx, top + row as i32 * scale + dy, [255, 255, 255], 1.0);
                        }
                    }
                }
            }
        }
    }
}

/// 3x5 glyphs: one byte per row, high three bits are the pixels.
fn glyph(c: char) -> Option<&'static [u8; 5]> {
    const G: [[u8; 5]; 11] = [
        [0b111, 0b101, 0b101, 0b101, 0b111], // 0
        [0b010, 0b110, 0b010, 0b010, 0b111], // 1
        [0b111, 0b001, 0b111, 0b100, 0b111], // 2
        [0b111, 0b001, 0b111, 0b001, 0b111], // 3
        [0b101, 0b101, 0b111, 0b001, 0b001], // 4
        [0b111, 0b100, 0b111, 0b001, 0b111], // 5
        [0b111, 0b100, 0b111, 0b101, 0b111], // 6
        [0b111, 0b001, 0b010, 0b010, 0b010], // 7
        [0b111, 0b101, 0b111, 0b101, 0b111], // 8
        [0b111, 0b101, 0b111, 0b001, 0b111], // 9
        [0b000, 0b010, 0b111, 0b010, 0b000], // +
    ];
    match c {
        '0'..='9' => Some(&G[c as usize - '0' as usize]),
        '+' => Some(&G[10]),
        _ => None,
    }
}

/// A Windows icon handle owning its image. Destroyed on drop.
pub struct Icon(pub HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

impl Icon {
    pub fn from_image(img: &Image) -> Option<Icon> {
        unsafe {
            let header = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: img.width as i32,
                biHeight: -(img.height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            // Windows wants premultiplied BGRA.
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, img.rgba.len());
            for (d, s) in dst.chunks_exact_mut(4).zip(img.rgba.chunks_exact(4)) {
                let a = s[3] as u32;
                d[0] = (s[2] as u32 * a / 255) as u8;
                d[1] = (s[1] as u32 * a / 255) as u8;
                d[2] = (s[0] as u32 * a / 255) as u8;
                d[3] = s[3];
            }
            let mask = CreateBitmap(img.width as i32, img.height as i32, 1, 1, None);
            let ii = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let icon = CreateIconIndirect(&ii).ok();
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            icon.map(Icon)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(badge_label(3), "3");
        assert_eq!(badge_label(9), "9");
        assert_eq!(badge_label(10), "9+");
    }

    #[test]
    fn app_icon_has_sizes() {
        assert_eq!(app_icon(32).unwrap().width, 32);
        assert!(app_icon(256).unwrap().width >= 48);
    }

    #[test]
    fn badges_draw_red_and_white() {
        let base = app_icon(32).unwrap();
        for n in [1, 7, 12] {
            let b = tray_badge(&base, n);
            assert_eq!(b.rgba.len(), 32 * 32 * 4);
            // Centre of the badge disc (22, 22) is red or white text.
            let px = |x: u32, y: u32| &b.rgba[((y * 32 + x) * 4) as usize..][..4];
            assert!(b.rgba.chunks(4).any(|p| p[0] == 255 && p[1] == 255 && p[2] == 255 && p[3] == 255), "white digits for {n}");
            assert_eq!(px(30, 22)[3], 255, "disc edge is opaque for {n}");
            let o = overlay_badge(n);
            assert_eq!(o.rgba.len(), 16 * 16 * 4);
            assert_eq!(o.rgba[3], 0, "corner stays transparent");
        }
    }
}
