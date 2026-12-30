use anyhow::Result;
use image::{DynamicImage, ImageFormat, RgbaImage};
pub use kopipe_core::PopupPlacement;
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ClipboardPoller, ColorPickerBackend, ColorValue, KopipeConfig,
    NewHistoryEntry, PasteBackend, PasteStrategy, ThemePalette, WindowContext,
    WindowContextBackend, file_uri::path_to_file_uri,
};
use std::io::Cursor;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};

#[derive(Debug, Default, Clone)]
pub struct WindowsClipboardBackend;

#[derive(Debug, Clone)]
pub struct WindowsWindowBackend {
    #[allow(dead_code)]
    config: KopipeConfig,
}

impl WindowsWindowBackend {
    pub fn new(config: KopipeConfig) -> Self {
        Self { config }
    }
}

#[derive(Debug, Default, Clone)]
pub struct WindowsColorPickerBackend;

/// Extract the executable file name from a Windows path (e.g. `C:\Program Files\...\WindowsTerminal.exe`).
pub fn extract_exe_name(full_path: &str) -> String {
    full_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(full_path)
        .trim()
        .to_string()
}

/// Parse a hex HWND string formatted as `0x...` into a raw pointer-sized integer.
pub fn parse_hwnd_address(addr: &str) -> Option<usize> {
    let trimmed = addr.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))?;
    usize::from_str_radix(hex, 16).ok().filter(|&v| v != 0)
}

#[cfg(any(target_os = "windows", test))]
fn can_send_input(target: Option<&WindowContext>, foreground: usize) -> bool {
    target
        .and_then(|t| t.address.as_deref())
        .and_then(parse_hwnd_address)
        == Some(foreground)
}

#[cfg(any(target_os = "windows", test))]
fn history_excluded(bytes: Option<&[u8]>) -> Option<bool> {
    // CanIncludeInClipboardHistory is a DWORD. Never treat an unreadable
    // or malformed opt-out as permission to record.
    match u32::from_le_bytes(bytes?.get(..4)?.try_into().ok()?) {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Convert a Win32 `COLORREF` (`0x00BBGGRR`) into `ColorValue`.
pub fn bgr_colorref_to_color_value(colorref: u32) -> ColorValue {
    ColorValue {
        r: (colorref & 0xff) as u8,
        g: ((colorref >> 8) & 0xff) as u8,
        b: ((colorref >> 16) & 0xff) as u8,
        a: 255,
    }
}

/// Decode percent-encoded `file://` URIs into Windows filesystem paths.
pub fn file_uris_to_windows_paths(uri_list: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in uri_list.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let normalized = if let Some(rest) = trimmed.strip_prefix("file:///") {
            percent_decode(rest)
        } else if let Some(rest) = trimmed.strip_prefix("file://") {
            let decoded = percent_decode(rest);
            if decoded.is_empty() || decoded.as_bytes().get(1) == Some(&b':') {
                decoded
            } else {
                format!("//{decoded}")
            }
        } else {
            trimmed.to_string()
        }
        .replace('/', "\\");
        if !normalized.is_empty() {
            out.push(normalized);
        }
    }
    out
}

/// Encode Windows filesystem paths into a `text/uri-list` payload (`file:///C:/...`).
pub fn windows_paths_to_file_uris(paths: &[String]) -> String {
    paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(|p| path_to_file_uri(Path::new(p)))
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(any(target_os = "windows", test))]
fn rgba_to_dib(rgba: RgbaImage) -> Option<Vec<u8>> {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let pixel_bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut dib = Vec::with_capacity(40 + pixel_bytes);
    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight (positive = bottom-up)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    for y in (0..h).rev() {
        for x in 0..w {
            let p = rgba.get_pixel(x, y);
            dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]); // BGRA
        }
    }
    Some(dib)
}

#[cfg(any(target_os = "windows", test))]
fn set_image<G>(
    bytes: &[u8],
    png_fmt: u32,
    dib_fmt: u32,
    open_for_write: impl FnOnce() -> Result<G>,
    mut write: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    // Validate and prepare both formats before locking or emptying the clipboard.
    let image = image::load_from_memory(bytes)?;
    let mut encoded = Vec::new();
    let png = if png_fmt == 0 {
        None
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(bytes)
    } else {
        image
            .write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
            .ok()
            .map(|_| encoded.as_slice())
    };
    let dib = rgba_to_dib(image.into_rgba8());
    let formats = [(png_fmt, png), (dib_fmt, dib.as_deref())];
    let mut available = formats
        .into_iter()
        .filter_map(|(format, data)| data.map(|bytes| (format, bytes)));
    let Some((format, bytes)) = available.next() else {
        anyhow::bail!("failed to encode image for Windows clipboard");
    };

    let _guard = open_for_write()?;
    let mut result = write(format, bytes);
    for (format, bytes) in available {
        // Offer every format, even after a successful write.
        result = result.or(write(format, bytes));
    }
    result
}

