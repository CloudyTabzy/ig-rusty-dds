//! ImageGlass 10 Kobe / Kobe-Light theme palette & Windows system theme detection.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn to_colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }

    pub const fn to_bgra_u32(self) -> u32 {
        0xFF00_0000 | ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| -> u8 {
            ((a as f32) + ((b as f32) - (a as f32)) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub window_bg: RgbColor,
    pub card_bg: RgbColor,
    pub control_bg: RgbColor,
    pub control_hover: RgbColor,
    pub control_pressed: RgbColor,
    pub control_disabled: RgbColor,
    pub border: RgbColor,
    pub border_bottom: RgbColor,
    pub footer_bg: RgbColor,
    pub footer_border: RgbColor,
    pub preview_bg: RgbColor,
    pub checker1: RgbColor,
    pub checker2: RgbColor,
    pub text_primary: RgbColor,
    pub text_secondary: RgbColor,
    pub text_disabled: RgbColor,
    pub accent: RgbColor,
    pub accent_hover: RgbColor,
    pub accent_pressed: RgbColor,
    pub accent_text: RgbColor,
    pub checkerboard_size: u32,
}

/// Converts a Windows `DWM/AccentColor` DWORD (`0xAABBGGRR`) into an RGB color,
/// brightening dark accents slightly in dark mode just like Fluent `SystemAccentColorLight1`.
pub fn accent_from_dwm_abgr(abgr: u32, is_dark: bool) -> RgbColor {
    let base = RgbColor::new(
        (abgr & 0xFF) as u8,
        ((abgr >> 8) & 0xFF) as u8,
        ((abgr >> 16) & 0xFF) as u8,
    );
    if is_dark {
        let luma = 0.2126 * base.r as f32 + 0.7152 * base.g as f32 + 0.0722 * base.b as f32;
        if luma < 125.0 {
            base.lerp(RgbColor::new(255, 255, 255), 0.34)
        } else {
            base
        }
    } else {
        base
    }
}

pub fn contrast_text_for(bg: RgbColor) -> RgbColor {
    let luma = 0.2126 * (bg.r as f32) + 0.7152 * (bg.g as f32) + 0.0722 * (bg.b as f32);
    if luma >= 145.0 {
        RgbColor::new(0, 0, 0)
    } else {
        RgbColor::new(255, 255, 255)
    }
}

pub fn build_palette(
    is_dark: bool,
    system_accent_abgr: Option<u32>,
    checkerboard_size: u32,
) -> ThemePalette {
    let default_abgr = 0xFFD4_7800; // #0078D4
    let accent = accent_from_dwm_abgr(system_accent_abgr.unwrap_or(default_abgr), is_dark);
    let accent_hover = accent.lerp(RgbColor::new(255, 255, 255), if is_dark { 0.14 } else { 0.12 });
    let accent_pressed = accent.lerp(RgbColor::new(0, 0, 0), 0.18);
    let accent_text = contrast_text_for(accent);
    let checker_sz = checkerboard_size.clamp(4, 64);

    if is_dark {
        ThemePalette {
            is_dark: true,
            window_bg: RgbColor::new(0x15, 0x1B, 0x1F), // Kobe / BackgroundActivateDark
            card_bg: RgbColor::new(0x1E, 0x24, 0x29),   // Kobe MenuBgColor
            control_bg: RgbColor::new(0x23, 0x2A, 0x30),
            control_hover: RgbColor::new(0x2B, 0x33, 0x3A),
            control_pressed: RgbColor::new(0x1B, 0x21, 0x26),
            control_disabled: RgbColor::new(0x1B, 0x20, 0x25),
            border: RgbColor::new(0x31, 0x39, 0x41),
            border_bottom: RgbColor::new(0x41, 0x4B, 0x55),
            footer_bg: RgbColor::new(0x11, 0x16, 0x1A),
            footer_border: RgbColor::new(0x25, 0x2D, 0x34),
            preview_bg: RgbColor::new(0x10, 0x14, 0x18),
            checker1: RgbColor::new(0x1C, 0x22, 0x27),
            checker2: RgbColor::new(0x26, 0x2D, 0x33),
            text_primary: RgbColor::new(0xDE, 0xDE, 0xDE), // Kobe TextColor
            text_secondary: RgbColor::new(0x9A, 0xA4, 0xAE),
            text_disabled: RgbColor::new(0x6D, 0x76, 0x80),
            accent,
            accent_hover,
            accent_pressed,
            accent_text,
            checkerboard_size: checker_sz,
        }
    } else {
        ThemePalette {
            is_dark: false,
            window_bg: RgbColor::new(0xFF, 0xFF, 0xFF), // Kobe-Light / BackgroundActivateLight
            card_bg: RgbColor::new(0xF5, 0xF6, 0xF7),   // Kobe-Light MenuBgColor
            control_bg: RgbColor::new(0xFF, 0xFF, 0xFF),
            control_hover: RgbColor::new(0xF3, 0xF5, 0xF7),
            control_pressed: RgbColor::new(0xEA, 0xED, 0xF0),
            control_disabled: RgbColor::new(0xF5, 0xF6, 0xF7),
            border: RgbColor::new(0xD8, 0xDD, 0xE2),
            border_bottom: RgbColor::new(0xBE, 0xC5, 0xCC),
            footer_bg: RgbColor::new(0xF3, 0xF4, 0xF6),
            footer_border: RgbColor::new(0xE1, 0xE4, 0xE8),
            preview_bg: RgbColor::new(0xF6, 0xF7, 0xF9),
            checker1: RgbColor::new(0xE6, 0xE9, 0xED),
            checker2: RgbColor::new(0xF7, 0xF8, 0xFA),
            text_primary: RgbColor::new(0x1A, 0x1A, 0x1A),
            text_secondary: RgbColor::new(0x5E, 0x67, 0x71),
            text_disabled: RgbColor::new(0x9C, 0xA3, 0xAC),
            accent,
            accent_hover,
            accent_pressed,
            accent_text,
            checkerboard_size: checker_sz,
        }
    }
}

pub fn parse_checkerboard_size_from_igconfig(json: &str) -> Option<u32> {
    let val = find_json_value_slice(json, "CheckerboardSize")?;
    let mut digits = String::new();
    for ch in val.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return None;
    }
    let after = val[digits.len()..].trim_start();
    if !after.is_empty() && !after.starts_with([',', '}', ']']) {
        return None;
    }
    digits.parse::<u32>().ok()
}

fn parse_json_string_at(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut iter = rest.char_indices();
    while let Some((idx, ch)) = iter.next() {
        match ch {
            '"' => return Some((out, 1 + idx + ch.len_utf8())),
            '\\' => {
                let (_, esc) = iter.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut code = 0u32;
                        for _ in 0..4 {
                            let (_, h) = iter.next()?;
                            let d = h.to_digit(16)?;
                            code = (code << 4) | d;
                        }
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                        } else {
                            out.push('\u{FFFD}');
                        }
                    }
                    other => out.push(other),
                }
            }
            _ => out.push(ch),
        }
    }
    None
}

