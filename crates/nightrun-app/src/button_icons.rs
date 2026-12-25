//! Icons of the button bar: the ready made ones drawn here, a picture file, or
//! the Windows icon of any other file (a program, a shortcut...).

use std::collections::HashMap;
use std::path::Path;

use egui::{ColorImage, TextureHandle, TextureId, TextureOptions};
use resvg::{tiny_skia, usvg};

/// Marks an icon setting as the name of a ready made icon.
const PREFIX: &str = "builtin:";

/// Files read here; anything else gets the icon Windows shows for it.
pub const PICTURES: [&str; 9] = ["png", "ico", "svg", "svgz", "jpg", "jpeg", "gif", "bmp", "webp"];

/// Name and drawing, on a 24x24 grid, of every ready made icon.
pub const BUILTIN: &[(&str, &str)] = &[
    ("terminal", r##"<rect x="1" y="3" width="22" height="18" rx="3" fill="#2b2f3a" stroke="#8a93a6"/><path d="M5 8l4 4-4 4" fill="none" stroke="#4ade80" stroke-width="2"/><path d="M11 16h7" stroke="#fff" stroke-width="2"/>"##),
    ("shell", r##"<rect x="1" y="3" width="22" height="18" rx="3" fill="#1d4ed8"/><path d="M5 7l6 5-6 5" fill="none" stroke="#fff" stroke-width="2.4"/><path d="M12 17h7" stroke="#fff" stroke-width="2.4"/>"##),
    ("play", r##"<circle cx="12" cy="12" r="11" fill="#22a55a"/><path d="M9 6.5l9 5.5-9 5.5z" fill="#fff"/>"##),
    ("stop", r##"<circle cx="12" cy="12" r="11" fill="#dc3c3c"/><rect x="7.5" y="7.5" width="9" height="9" rx="1" fill="#fff"/>"##),
    ("restart", r##"<circle cx="12" cy="12" r="11" fill="#e8892b"/><path d="M17.500 12a5.500 5.500 0 1 1-2-4.2" fill="none" stroke="#fff" stroke-width="2.4"/><path d="M13 4.500l6 1.500-3.500 5z" fill="#fff"/>"##),
    ("power", r##"<circle cx="12" cy="12" r="11" fill="#b4234a"/><path d="M8.500 8a6 6 0 1 0 7 0M12 5v7" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round"/>"##),
    ("folder", r##"<path d="M2 5h7l2 3h11v12H2z" fill="#d99a1e"/><path d="M2 10h20v10H2z" fill="#f4c34a"/>"##),
    ("folder-blue", r##"<path d="M2 5h7l2 3h11v12H2z" fill="#1f62b5"/><path d="M2 10h20v10H2z" fill="#4c97e8"/>"##),
    ("folder-green", r##"<path d="M2 5h7l2 3h11v12H2z" fill="#1f7a45"/><path d="M2 10h20v10H2z" fill="#3fbf73"/>"##),
    ("folder-red", r##"<path d="M2 5h7l2 3h11v12H2z" fill="#a82f36"/><path d="M2 10h20v10H2z" fill="#ea5a60"/>"##),
    ("document", r##"<path d="M4 1h11l5 5v17H4z" fill="#eef1f6" stroke="#7b8496"/><path d="M15 1v5h5" fill="none" stroke="#7b8496"/><path d="M7 10h10M7 13.500h10M7 17h7" stroke="#3b82f6" stroke-width="1.6"/>"##),
    ("edit", r##"<rect x="3" y="3" width="16" height="19" rx="2" fill="#eef1f6" stroke="#7b8496"/><path d="M9 17l1-4 9-10 3 3-9 10z" fill="#f4c34a" stroke="#8a5a10"/>"##),
    ("code", r##"<rect x="1" y="1" width="22" height="22" rx="5" fill="#6d4ac9"/><path d="M9 7l-5 5 5 5M15 7l5 5-5 5" fill="none" stroke="#fff" stroke-width="2.4"/>"##),
    ("git", r##"<rect x="4" y="4" width="16" height="16" rx="3" transform="rotate(45 12 12)" fill="#e5532d"/><path d="M9 8v8M9 9l6 4" stroke="#fff" stroke-width="1.8"/><circle cx="9" cy="8" r="2" fill="#fff"/><circle cx="9" cy="16" r="2" fill="#fff"/><circle cx="15" cy="13" r="2" fill="#fff"/>"##),
    ("database", r##"<path d="M3 5v14c0 2 4 3.500 9 3.500s9-1.500 9-3.500V5z" fill="#2f8fbf"/><ellipse cx="12" cy="5" rx="9" ry="3.500" fill="#6cc4ea"/><path d="M3 10c0 2 4 3.500 9 3.500s9-1.500 9-3.500M3 15c0 2 4 3.500 9 3.500s9-1.500 9-3.500" fill="none" stroke="#fff"/>"##),
    ("server", r##"<g fill="#4a5468" stroke="#9aa5bb"><rect x="2" y="2" width="20" height="6" rx="1.5"/><rect x="2" y="9" width="20" height="6" rx="1.5"/><rect x="2" y="16" width="20" height="6" rx="1.5"/></g><g fill="#4ade80"><circle cx="6" cy="5" r="1.4"/><circle cx="6" cy="12" r="1.4"/><circle cx="6" cy="19" r="1.4"/></g>"##),
    ("globe", r##"<circle cx="12" cy="12" r="10.500" fill="#2f7fe0"/><g fill="none" stroke="#fff" stroke-width="1.3"><ellipse cx="12" cy="12" rx="4.500" ry="10.500"/><path d="M1.500 12h21M3.500 6.500h17M3.500 17.500h17"/></g>"##),
    ("cloud", r##"<path d="M6 20a5 5 0 0 1-.5-10 7 7 0 0 1 13.500 1 4.600 4.600 0 0 1-1 9z" fill="#5ab4f0"/>"##),
    ("gear", r##"<path d="M10 1h4l.6 3 2 .9 2.700-1.700 2.800 2.800-1.700 2.700.9 2 3 .6v4l-3 .6-.9 2 1.700 2.700-2.800 2.800-2.700-1.700-2 .9-.6 3h-4l-.6-3-2-.9-2.700 1.700-2.800-2.8 1.700-2.700-.9-2-3-.6v-4l3-.6.9-2-1.700-2.700 2.800-2.800 2.700 1.700 2-.9z" fill="#8b96ab"/><circle cx="12" cy="12" r="3.500" fill="#2b2f3a"/>"##),
    ("wrench", r##"<path d="M21.500 6.500l-4 4-4-4 4-4a6.500 6.500 0 0 0-8 8.500l-7 7a2.800 2.800 0 0 0 4 4l7-7a6.500 6.500 0 0 0 8-8.500z" fill="#a9b4c8" stroke="#5c667a"/>"##),
    ("package", r##"<path d="M12 1l10 5v12l-10 5-10-5V6z" fill="#c8893a"/><path d="M2 6l10 5 10-5-10-5z" fill="#e8b267"/><path d="M12 11v12M7 3.500l10 5" stroke="#7a4e17" stroke-width="1.5"/>"##),
    ("download", r##"<circle cx="12" cy="12" r="11" fill="#0f8f8a"/><path d="M12 5v10M7 11l5 5 5-5M7 19h10" fill="none" stroke="#fff" stroke-width="2.4"/>"##),
    ("upload", r##"<circle cx="12" cy="12" r="11" fill="#3a6ea5"/><path d="M12 17V7M7 11l5-5 5 5M7 19h10" fill="none" stroke="#fff" stroke-width="2.4"/>"##),
    ("search", r##"<circle cx="10" cy="10" r="7" fill="#bfe0ff" stroke="#3b82f6" stroke-width="2.6"/><path d="M15 15l7 7" stroke="#8b96ab" stroke-width="3.6" stroke-linecap="round"/>"##),
    ("home", r##"<path d="M4 11h16v11H4z" fill="#e6e9f0"/><path d="M1 12L12 2l11 10z" fill="#d9534f"/><path d="M10 15h4v7h-4z" fill="#8a5a2b"/>"##),
    ("star", r##"<path d="M12 1l3.300 7 7.700.9-5.700 5.200 1.500 7.600L12 17.900l-6.800 3.800 1.500-7.600L1 8.900 8.700 8z" fill="#f5b92e"/>"##),
    ("heart", r##"<path d="M12 22C4 16 1 12 1 8a5.500 5.500 0 0 1 11-1 5.500 5.500 0 0 1 11 1c0 4-3 8-11 14z" fill="#e8476a"/>"##),
    ("bolt", r##"<path d="M14 1L4 14h6l-1 9 11-14h-7z" fill="#ffcc33" stroke="#b7791f"/>"##),
    ("rocket", r##"<path d="M12 1c5 4 6 10 4 16H8C6 11 7 5 12 1z" fill="#e6e9f0" stroke="#7b8496"/><circle cx="12" cy="9" r="2.500" fill="#3b82f6"/><path d="M8 12l-4 7 4-2zM16 12l4 7-4-2z" fill="#e5484d"/><path d="M9.500 18h5L12 23z" fill="#f59e0b"/>"##),
    ("bug", r##"<path d="M3 8l5 3M21 8l-5 3M2 15h6M22 15h-6M3 22l5-4M21 22l-5-4M9 4l2 3M15 4l-2 3" stroke="#8b96ab" stroke-width="1.8"/><ellipse cx="12" cy="15" rx="6" ry="8" fill="#e5484d"/><circle cx="12" cy="7" r="3" fill="#3a3f4b"/><path d="M12 9v14" stroke="#7d1f24" stroke-width="1.4"/>"##),
    ("lock", r##"<path d="M7 11V7a5 5 0 0 1 10 0v4" fill="none" stroke="#a9b4c8" stroke-width="2.6"/><rect x="4" y="10" width="16" height="12" rx="2" fill="#f4b73f"/><circle cx="12" cy="15" r="2" fill="#5c3d0a"/><path d="M12 15v4" stroke="#5c3d0a" stroke-width="1.6"/>"##),
    ("chart", r##"<rect x="3" y="12" width="5" height="10" fill="#3b82f6"/><rect x="10" y="6" width="5" height="16" fill="#22c55e"/><rect x="17" y="2" width="5" height="20" fill="#f59e0b"/>"##),
    ("picture", r##"<rect x="1" y="3" width="22" height="18" rx="2" fill="#7cc4f2"/><path d="M1 19l7-9 5 6 3-3 7 8v0H1z" fill="#2f9e5b"/><circle cx="17" cy="8" r="2.500" fill="#ffd54a"/>"##),
    ("music", r##"<circle cx="12" cy="12" r="11" fill="#c0489b"/><path d="M10 16V6l8-2v10" fill="none" stroke="#fff" stroke-width="2"/><circle cx="8" cy="16.500" r="2.500" fill="#fff"/><circle cx="16" cy="14.500" r="2.500" fill="#fff"/>"##),
    ("mail", r##"<rect x="1" y="4" width="22" height="16" rx="2" fill="#4c97e8"/><path d="M2 6l10 8 10-8" fill="none" stroke="#fff" stroke-width="2"/>"##),
    ("trash", r##"<path d="M5 7h14l-1.500 16h-11z" fill="#8b96ab"/><path d="M3 6h18M9 5V2h6v3" fill="none" stroke="#a9b4c8" stroke-width="2"/><path d="M9.500 10v10M14.500 10v10" stroke="#fff" stroke-width="1.4"/>"##),
];

/// What the icon setting holds for a ready made icon.
pub fn builtin(name: &str) -> String {
    format!("{PREFIX}{name}")
}

#[derive(Default)]
pub struct ButtonIcons {
    /// By icon and size in pixels, so each is drawn sharp at its size.
    cache: HashMap<(String, u32), Option<TextureHandle>>,
}

impl ButtonIcons {
    /// Reads picture files again, they may have been changed.
    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// The icon `spec` shown `size` points wide, `None` if it cannot be read.
    pub fn get(&mut self, ctx: &egui::Context, spec: &str, size: f32) -> Option<TextureId> {
        if spec.is_empty() {
            return None;
        }
        let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
        let key = (spec.to_string(), pixels);
        if !self.cache.contains_key(&key) {
            // The path is typed letter by letter, do not keep them all.
            if self.cache.len() > 500 {
                self.cache.clear();
            }
            let texture = render(spec, pixels)
                .map(|image| ctx.load_texture(spec, image, TextureOptions::LINEAR));
            self.cache.insert(key.clone(), texture);
        }
        self.cache.get(&key)?.as_ref().map(TextureHandle::id)
    }
}

fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PICTURES.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// A square picture `size` pixels wide of a ready made icon or a picture file.
fn render(spec: &str, size: u32) -> Option<ColorImage> {
    if let Some(name) = spec.strip_prefix(PREFIX) {
        let (_, body) = BUILTIN.iter().find(|(n, _)| *n == name)?;
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#
        );
        return vector(svg.as_bytes(), size);
    }
    let path = Path::new(spec);
    let meta = std::fs::metadata(path).ok()?;
    if !is_picture(path) {
        return shell_icon(path, meta.is_dir());
    }
    // Nothing that large is an icon, and it would stall the window.
    if !meta.is_file() || meta.len() > 16 << 20 {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    from_bytes(&data, &ext, size)
}

/// SVG or a raster picture as a square `size` pixels wide.
fn from_bytes(data: &[u8], ext: &str, size: u32) -> Option<ColorImage> {
    if ext.starts_with("svg") {
        vector(data, size)
    } else {
        raster(data, size)
    }
}

fn vector(data: &[u8], size: u32) -> Option<ColorImage> {
    // Loads the fonts of the system only when a drawing has text in it.
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let place = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    );
    resvg::render(&tree, place, &mut pixmap.as_mut());
    Some(ColorImage::from_rgba_premultiplied(
        [size as usize; 2],
        pixmap.data(),
    ))
}

fn raster(data: &[u8], size: u32) -> Option<ColorImage> {
    let picture = image::load_from_memory(data).ok()?;
    let picture = picture
        .resize(size, size, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let size = [picture.width() as usize, picture.height() as usize];
    let square = ColorImage::from_rgba_unmultiplied(size, picture.as_raw());
    // Pictures that are not square keep their shape.
    let side = size[0].max(size[1]);
    let (left, top) = ((side - size[0]) / 2, (side - size[1]) / 2);
    let mut out = ColorImage::filled([side; 2], egui::Color32::TRANSPARENT);
    for y in 0..size[1] {
        for x in 0..size[0] {
            out[(left + x, top + y)] = square[(x, y)];
        }
    }
    Some(out)
}

#[cfg(not(target_os = "windows"))]
fn shell_icon(_path: &Path, _is_dir: bool) -> Option<ColorImage> {
    None
}

#[cfg(target_os = "windows")]
use shell::load as shell_load;

#[cfg(target_os = "windows")]
fn shell_icon(path: &Path, is_dir: bool) -> Option<ColorImage> {
    shell_load(path, is_dir, true)
}

/// The icons Windows itself shows for files.
#[cfg(target_os = "windows")]
mod shell {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use egui::ColorImage;
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetObjectW, HGDIOBJ, SelectObject,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DI_NORMAL, DestroyIcon, DrawIconEx, GetIconInfo, HICON, ICONINFO,
    };

    pub fn load(path: &Path, is_dir: bool, real: bool) -> Option<ColorImage> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let attributes = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let mut flags = SHGFI_ICON | SHGFI_LARGEICON;
        if !real {
            flags |= SHGFI_USEFILEATTRIBUTES;
        }
        // SAFETY: the path is NUL terminated and the structure has the given size.
        unsafe {
            let mut info: SHFILEINFOW = std::mem::zeroed();
            let ok = SHGetFileInfoW(
                wide.as_ptr(),
                attributes,
                &mut info,
                size_of::<SHFILEINFOW>() as u32,
                flags,
            );
            if ok == 0 || info.hIcon.is_null() {
                return None;
            }
            let image = pixels(info.hIcon);
            DestroyIcon(info.hIcon);
            image
        }
    }

    /// # Safety
    /// `icon` must be a valid icon handle.
    unsafe fn pixels(icon: HICON) -> Option<ColorImage> {
        unsafe {
            let mut info: ICONINFO = std::mem::zeroed();
            if GetIconInfo(icon, &mut info) == 0 {
                return None;
            }
            let bmp = if info.hbmColor.is_null() {
                info.hbmMask
            } else {
                info.hbmColor
            };
            let mut bitmap: BITMAP = std::mem::zeroed();
            GetObjectW(
                bmp,
                size_of::<BITMAP>() as i32,
                (&mut bitmap as *mut BITMAP).cast(),
            );
            let w = bitmap.bmWidth.max(1);
            // A mask-only icon stores the AND mask above the XOR mask.
            let h = if info.hbmColor.is_null() {
                (bitmap.bmHeight / 2).max(1)
            } else {
                bitmap.bmHeight.max(1)
            };
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);

            let hdc = CreateCompatibleDC(std::ptr::null_mut());
            if hdc.is_null() {
                return None;
            }
            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            header.bmiHeader.biWidth = w;
            // Negative height asks for rows from the top.
            header.bmiHeader.biHeight = -h;
            header.bmiHeader.biPlanes = 1;
            header.bmiHeader.biBitCount = 32;
            header.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let hbmp = CreateDIBSection(
                hdc,
                &header,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if hbmp.is_null() || bits.is_null() {
                DeleteDC(hdc);
                return None;
            }
            let old = SelectObject(hdc, hbmp as HGDIOBJ);
            std::ptr::write_bytes(bits, 0, (w * h * 4) as usize);
            let drawn = DrawIconEx(hdc, 0, 0, icon, w, h, 0, std::ptr::null_mut(), DI_NORMAL);
            let mut data = vec![0u8; (w * h * 4) as usize];
            if drawn != 0 {
                std::ptr::copy_nonoverlapping(bits as *const u8, data.as_mut_ptr(), data.len());
            }
            SelectObject(hdc, old);
            DeleteObject(hbmp as HGDIOBJ);
            DeleteDC(hdc);
            if drawn == 0 {
                return None;
            }
            // DrawIconEx writes BGRA. Old icons leave alpha at zero.
            let opaque = data.chunks_exact(4).all(|p| p[3] == 0);
            for p in data.chunks_exact_mut(4) {
                p.swap(0, 2);
                if opaque && p[..3] != [0, 0, 0] {
                    p[3] = 255;
                }
            }
            let size = [w as usize, h as usize];
            Some(if opaque {
                ColorImage::from_rgba_unmultiplied(size, &data)
            } else {
                ColorImage::from_rgba_premultiplied(size, &data)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ready_made_icon_draws() {
        for (name, _) in BUILTIN {
            let image = render(&builtin(name), 30).unwrap_or_else(|| panic!("{name}"));
            assert!(image.pixels().iter().any(|p| p.a() > 0), "{name}");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn program_icon_loads() {
        assert!(render(r"C:\Windows\System32\cmd.exe", 32).is_some());
    }
}