/// Convert a Win32 `CF_DIB` buffer (24-bit or 32-bit BI_RGB / BI_BITFIELDS) into PNG bytes.
pub fn dib_to_png(dib: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || dib.len() < header_size {
        return None;
    }
    let width_i32 = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height_i32 = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bpp = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;

    if width_i32 <= 0 || height_i32 == 0 {
        return None;
    }
    let w = width_i32 as u32;
    let top_down = height_i32 < 0;
    let h = height_i32.unsigned_abs();
    if w > 16384 || h > 16384 {
        return None;
    }

    // BI_RGB = 0, BI_BITFIELDS = 3
    if compression != 0 && compression != 3 {
        return None;
    }
    let extra_masks = if compression == 3 && header_size == 40 {
        12
    } else {
        0
    };
    let palette_bytes = if bpp <= 8 {
        let entries = if colors_used > 0 {
            colors_used
        } else {
            1usize << bpp
        };
        entries * 4
    } else {
        colors_used * 4
    };
    let data_offset = header_size + extra_masks + palette_bytes;
    if dib.len() < data_offset {
        return None;
    }
    let pixels = &dib[data_offset..];

    if bpp != 24 && bpp != 32 {
        return None;
    }
    let bytes_per_pixel = (bpp / 8) as usize;
    let row_stride = ((w as usize * bytes_per_pixel) + 3) & !3;
    let required = row_stride.checked_mul(h as usize)?;
    if pixels.len() < required {
        return None;
    }

    let mut rgba = RgbaImage::new(w, h);
    let mut any_non_zero_alpha = false;
    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y } as usize;
        let row = &pixels[src_y * row_stride..src_y * row_stride + w as usize * bytes_per_pixel];
        for x in 0..w {
            let off = x as usize * bytes_per_pixel;
            let b = row[off];
            let g = row[off + 1];
            let r = row[off + 2];
            let a = if bytes_per_pixel == 4 {
                let av = row[off + 3];
                if av != 0 {
                    any_non_zero_alpha = true;
                }
                av
            } else {
                255
            };
            rgba.put_pixel(x, y, image::Rgba([r, g, b, a]));
        }
    }

    // Many Windows apps (GDI BitBlt / Snipping) emit 32-bit DIBs with alpha channel all 0.
    if bytes_per_pixel == 4 && !any_non_zero_alpha {
        for px in rgba.pixels_mut() {
            px[3] = 255;
        }
    }

    let mut png = Vec::new();
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .ok()?;
    Some((png, w, h))
}

pub fn windows_light_palette() -> ThemePalette {
    ThemePalette {
        name: "Windows Light".to_string(),
        background: 0xf3f3f3,
        surface: 0xffffff,
        foreground: 0x1b1b1b,
        muted: 0x5c5c5c,
        accent: 0x0067c0,
        border: 0xd9d9d9,
        selection_bg: 0xe5f1fb,
        selection_fg: 0x1b1b1b,
    }
}

#[cfg(any(target_os = "windows", test))]
fn valid_sequence(sequence: u32) -> Option<u32> {
    (sequence != 0).then_some(sequence)
}

#[cfg(target_os = "windows")]
pub use win32::clipboard_sequence;