pub fn parse_json_string_field(json: &str, key: &str) -> Option<String> {
    let raw = find_json_value_slice(json, key)?;
    parse_json_string_at(raw).map(|(s, _)| s)
}

pub fn parse_json_bool_field(json: &str, key: &str) -> Option<bool> {
    let raw = find_json_value_slice(json, key)?;
    if let Some(rest) = raw.strip_prefix("true") {
        let trimmed = rest.trim_start();
        if trimmed.is_empty() || trimmed.starts_with([',', '}', ']']) {
            return Some(true);
        }
    } else if let Some(rest) = raw.strip_prefix("false") {
        let trimmed = rest.trim_start();
        if trimmed.is_empty() || trimmed.starts_with([',', '}', ']']) {
            return Some(false);
        }
    }
    None
}

fn find_json_value_slice<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    // Walk top/nested JSON tokens cleanly so keys inside string values are never matched.
    let mut i = 0usize;
    let bytes = json.as_bytes();
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                if let Some((parsed_key, consumed)) = parse_json_string_at(&json[i..]) {
                    let after_key = json[i + consumed..].trim_start();
                    if let Some(after_colon) = after_key.strip_prefix(':') {
                        if parsed_key == key {
                            return Some(after_colon.trim_start());
                        }
                    }
                    i += consumed;
                } else {
                    return None;
                }
            }
            _ => {
                let ch_len = json[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
        }
    }
    None
}

