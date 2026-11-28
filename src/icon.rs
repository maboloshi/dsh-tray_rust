//! Tray icon drawing: a status ring plus a token-availability dot.
//!
//! Pixels are rendered into a 32bpp DIB and wrapped with `CreateIconIndirect`,
//! so each DPI gets a real rendering instead of a resampled bitmap.

use std::ffi::c_void;

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HGDIOBJ,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconState {
    Stopped,
    Starting,
    Running,
    External,
    Unmanaged,
    Restarting,
    Failed,
}

#[derive(Clone, Copy)]
struct Rgb {
    r: f32,
    g: f32,
    b: f32,
}

const GRAY: Rgb = Rgb {
    r: 0x9A as f32,
    g: 0xA0 as f32,
    b: 0xA6 as f32,
};
const AMBER: Rgb = Rgb {
    r: 0xE0 as f32,
    g: 0xA0 as f32,
    b: 0x2C as f32,
};
const GREEN: Rgb = Rgb {
    r: 0x2E as f32,
    g: 0xAE as f32,
    b: 0x5E as f32,
};
const BLUE: Rgb = Rgb {
    r: 0x1A as f32,
    g: 0x73 as f32,
    b: 0xE8 as f32,
};
const RED: Rgb = Rgb {
    r: 0xD6 as f32,
    g: 0x4A as f32,
    b: 0x4A as f32,
};

fn color(state: IconState) -> Rgb {
    match state {
        IconState::Stopped => GRAY,
        IconState::Starting | IconState::Restarting => AMBER,
        IconState::Running => GREEN,
        IconState::External | IconState::Unmanaged => BLUE,
        IconState::Failed => RED,
    }
}

/// Create a tray icon of `size` pixels. The caller owns the handle and must
/// destroy it with `DestroyIcon`.
pub fn create(state: IconState, has_token: bool, size: i32) -> HICON {
    let pixels = render(state, has_token, size.max(16) as usize);
    unsafe { icon_from_pixels(&pixels, size.max(16)) }
}

/// Render one icon into premultiplied BGRA pixels. Split out for tests.
fn render(state: IconState, has_token: bool, size: usize) -> Vec<u32> {
    let n = size.max(16);
    let s = n as f32;
    let c = s / 2.0;
    let outer = s * 0.38;
    let ring_w = (s * 0.13).max(1.4);
    let dot_r = s * 0.12;
    let dot_w = (s * 0.07).max(1.2);
    let mut pixels = vec![0u32; n * n];
    let rgb = color(state);
    // Two samples per axis are enough for a 16px icon and cheap enough for 64px.
    let samples = 2.0f32;

    for y in 0..n {
        for x in 0..n {
            let mut a = 0.0f32;
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + (sx as f32 + 0.5) / samples;
                    let py = y as f32 + (sy as f32 + 0.5) / samples;
                    let cov = coverage(px, py, c, outer, ring_w, dot_r, dot_w, state, has_token);
                    if cov > 0.0 {
                        a += cov;
                        r += rgb.r * cov;
                        g += rgb.g * cov;
                        b += rgb.b * cov;
                    }
                }
            }
            let inv = 1.0 / (samples * samples);
            let a = (a * inv).clamp(0.0, 1.0);
            let r = (r * inv).clamp(0.0, 255.0) as u32;
            let g = (g * inv).clamp(0.0, 255.0) as u32;
            let b = (b * inv).clamp(0.0, 255.0) as u32;
            let a = (a * 255.0).round() as u32;
            pixels[y * n + x] = b | (g << 8) | (r << 16) | (a << 24);
        }
    }
    pixels
}

#[allow(clippy::too_many_arguments)]
fn coverage(
    x: f32,
    y: f32,
    c: f32,
    outer: f32,
    ring_w: f32,
    dot_r: f32,
    dot_w: f32,
    state: IconState,
    has_token: bool,
) -> f32 {
    let dx = x - c;
    let dy = y - c;
    let d = (dx * dx + dy * dy).sqrt();
    let ring = band(d, outer - ring_w / 2.0, ring_w);
    match state {
        IconState::Stopped => ring,
        IconState::Failed => {
            // A diagonal cross inside the ring.
            let len = c * 0.42;
            let half = (c * 0.10).max(0.8);
            let dl = ((dx - dy).abs()) / std::f32::consts::SQRT_2;
            let dr = ((dx + dy).abs()) / std::f32::consts::SQRT_2;
            let cross = (band(dl, 0.0, half * 2.0).max(band(dr, 0.0, half * 2.0)))
                * if d < len { 1.0 } else { 0.0 };
            ring.max(cross)
        }
        IconState::External | IconState::Unmanaged => ring.max(band(d, dot_r, dot_w)),
        IconState::Running if !has_token => ring.max(band(d, dot_r, dot_w)),
        IconState::Running | IconState::Starting | IconState::Restarting => {
            ring.max(disc(d, dot_r))
        }
    }
}

/// 1.0 inside a disc, fading to 0 across roughly one pixel.
fn disc(d: f32, radius: f32) -> f32 {
    (radius - d + 0.5).clamp(0.0, 1.0)
}

/// 1.0 on a circle of `radius` with `width` thickness.
fn band(d: f32, radius: f32, width: f32) -> f32 {
    let half = (width / 2.0).max(0.5);
    (half - (d - radius).abs() + 0.5).clamp(0.0, 1.0)
}

unsafe fn icon_from_pixels(pixels: &[u32], size: i32) -> HICON {
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if dib.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr() as *const c_void, bits, pixels.len() * 4);
        let mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: dib,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(dib as HGDIOBJ);
        if !mask.is_null() {
            DeleteObject(mask as HGDIOBJ);
        }
        icon
    }
}

pub fn destroy(icon: HICON) {
    if !icon.is_null() {
        unsafe {
            DestroyIcon(icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_renders_a_full_buffer() {
        for state in [
            IconState::Stopped,
            IconState::Starting,
            IconState::Running,
            IconState::External,
            IconState::Unmanaged,
            IconState::Restarting,
            IconState::Failed,
        ] {
            for size in [16, 32, 64] {
                let pixels = render(state, true, size);
                assert_eq!(pixels.len(), size * size);
                assert!(pixels.iter().any(|p| p >> 24 > 0), "{state:?} is empty");
            }
        }
    }

    #[test]
    fn a_missing_token_changes_the_center() {
        let with = render(IconState::Running, true, 32);
        let without = render(IconState::Running, false, 32);
        assert_ne!(with, without);
    }
}