#[cfg(target_os = "windows")]
mod win32 {
    use super::*;
    use kopipe_core::{
        ContentKind, PasswordManagerPolicy, WorkAreaRect, classify_text, compute_popup_placement,
        extract_cf_html_fragment, html_from_clipboard, wrap_cf_html,
    };
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use std::thread;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        ClientToScreen, GetDC, GetMonitorInfoW, GetPixel, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromPoint, ReleaseDC,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
    };
    use windows_sys::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextW,
        GetWindowThreadProcessId, SetForegroundWindow, USER_DEFAULT_SCREEN_DPI,
    };

    const HTML_FORMAT: &str = "HTML Format";

    fn to_wide_nul(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open() -> Result<Self> {
            for _ in 0..10 {
                if unsafe { OpenClipboard(null_mut()) } != 0 {
                    return Ok(Self);
                }
                thread::sleep(Duration::from_millis(10));
            }
            anyhow::bail!("failed to open Windows clipboard after retries")
        }

        fn open_for_write() -> Result<Self> {
            let guard = Self::open()?;
            if unsafe { EmptyClipboard() } == 0 {
                anyhow::bail!("EmptyClipboard failed");
            }
            Ok(guard)
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> Result<()> {
        unsafe {
            let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if hmem.is_null() {
                anyhow::bail!("GlobalAlloc failed for clipboard payload");
            }
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(hmem);
                anyhow::bail!("GlobalLock failed for clipboard payload");
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            GlobalUnlock(hmem);
            let res: HANDLE = SetClipboardData(format, hmem);
            if res.is_null() {
                GlobalFree(hmem);
                anyhow::bail!("SetClipboardData failed for format {format}");
            }
        }
        Ok(())
    }

    fn read_clipboard_bytes(format: u32) -> Option<Vec<u8>> {
        with_clipboard_bytes(format, |bytes| Some(bytes.to_vec()))
    }

    // CF_HTML can contain a full document around a small selection. Copy just the fragment.
    fn with_clipboard_bytes<T>(format: u32, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        unsafe {
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return None;
            }
            let size = GlobalSize(handle);
            if size == 0 {
                return None;
            }
            let ptr = GlobalLock(handle) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, size);
            let out = read(slice);
            GlobalUnlock(handle);
            out
        }
    }

    fn read_clipboard_unicode_text() -> Option<String> {
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT as u32);
            if handle.is_null() {
                return None;
            }
            let size = GlobalSize(handle);
            if size < 2 {
                return None;
            }
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max_u16 = size / 2;
            let raw = std::slice::from_raw_parts(ptr, max_u16);
            let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            let text = String::from_utf16_lossy(&raw[..len]);
            GlobalUnlock(handle);
            Some(text)
        }
    }

    fn read_clipboard_hdrop_paths() -> Option<Vec<String>> {
        unsafe {
            let handle = GetClipboardData(CF_HDROP as u32) as HDROP;
            if handle.is_null() {
                return None;
            }
            let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0);
            if count == 0 {
                return None;
            }
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(handle, i, null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = DragQueryFileW(handle, i, buf.as_mut_ptr(), buf.len() as u32);
                if copied > 0 {
                    paths.push(String::from_utf16_lossy(&buf[..copied as usize]));
                }
            }
            (!paths.is_empty()).then_some(paths)
        }
    }

    fn register_format(name: &str) -> u32 {
        let wide = to_wide_nul(name);
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    fn is_windows_sensitive_clipboard(fmt_exclude: u32, fmt_history: u32) -> Option<bool> {
        if unsafe { IsClipboardFormatAvailable(fmt_exclude) } != 0 {
            return Some(true);
        }
        if unsafe { IsClipboardFormatAvailable(fmt_history) } != 0 {
            return history_excluded(read_clipboard_bytes(fmt_history).as_deref());
        }
        Some(false)
    }

    pub fn set_content(payload: &ClipboardPayload) -> Result<()> {
        if let Some((_, bytes)) = payload
            .entries
            .iter()
            .find(|(m, _)| m.starts_with("image/"))
        {
            return set_image(
                bytes,
                register_format("PNG"),
                CF_DIB as u32,
                ClipboardGuard::open_for_write,
                set_clipboard_bytes,
            );
        }

        let _guard = ClipboardGuard::open_for_write()?;
        if let Some(uri_bytes) = payload.entries.get("text/uri-list") {
            let uri_str = String::from_utf8_lossy(uri_bytes);
            let paths = file_uris_to_windows_paths(&uri_str);
            if !paths.is_empty() {
                let mut wide_list: Vec<u16> = Vec::new();
                for p in &paths {
                    wide_list.extend(OsStr::new(p).encode_wide());
                    wide_list.push(0);
                }
                wide_list.push(0);

                let header = DROPFILES {
                    pFiles: std::mem::size_of::<DROPFILES>() as u32,
                    pt: POINT { x: 0, y: 0 },
                    fNC: 0,
                    fWide: 1,
                };
                let header_bytes = unsafe {
                    std::slice::from_raw_parts(
                        (&header as *const DROPFILES) as *const u8,
                        std::mem::size_of::<DROPFILES>(),
                    )
                };
                let mut hdrop_buf =
                    Vec::with_capacity(header_bytes.len() + wide_list.len() * 2);
                hdrop_buf.extend_from_slice(header_bytes);
                for u in wide_list {
                    hdrop_buf.extend_from_slice(&u.to_le_bytes());
                }
                set_clipboard_bytes(CF_HDROP as u32, &hdrop_buf)?;
            }
            let fallback_text = if paths.is_empty() {
                uri_str.into_owned()
            } else {
                paths.join("\r\n")
            };
            let utf16: Vec<u8> = to_wide_nul(&fallback_text)
                .into_iter()
                .flat_map(|u| u.to_le_bytes())
                .collect();
            let _ = set_clipboard_bytes(CF_UNICODETEXT as u32, &utf16);
            return Ok(());
        }

        let text_bytes = payload
            .entries
            .get("text/plain;charset=utf-8")
            .or_else(|| payload.entries.get("text/plain"))
            .or_else(|| payload.entries.values().next())
            .cloned()
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&text_bytes);
        let utf16: Vec<u8> = to_wide_nul(&text)
            .into_iter()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let html = payload.entries.get("text/html").map_or(Ok(()), |html| {
            let html = wrap_cf_html(&String::from_utf8_lossy(html));
            set_clipboard_bytes(register_format(HTML_FORMAT), &html)
        });
        // Write the text even after the HTML failed. The clipboard is already empty.
        set_clipboard_bytes(CF_UNICODETEXT as u32, &utf16).and(html)
    }

    pub fn active_window() -> Result<Option<WindowContext>> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return Ok(None);
            }

            let mut title_buf = [0u16; 512];
            let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let title = if title_len > 0 {
                String::from_utf16_lossy(&title_buf[..title_len as usize])
            } else {
                String::new()
            };

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut app_class = String::new();
            if pid != 0 {
                let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !proc_handle.is_null() {
                    let mut path_buf = [0u16; 1024];
                    let mut size = path_buf.len() as u32;
                    if QueryFullProcessImageNameW(proc_handle, 0, path_buf.as_mut_ptr(), &mut size)
                        != 0
                        && size > 0
                    {
                        let full = String::from_utf16_lossy(&path_buf[..size as usize]);
                        app_class = extract_exe_name(&full);
                    }
                    CloseHandle(proc_handle);
                }
            }

            if app_class.is_empty() && title.is_empty() {
                return Ok(None);
            }
            Ok(Some(WindowContext {
                address: Some(format!("{:#x}", hwnd as usize)),
                app_class,
                title,
            }))
        }
    }

    fn key_input(vk: u16, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn key_down(vk: u16) -> bool {
        (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
    }

    pub fn paste_into(
        config: &KopipeConfig,
        target: Option<&WindowContext>,
        strategy: PasteStrategy,
    ) -> Result<()> {
        let resolved = match strategy {
            PasteStrategy::CopyOnly => return Ok(()),
            PasteStrategy::Auto => config
                .effective_paste_strategy(target.map(|t| t.app_class.as_str())),
            other => other,
        };
        if resolved == PasteStrategy::CopyOnly {
            return Ok(());
        }

        if let Some(addr) = target.and_then(|t| t.address.as_deref())
            && let Some(raw) = parse_hwnd_address(addr)
        {
            unsafe {
                SetForegroundWindow(raw as HWND);
            }
        }

        let delay = config.paste.auto_paste_delay_ms.max(40);
        thread::sleep(Duration::from_millis(delay));

        let inputs: Vec<INPUT> = match resolved {
            PasteStrategy::CtrlShiftV => vec![
                key_input(VK_CONTROL, false),
                key_input(VK_SHIFT, false),
                key_input(VK_V, false),
                key_input(VK_V, true),
                key_input(VK_SHIFT, true),
                key_input(VK_CONTROL, true),
            ],
            _ => vec![
                key_input(VK_CONTROL, false),
                key_input(VK_V, false),
                key_input(VK_V, true),
                key_input(VK_CONTROL, true),
            ],
        };

        // SendInput adds to the keys still held, so Alt+1 would paste with Ctrl+Alt+V.
        let deadline = Instant::now() + Duration::from_secs(1);
        while [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(key_down) {
            anyhow::ensure!(Instant::now() < deadline, "a modifier key is still held down");
            thread::sleep(Duration::from_millis(10));
        }

        // SetForegroundWindow can be denied, and focus may have moved during
        // the delay. SendInput would otherwise type into whichever app won.
        anyhow::ensure!(
            can_send_input(target, unsafe { GetForegroundWindow() } as usize),
            "original paste window is not focused"
        );
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            anyhow::bail!("SendInput sent {sent}/{} events", inputs.len());
        }
        Ok(())
    }

    pub fn pick_color() -> Result<Option<ColorValue>> {
        // Wait briefly if left mouse button is currently held (e.g. clicked from UI button).
        let release_deadline = Instant::now() + Duration::from_secs(2);
        while key_down(VK_LBUTTON) {
            if Instant::now() >= release_deadline {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }

        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if key_down(VK_ESCAPE) {
                return Ok(None);
            }
            if key_down(VK_LBUTTON) {
                let mut pt = POINT { x: 0, y: 0 };
                if unsafe { GetCursorPos(&mut pt) } != 0 {
                    let hdc = unsafe { GetDC(null_mut()) };
                    if !hdc.is_null() {
                        let colorref = unsafe { GetPixel(hdc, pt.x, pt.y) };
                        unsafe {
                            ReleaseDC(null_mut(), hdc);
                        }
                        if colorref != u32::MAX {
                            return Ok(Some(bgr_colorref_to_color_value(colorref)));
                        }
                    }
                }
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(15));
        }
        Ok(None)
    }

    pub fn clipboard_sequence() -> Option<u32> {
        valid_sequence(unsafe { GetClipboardSequenceNumber() })
    }

    pub fn run_watcher(
        config: Arc<RwLock<KopipeConfig>>,
        poller: Arc<ClipboardPoller<u32>>,
        tx: Sender<NewHistoryEntry>,
    ) -> Result<()> {
        let fmt_png = register_format("PNG");
        let fmt_html = register_format(HTML_FORMAT);
        let fmt_exclude = register_format("ExcludeClipboardContentFromMonitorProcessing");
        let fmt_history = register_format("CanIncludeInClipboardHistory");
        anyhow::ensure!(
            fmt_exclude != 0 && fmt_history != 0,
            "could not register Windows clipboard privacy formats"
        );

        loop {
            thread::sleep(Duration::from_millis(200));
            let Some(change) = poller.begin(clipboard_sequence) else {
                continue;
            };
            let seq = change.sequence;

            let Ok(current_cfg) = config.read().map(|g| g.clone()) else {
                continue;
            };
            let source = active_window().ok().flatten();

            let Ok(_guard) = ClipboardGuard::open() else {
                change.retry();
                continue;
            };

            // The clipboard may have changed while we looked up the source
            // or waited to acquire it. Poll the new sequence on the next pass.
            if !change.is_current() || clipboard_sequence() != Some(seq) {
                continue;
            }
            let Some(sensitive_hint) = is_windows_sensitive_clipboard(fmt_exclude, fmt_history) else {
                continue;
            };
            if sensitive_hint
                && current_cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip
            {
                tracing::debug!("skipped sensitive Windows clipboard offer");
                continue;
            }
            if let Some(src) = &source
                && current_cfg.is_app_excluded(&src.app_class)
                && current_cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip
            {
                tracing::debug!("skipped clipboard from excluded app: {}", src.app_class);
                continue;
            }

            if !change.is_current() {
                continue;
            }
            let max_bytes = current_cfg.history.max_blob_bytes;
            let fmt_html = current_cfg.features.rich_text.then_some(fmt_html);
            let entry = read_current_entry(fmt_png, fmt_html, sensitive_hint, max_bytes, source);
            if clipboard_sequence() != Some(seq) {
                continue;
            }
            drop(_guard);

            let Some(entry) = entry else {
                continue;
            };
            if change.publish(entry, &tx).is_err() {
                break;
            }
        }
        Ok(())
    }

    fn read_current_entry(
        fmt_png: u32,
        fmt_html: Option<u32>,
        sensitive_hint: bool,
        max_bytes: usize,
        source: Option<WindowContext>,
    ) -> Option<NewHistoryEntry> {
        let mut extra_mimes = Vec::new();
        if sensitive_hint {
            extra_mimes.push("x-kde-passwordManagerHint".to_string());
        }

        // 1. Files (CF_HDROP)
        if unsafe { IsClipboardFormatAvailable(CF_HDROP as u32) } != 0
            && let Some(paths) = read_clipboard_hdrop_paths()
        {
            let uri_list = windows_paths_to_file_uris(&paths);
            if !uri_list.is_empty() && uri_list.len() <= max_bytes {
                let hash = blake3::hash(uri_list.as_bytes()).to_hex().to_string();
                let mut mimes = vec!["text/uri-list".to_string()];
                mimes.extend(extra_mimes);
                return Some(NewHistoryEntry {
                    source,
                    kind: ContentKind::File,
                    mime_types: mimes,
                    byte_size: uri_list.len() as u64,
                    text_content: Some(uri_list),
                    html_content: None,
                    blob_bytes: None,
                    image_width: None,
                    image_height: None,
                    content_hash: hash,
                });
            }
        }

        // 2. Images ("PNG" or CF_DIB)
        if fmt_png != 0
            && unsafe { IsClipboardFormatAvailable(fmt_png) } != 0
            && let Some(bytes) = read_clipboard_bytes(fmt_png)
            && !bytes.is_empty()
            && bytes.len() <= max_bytes
        {
            let (width, height) = imagesize::blob_size(&bytes)
                .map(|sz| (Some(sz.width as u32), Some(sz.height as u32)))
                .unwrap_or((None, None));
            let hash = blake3::hash(&bytes).to_hex().to_string();
            let label = match (width, height) {
                (Some(w), Some(h)) => format!("Image {w}x{h} (image/png)"),
                _ => "Image (image/png)".to_string(),
            };
            let mut mimes = vec!["image/png".to_string()];
            mimes.extend(extra_mimes);
            return Some(NewHistoryEntry {
                source,
                kind: ContentKind::Image,
                mime_types: mimes,
                text_content: Some(label),
                html_content: None,
                byte_size: bytes.len() as u64,
                blob_bytes: Some(bytes),
                image_width: width,
                image_height: height,
                content_hash: hash,
            });
        }

        if unsafe { IsClipboardFormatAvailable(CF_DIB as u32) } != 0
            && let Some(dib) = read_clipboard_bytes(CF_DIB as u32)
            && let Some((png_bytes, w, h)) = dib_to_png(&dib)
            && png_bytes.len() <= max_bytes
        {
            let hash = blake3::hash(&png_bytes).to_hex().to_string();
            let mut mimes = vec!["image/png".to_string()];
            mimes.extend(extra_mimes);
            return Some(NewHistoryEntry {
                source,
                kind: ContentKind::Image,
                mime_types: mimes,
                text_content: Some(format!("Image {w}x{h} (image/png)")),
                html_content: None,
                byte_size: png_bytes.len() as u64,
                blob_bytes: Some(png_bytes),
                image_width: Some(w),
                image_height: Some(h),
                content_hash: hash,
            });
        }

        // 3. Unicode text (CF_UNICODETEXT)
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT as u32) } != 0
            && let Some(text) = read_clipboard_unicode_text()
            && !text.trim().is_empty()
            && text.len() <= max_bytes
        {
            let kind = classify_text(&text);
            let hash = kopipe_core::history_text_hash(&text);
            let html_content = fmt_html
                .filter(|&format| format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0)
                .and_then(|format| with_clipboard_bytes(format, extract_cf_html_fragment))
                .and_then(|html| html_from_clipboard(html.into_bytes()));
            let mut mimes = vec!["text/plain;charset=utf-8".to_string()];
            if html_content.is_some() {
                mimes.push("text/html".into());
            }
            mimes.extend(extra_mimes);
            return Some(NewHistoryEntry {
                source,
                kind,
                mime_types: mimes,
                byte_size: text.len() as u64,
                text_content: Some(text),
                html_content,
                blob_bytes: None,
                image_width: None,
                image_height: None,
                content_hash: hash,
            });
        }

        None
    }

    pub fn load_theme() -> ThemePalette {
        let subkey = to_wide_nul(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        );
        let value_name = to_wide_nul("AppsUseLightTheme");
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut data as *mut u32) as *mut core::ffi::c_void,
                &mut size,
            )
        };
        if rc == 0 && data == 1 {
            windows_light_palette()
        } else {
            ThemePalette::default_dark()
        }
    }

    pub fn resolve_popup_position(
        mode: &str,
        win_w: f32,
        win_h: f32,
    ) -> Option<PopupPlacement> {
        if mode.eq_ignore_ascii_case("center") {
            return None;
        }
        unsafe {
            let mut anchor: Option<(f32, f32, f32)> = None;

            if !mode.eq_ignore_ascii_case("mouse") {
                let fg = GetForegroundWindow();
                if !fg.is_null() {
                    let tid = GetWindowThreadProcessId(fg, null_mut());
                    let mut gti = GUITHREADINFO {
                        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                        ..Default::default()
                    };
                    if GetGUIThreadInfo(tid, &mut gti) != 0 && !gti.hwndCaret.is_null() {
                        let mut pt = POINT {
                            x: gti.rcCaret.left,
                            y: gti.rcCaret.top,
                        };
                        if ClientToScreen(gti.hwndCaret, &mut pt) != 0 {
                            let h = (gti.rcCaret.bottom - gti.rcCaret.top).clamp(12, 32) as f32;
                            anchor = Some((pt.x as f32, pt.y as f32, h));
                        }
                    }
                }
            }

            if anchor.is_none() {
                let mut pt = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut pt) != 0 {
                    anchor = Some((pt.x as f32, pt.y as f32 - 10.0, 20.0));
                }
            }

            let (ax, ay, ch) = anchor?;
            let mon = MonitorFromPoint(
                POINT {
                    x: ax as i32,
                    // The top of the anchor can lie on the monitor above.
                    y: (ay + ch / 2.0) as i32,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            if mon.is_null() {
                return None;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi) == 0 {
                return None;
            }
            // GPUI expects logical coordinates at the destination monitor's DPI.
            let (mut dpi, mut dpi_y) = (0, 0);
            if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 || dpi == 0 {
                return None;
            }
            let scale = dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32;
            Some(compute_popup_placement(
                ax / scale,
                ay / scale,
                ch / scale,
                win_w,
                win_h,
                WorkAreaRect {
                    left: mi.rcWork.left as f32 / scale,
                    top: mi.rcWork.top as f32 / scale,
                    right: mi.rcWork.right as f32 / scale,
                    bottom: mi.rcWork.bottom as f32 / scale,
                },
            ))
        }
    }
}