/// Parses CSS hex `#rgb`, `#rgba`, `#rrggbb`, or `#rrggbbaa` into `(RgbColor, alpha)`.
pub fn parse_css_hex_rgba(hex: &str) -> Option<(RgbColor, u8)> {
    let h = hex.trim().strip_prefix('#')?;
    let bytes = h.as_bytes();
    let hex_nib = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(10 + (b - b'a')),
            b'A'..=b'F' => Some(10 + (b - b'A')),
            _ => None,
        }
    };
    let hex_pair = |hi: u8, lo: u8| -> Option<u8> {
        Some((hex_nib(hi)? << 4) | hex_nib(lo)?)
    };

    match bytes.len() {
        3 | 4 => {
            let r = hex_nib(bytes[0])? * 17;
            let g = hex_nib(bytes[1])? * 17;
            let b = hex_nib(bytes[2])? * 17;
            let a = if bytes.len() == 4 {
                hex_nib(bytes[3])? * 17
            } else {
                255
            };
            Some((RgbColor::new(r, g, b), a))
        }
        6 | 8 => {
            let r = hex_pair(bytes[0], bytes[1])?;
            let g = hex_pair(bytes[2], bytes[3])?;
            let b = hex_pair(bytes[4], bytes[5])?;
            let a = if bytes.len() == 8 {
                hex_pair(bytes[6], bytes[7])?
            } else {
                255
            };
            Some((RgbColor::new(r, g, b), a))
        }
        _ => None,
    }
}

/// Parses CSS hex `#rgb`, `#rgba`, `#rrggbb`, or `#rrggbbaa` into `RgbColor`.
pub fn parse_css_hex_rgb(hex: &str) -> Option<RgbColor> {
    parse_css_hex_rgba(hex).map(|(col, _)| col)
}

fn composite_theme_color(base: RgbColor, hex: &str) -> Option<RgbColor> {
    let (fg, alpha) = parse_css_hex_rgba(hex)?;
    if alpha == 0 {
        return None;
    }
    if alpha >= 96 {
        Some(fg)
    } else {
        Some(base.lerp(fg, alpha as f32 / 255.0))
    }
}

pub fn palette_from_igtheme(
    theme_json: &str,
    system_accent_abgr: Option<u32>,
    checkerboard_size: u32,
    fallback_dark: bool,
) -> ThemePalette {
    let is_dark = parse_json_bool_field(theme_json, "IsDarkMode").unwrap_or(fallback_dark);
    let mut pal = build_palette(is_dark, system_accent_abgr, checkerboard_size);

    let bg = parse_json_string_field(theme_json, "BgColor")
        .and_then(|s| composite_theme_color(pal.window_bg, &s));
    let menu = parse_json_string_field(theme_json, "MenuBgColor")
        .and_then(|s| composite_theme_color(pal.card_bg, &s));
    let text = parse_json_string_field(theme_json, "TextColor")
        .and_then(|s| composite_theme_color(pal.window_bg, &s));

    // Built-in Kobe uses alpha-blended #151b1faa / #fffa with exact tuned surfaces; apply full
    // derivation whenever custom theme colors differ from Kobe defaults.
    if let Some(bg_col) = bg {
        pal.window_bg = bg_col;
        let toward = if is_dark {
            RgbColor::new(255, 255, 255)
        } else {
            RgbColor::new(0, 0, 0)
        };
        let shade = if is_dark {
            RgbColor::new(0, 0, 0)
        } else {
            RgbColor::new(255, 255, 255)
        };
        let card = menu.unwrap_or_else(|| bg_col.lerp(toward, 0.06));
        pal.card_bg = card;
        pal.control_bg = if is_dark {
            card.lerp(toward, 0.05)
        } else {
            RgbColor::new(255, 255, 255).lerp(card, 0.25)
        };
        pal.control_hover = pal.control_bg.lerp(toward, if is_dark { 0.08 } else { 0.06 });
        pal.control_pressed = pal.control_bg.lerp(shade, 0.14);
        pal.control_disabled = card.lerp(bg_col, 0.5);
        pal.border = card.lerp(toward, if is_dark { 0.14 } else { 0.12 });
        pal.border_bottom = pal.border.lerp(toward, 0.14);
        pal.footer_bg = bg_col.lerp(shade, if is_dark { 0.2 } else { 0.04 });
        pal.footer_border = pal.border.lerp(bg_col, 0.35);
        pal.preview_bg = bg_col.lerp(shade, if is_dark { 0.25 } else { 0.03 });
    } else if let Some(menu_col) = menu {
        pal.card_bg = menu_col;
    }

    if let Some(txt) = text {
        pal.text_primary = txt;
        pal.text_secondary = txt.lerp(pal.window_bg, 0.32);
        pal.text_disabled = txt.lerp(pal.window_bg, 0.56);
    }

    pal
}

