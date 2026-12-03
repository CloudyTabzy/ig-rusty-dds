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
    let key_idx = json.find("\"CheckerboardSize\"")?;
    let after_key = &json[key_idx + "\"CheckerboardSize\"".len()..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let digits: String = after_colon
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u32>().ok()
}

pub fn load_theme(host_config_dir: Option<&Path>) -> ThemePalette {
    let is_dark = read_windows_apps_dark_mode().unwrap_or(true);
    let accent = read_windows_dwm_accent();

    let checkerboard_size = host_config_dir
        .map(|d| d.join("igconfig.json"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|txt| parse_checkerboard_size_from_igconfig(&txt))
        .unwrap_or(10);

    build_palette(is_dark, accent, checkerboard_size)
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