impl ClipboardBackend for WindowsClipboardBackend {
    fn set_content(&self, payload: &ClipboardPayload) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            win32::set_content(payload)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = payload;
            anyhow::bail!("WindowsClipboardBackend is only available on Windows")
        }
    }
}

impl WindowContextBackend for WindowsWindowBackend {
    fn active_window(&self) -> Result<Option<WindowContext>> {
        #[cfg(target_os = "windows")]
        {
            win32::active_window()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(None)
        }
    }
}

impl PasteBackend for WindowsWindowBackend {
    fn paste_into(&self, target: Option<&WindowContext>, strategy: PasteStrategy) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            win32::paste_into(&self.config, target, strategy)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (target, strategy);
            anyhow::bail!("WindowsWindowBackend::paste_into is only available on Windows")
        }
    }
}

impl ColorPickerBackend for WindowsColorPickerBackend {
    fn pick_color(&self) -> Result<Option<ColorValue>> {
        #[cfg(target_os = "windows")]
        {
            win32::pick_color()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(None)
        }
    }
}

pub fn run_windows_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    poller: Arc<ClipboardPoller<u32>>,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        win32::run_watcher(config, poller, tx)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (config, poller, tx);
        anyhow::bail!("run_windows_clipboard_watcher is only available on Windows")
    }
}