fn find_igtheme_json(host_config_dir: Option<&Path>, theme_name: &str) -> Option<String> {
    if theme_name.is_empty() {
        return None;
    }
    if let Some(dir) = host_config_dir {
        let p = dir.join("_themes").join(theme_name).join("igtheme.json");
        if let Ok(txt) = std::fs::read_to_string(p) {
            return Some(txt);
        }
    }
    if let Some(exe_dir) = current_process_dir() {
        let p = exe_dir.join("_themes").join(theme_name).join("igtheme.json");
        if let Ok(txt) = std::fs::read_to_string(p) {
            return Some(txt);
        }
    }
    None
}

#[cfg(windows)]
fn current_process_dir() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;

    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 || (len as usize) >= buf.len() {
        return None;
    }
    let path_str = String::from_utf16_lossy(&buf[..len as usize]);
    std::path::Path::new(&path_str)
        .parent()
        .map(std::path::Path::to_path_buf)
}

#[cfg(not(windows))]
fn current_process_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
}

pub fn load_theme_with_system_mode(
    host_config_dir: Option<&Path>,
    system_is_dark: bool,
    accent: Option<u32>,
) -> ThemePalette {
    let igconfig_txt = host_config_dir
        .map(|d| d.join("igconfig.json"))
        .and_then(|p| std::fs::read_to_string(p).ok());

    let checkerboard_size = igconfig_txt
        .as_deref()
        .and_then(parse_checkerboard_size_from_igconfig)
        .unwrap_or(10);

    let theme_name = igconfig_txt
        .as_deref()
        .and_then(|txt| {
            let key = if system_is_dark { "DarkTheme" } else { "LightTheme" };
            parse_json_string_field(txt, key)
        })
        .unwrap_or_else(|| {
            if system_is_dark {
                "Kobe".to_string()
            } else {
                "Kobe-Light".to_string()
            }
        });

    if let Some(theme_txt) = find_igtheme_json(host_config_dir, &theme_name) {
        // Only override hardcoded Kobe colors if user selected a custom theme name.
        if theme_name != "Kobe" && theme_name != "Kobe-Light" {
            return palette_from_igtheme(&theme_txt, accent, checkerboard_size, system_is_dark);
        }
        let is_dark = parse_json_bool_field(&theme_txt, "IsDarkMode").unwrap_or(system_is_dark);
        return build_palette(is_dark, accent, checkerboard_size);
    }

    build_palette(system_is_dark, accent, checkerboard_size)
}

pub fn load_theme(host_config_dir: Option<&Path>) -> ThemePalette {
    let is_dark = read_windows_apps_dark_mode().unwrap_or(true);
    let accent = read_windows_dwm_accent();
    load_theme_with_system_mode(host_config_dir, is_dark, accent)
}

#[cfg(windows)]
fn read_hkcu_dword(subkey_utf16: &[u16], value_utf16: &[u16]) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
    };

    let mut data: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey_utf16.as_ptr(),
            value_utf16.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    if status == 0 {
        Some(data)
    } else {
        None
    }
}

#[cfg(windows)]
fn utf16_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn read_windows_apps_dark_mode() -> Option<bool> {
    let subkey = utf16_null(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = utf16_null("AppsUseLightTheme");
    read_hkcu_dword(&subkey, &value).map(|v| v == 0)
}

#[cfg(not(windows))]
fn read_windows_apps_dark_mode() -> Option<bool> {
    None
}

#[cfg(windows)]
fn read_windows_dwm_accent() -> Option<u32> {
    let subkey = utf16_null(r"Software\Microsoft\Windows\DWM");
    let value = utf16_null("AccentColor");
    read_hkcu_dword(&subkey, &value)
}

#[cfg(not(windows))]
fn read_windows_dwm_accent() -> Option<u32> {
    None
}