pub fn load_windows_theme() -> ThemePalette {
    #[cfg(target_os = "windows")]
    {
        win32::load_theme()
    }
    #[cfg(not(target_os = "windows"))]
    {
        ThemePalette::default_dark()
    }
}

pub fn resolve_popup_position(mode: &str, win_w: f32, win_h: f32) -> Option<PopupPlacement> {
    #[cfg(target_os = "windows")]
    {
        win32::resolve_popup_position(mode, win_w, win_h)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (mode, win_w, win_h);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_skips_paused_sequence_and_accepts_a_wrapped_counter() {
        let poller = ClipboardPoller::default();
        assert!(poller.begin(|| valid_sequence(1)).is_some());
        poller.pause();
        assert!(poller.resume(|| valid_sequence(0)).is_err());
        assert!(poller.is_paused());
        poller.resume(|| valid_sequence(u32::MAX)).unwrap();
        assert!(poller.begin(|| valid_sequence(u32::MAX)).is_none());
        assert!(poller.begin(|| valid_sequence(0)).is_none());
        assert_eq!(poller.begin(|| valid_sequence(1)).unwrap().sequence, 1);
    }

    #[test]
    fn windows_history_hint_must_be_a_readable_boolean() {
        assert_eq!(history_excluded(Some(&[0, 0, 0, 0])), Some(true));
        assert_eq!(history_excluded(Some(&[1, 0, 0, 0, 0, 0, 0, 0])), Some(false));
        assert_eq!(history_excluded(None), None);
        assert_eq!(history_excluded(Some(&[0])), None);
        assert_eq!(history_excluded(Some(&[2, 0, 0, 0])), None);
    }

    #[test]
    fn global_shortcut_requires_the_original_hwnd() {
        let mut target = WindowContext {
            address: Some("0xabcd".into()),
            app_class: "editor.exe".into(),
            title: "Untitled".into(),
        };
        assert!(can_send_input(Some(&target), 0xabcd));
        assert!(!can_send_input(Some(&target), 0x1234));
        assert!(!can_send_input(Some(&target), 0));
        assert!(!can_send_input(None, 0xabcd));
        target.address = None;
        assert!(!can_send_input(Some(&target), 0xabcd));
    }

    #[test]
    fn extracts_exe_name_and_parses_hwnd() {
        assert_eq!(
            extract_exe_name(r"C:\Program Files\WindowsApps\WindowsTerminal.exe"),
            "WindowsTerminal.exe"
        );
        assert_eq!(parse_hwnd_address("0x1a2b3c"), Some(0x1a2b3c));
        assert_eq!(parse_hwnd_address("0x0"), None);
        assert_eq!(parse_hwnd_address("invalid"), None);
    }

    #[test]
    fn converts_bgr_colorref() {
        // COLORREF = 0x00BBGGRR -> R=0x89, G=0xB4, B=0xFA
        let c = bgr_colorref_to_color_value(0x00FA_B489);
        assert_eq!(
            c,
            ColorValue {
                r: 0x89,
                g: 0xB4,
                b: 0xFA,
                a: 255
            }
        );
    }

    #[test]
    fn roundtrips_windows_file_uris() {
        let paths = vec![
            r"C:\Users\kairi\Downloads\hello world.png".to_string(),
            r"\\?\D:\Notes\日本語.txt".to_string(),
            r"\\nas\docs\a.txt".to_string(),
        ];
        let uri_list = windows_paths_to_file_uris(&paths);
        assert!(uri_list.contains("file:///C:/Users/kairi/Downloads/hello%20world.png"));
        assert!(uri_list.contains("file:///D:/Notes/"));
        let decoded = file_uris_to_windows_paths(&uri_list);
        assert_eq!(decoded[0], r"C:\Users\kairi\Downloads\hello world.png");
        assert_eq!(decoded[1], r"D:\Notes\日本語.txt");
        assert_eq!(decoded[2], r"\\nas\docs\a.txt");
        assert_eq!(file_uris_to_windows_paths("file://C:/a.txt"), [r"C:\a.txt"]);
    }

    #[test]
    fn invalid_image_preserves_clipboard_and_reports_failure() {
        let mut emptied = false;
        let result = set_image(
            b"\x89PNG\r\n\x1a\n",
            100,
            8,
            || {
                emptied = true;
                Ok(())
            },
            |_, _| anyhow::bail!("write failed"),
        );
        assert!(
            result.is_err(),
            "invalid image reported success: {result:?}"
        );
        assert!(!emptied, "cleared clipboard before validating image");
    }

    #[test]
    fn image_write_succeeds_if_either_format_is_accepted() {
        let mut png = Vec::new();
        DynamicImage::new_rgba8(2, 1)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();

        for accepted in [100, 8, 0] {
            let mut attempted = Vec::new();
            let result = set_image(
                &png,
                100,
                8,
                || Ok(()),
                |format, bytes| {
                    attempted.push(format);
                    if format == 100 {
                        assert_eq!(bytes, png);
                    } else {
                        assert!(dib_to_png(bytes).is_some());
                    }
                    anyhow::ensure!(format == accepted, "format {format} rejected");
                    Ok(())
                },
            );
            assert_eq!(attempted, [100, 8]);
            assert_eq!(
                result.is_ok(),
                accepted != 0,
                "accepted {accepted}: {result:?}"
            );
        }
    }

    #[test]
    fn bmp_image_offers_dib_even_when_png_registration_fails() {
        let mut bmp = Vec::new();
        DynamicImage::new_rgb8(2, 1)
            .write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp)
            .unwrap();
        for png_fmt in [100, 0] {
            let mut attempted = Vec::new();
            set_image(
                &bmp,
                png_fmt,
                8,
                || Ok(()),
                |format, bytes| {
                    attempted.push(format);
                    if format == 8 {
                        assert!(dib_to_png(bytes).is_some());
                    } else {
                        assert_eq!(image::guess_format(bytes).unwrap(), ImageFormat::Png);
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(attempted, if png_fmt == 0 { vec![8] } else { vec![100, 8] });
        }
    }

    #[test]
    fn roundtrips_png_and_cf_dib() {
        let mut img = RgbaImage::new(4, 3);
        img.put_pixel(0, 0, image::Rgba([255, 10, 20, 255]));
        img.put_pixel(3, 2, image::Rgba([30, 40, 200, 255]));
        let dib = rgba_to_dib(img).expect("encode dib");
        let (decoded_png, w, h) = dib_to_png(&dib).expect("decode dib");
        assert_eq!((w, h), (4, 3));
        let reloaded = image::load_from_memory(&decoded_png).unwrap().to_rgba8();
        assert_eq!(*reloaded.get_pixel(0, 0), image::Rgba([255, 10, 20, 255]));
        assert_eq!(*reloaded.get_pixel(3, 2), image::Rgba([30, 40, 200, 255]));
    }
}
