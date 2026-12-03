//! Optional user override config (`dds_encoder.ini`) loader and writer.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static INI_WRITE_LOCK: Mutex<()> = Mutex::new(());
static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Atomically writes `bytes` to `dest` by writing a sibling temporary file in the same
/// directory, flushing it, and replacing `dest` so failed/partial writes never corrupt `dest`.
pub fn write_bytes_atomic(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let stem = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let pid = std::process::id();

    let mut tmp_path = None;
    let mut tmp_file = None;
    for _ in 0..8 {
        let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => {
                tmp_path = Some(candidate);
                tmp_file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }

    let (Some(tmp_path), Some(mut file)) = (tmp_path, tmp_file) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate unique temp file",
        ));
    };

    let res = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        std::fs::rename(&tmp_path, dest)?;
        Ok(())
    })();

    if res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    res
}

fn decode_utf16_bytes(rest: &[u8], convert: fn([u8; 2]) -> u16) -> Option<String> {
    let units: Vec<u16> = rest.as_chunks::<2>().0.iter().copied().map(convert).collect();
    String::from_utf16(&units).ok()
}

fn decode_ini_bytes(raw: &[u8]) -> Option<String> {
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_bytes(rest, u16::from_le_bytes);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16_bytes(rest, u16::from_be_bytes);
    }
    String::from_utf8(raw.to_vec()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatSetting {
    #[default]
    Auto,
    Dxt1,
    Dxt3,
    Dxt5,
    Bc4,
    Bc5,
    Bc7,
    Rgba8,
    Bgra8,
}

impl FormatSetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            FormatSetting::Auto => "auto",
            FormatSetting::Dxt1 => "dxt1",
            FormatSetting::Dxt3 => "dxt3",
            FormatSetting::Dxt5 => "dxt5",
            FormatSetting::Bc4 => "bc4",
            FormatSetting::Bc5 => "bc5",
            FormatSetting::Bc7 => "bc7",
            FormatSetting::Rgba8 => "rgba8",
            FormatSetting::Bgra8 => "bgra8",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContainerSetting {
    #[default]
    Auto,
    D3d9,
    Dx10,
}

impl ContainerSetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            ContainerSetting::Auto => "auto",
            ContainerSetting::D3d9 => "d3d9",
            ContainerSetting::Dx10 => "dx10",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MipmapSetting {
    #[default]
    Auto,
    Full,
    Max(u32),
    None,
}

impl MipmapSetting {
    pub fn as_ini_string(self) -> String {
        match self {
            MipmapSetting::Auto => "auto".to_string(),
            MipmapSetting::Full => "full".to_string(),
            MipmapSetting::Max(n) if n <= 1 => "none".to_string(),
            MipmapSetting::Max(n) => format!("max{}", n.clamp(2, 16)),
            MipmapSetting::None => "none".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QualitySetting {
    #[default]
    Auto,
    Quality,
    Rdo,
    Fast,
}

impl QualitySetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            QualitySetting::Auto => "auto",
            QualitySetting::Quality => "quality",
            QualitySetting::Rdo => "rdo",
            QualitySetting::Fast => "fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpaceSetting {
    #[default]
    Auto,
    Linear,
    Srgb,
}

impl ColorSpaceSetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            ColorSpaceSetting::Auto => "auto",
            ColorSpaceSetting::Linear => "linear",
            ColorSpaceSetting::Srgb => "srgb",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaModeSetting {
    #[default]
    Auto,
    Straight,
    Premultiplied,
    Opaque,
}

impl AlphaModeSetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            AlphaModeSetting::Auto => "auto",
            AlphaModeSetting::Straight => "straight",
            AlphaModeSetting::Premultiplied => "premultiplied",
            AlphaModeSetting::Opaque => "opaque",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogBounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl DialogBounds {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split(',').map(|s| s.trim().parse::<i32>().ok());
        let x = parts.next()??;
        let y = parts.next()??;
        let w = parts.next()??;
        let h = parts.next()??;
        if parts.next().is_some() || w < 540 || h < 420 {
            return None;
        }
        Some(Self { x, y, w, h })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderConfig {
    pub format: FormatSetting,
    pub container: ContainerSetting,
    pub mipmaps: MipmapSetting,
    pub quality: QualitySetting,
    pub color_space: ColorSpaceSetting,
    pub alpha_mode: AlphaModeSetting,
    pub show_dialog: bool,
    pub dialog_bounds: Option<DialogBounds>,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            format: FormatSetting::Auto,
            container: ContainerSetting::Auto,
            mipmaps: MipmapSetting::Auto,
            quality: QualitySetting::Auto,
            color_space: ColorSpaceSetting::Auto,
            alpha_mode: AlphaModeSetting::Auto,
            show_dialog: true,
            dialog_bounds: None,
        }
    }
}

impl EncoderConfig {
    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();

        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || line.starts_with('[')
            {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim().to_ascii_lowercase();
            let val = raw_val
                .split(['#', ';'])
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();

            match key.as_str() {
                "format" => {
                    cfg.format = match val.as_str() {
                        "auto" => FormatSetting::Auto,
                        "dxt1" | "bc1" => FormatSetting::Dxt1,
                        "dxt3" | "bc2" => FormatSetting::Dxt3,
                        "dxt5" | "bc3" => FormatSetting::Dxt5,
                        "bc4" | "ati1" => FormatSetting::Bc4,
                        "bc5" | "ati2" => FormatSetting::Bc5,
                        "bc7" => FormatSetting::Bc7,
                        "rgba8" | "rgba" => FormatSetting::Rgba8,
                        "bgra8" | "bgra" | "a8r8g8b8" => FormatSetting::Bgra8,
                        _ => cfg.format,
                    };
                }
                "container" | "header" => {
                    cfg.container = match val.as_str() {
                        "auto" => ContainerSetting::Auto,
                        "d3d9" | "dx9" | "legacy" => ContainerSetting::D3d9,
                        "dx10" | "dxgi" => ContainerSetting::Dx10,
                        _ => cfg.container,
                    };
                }
                "mipmaps" | "mips" => {
                    cfg.mipmaps = match val.as_str() {
                        "auto" => MipmapSetting::Auto,
                        "full" | "true" | "yes" => MipmapSetting::Full,
                        "none" | "false" | "no" | "0" | "1" => MipmapSetting::None,
                        other => {
                            let stripped = other.strip_prefix("max").unwrap_or(other).trim();
                            match stripped.parse::<u32>() {
                                Ok(0 | 1) => MipmapSetting::None,
                                Ok(n) if (2..=16).contains(&n) => MipmapSetting::Max(n),
                                _ => cfg.mipmaps,
                            }
                        }
                    };
                }
                "quality" => {
                    cfg.quality = match val.as_str() {
                        "auto" => QualitySetting::Auto,
                        "quality" | "high" => QualitySetting::Quality,
                        "rdo" | "archive" => QualitySetting::Rdo,
                        "fast" | "quick" => QualitySetting::Fast,
                        _ => cfg.quality,
                    };
                }
                "srgb" | "color_space" => {
                    cfg.color_space = match val.as_str() {
                        "auto" => ColorSpaceSetting::Auto,
                        "linear" | "unorm" | "false" | "0" => ColorSpaceSetting::Linear,
                        "srgb" | "true" | "1" => ColorSpaceSetting::Srgb,
                        _ => cfg.color_space,
                    };
                }
                "alpha" | "alpha_mode" => {
                    cfg.alpha_mode = match val.as_str() {
                        "auto" => AlphaModeSetting::Auto,
                        "straight" => AlphaModeSetting::Straight,
                        "premultiplied" | "premult" => AlphaModeSetting::Premultiplied,
                        "opaque" | "drop" | "none" => AlphaModeSetting::Opaque,
                        _ => cfg.alpha_mode,
                    };
                }
                "show_dialog" | "dialog" => {
                    cfg.show_dialog = match val.as_str() {
                        "true" | "yes" | "1" => true,
                        "false" | "no" | "0" => false,
                        _ => cfg.show_dialog,
                    };
                }
                "bounds" | "dialog_bounds" => {
                    if let Some(b) = DialogBounds::parse(&val) {
                        cfg.dialog_bounds = Some(b);
                    }
                }
                _ => {}
            }
        }

        cfg
    }

    pub fn to_ini_string(self) -> String {
        let mut out = format!(
            "# Rusty DDS ImageGlass 10 plugin configuration\n\
             format = {}\n\
             container = {}\n\
             mipmaps = {}\n\
             quality = {}\n\
             srgb = {}\n\
             alpha = {}\n\
             show_dialog = {}\n",
            self.format.as_ini_str(),
            self.container.as_ini_str(),
            self.mipmaps.as_ini_string(),
            self.quality.as_ini_str(),
            self.color_space.as_ini_str(),
            self.alpha_mode.as_ini_str(),
            self.show_dialog
        );
        if let Some(b) = self.dialog_bounds {
            out.push_str(&format!("bounds = {},{},{},{}\n", b.x, b.y, b.w, b.h));
        }
        out
    }

    pub fn plugin_ini_path(host_config_dir: &Path) -> PathBuf {
        host_config_dir
            .join("_plugins")
            .join("Plugin_RustyDds")
            .join("dds_encoder.ini")
    }

    pub fn load_from_host_config_dir(host_config_dir: Option<&Path>) -> Self {
        let Some(base) = host_config_dir else {
            return Self::default();
        };

        let candidates = [
            Self::plugin_ini_path(base),
            base.join("_plugins")
                .join("ig_rusty_dds")
                .join("dds_encoder.ini"),
            base.join("_plugins").join("dds_encoder.ini"),
        ];

        for candidate in candidates {
            if let Ok(raw) = std::fs::read(&candidate) {
                if let Some(content) = decode_ini_bytes(&raw) {
                    return Self::parse(&content);
                }
            }
        }

        Self::default()
    }

    pub fn save_to_host_config_dir(&self, host_config_dir: Option<&Path>) -> std::io::Result<()> {
        let Some(base) = host_config_dir else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "host config directory unavailable",
            ));
        };

        let _lock = INI_WRITE_LOCK.lock().ok();
        let path = Self::plugin_ini_path(base);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_bytes_atomic(&path, self.to_ini_string().as_bytes())
    }

    pub fn update_bounds_only_in_host_config_dir(
        host_config_dir: Option<&Path>,
        bounds: DialogBounds,
    ) -> std::io::Result<()> {
        let Some(base) = host_config_dir else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "host config directory unavailable",
            ));
        };

        let _lock = INI_WRITE_LOCK.lock().ok();
        let mut current = Self::load_from_host_config_dir(Some(base));
        if current.dialog_bounds == Some(bounds) {
            return Ok(());
        }
        current.dialog_bounds = Some(bounds);
        let path = Self::plugin_ini_path(base);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_bytes_atomic(&path, current.to_ini_string().as_bytes())
    }

    pub fn update_dialog_pref_and_bounds_in_host_config_dir(
        host_config_dir: Option<&Path>,
        show_dialog: bool,
        bounds: Option<DialogBounds>,
    ) -> std::io::Result<()> {
        let Some(base) = host_config_dir else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "host config directory unavailable",
            ));
        };

        let _lock = INI_WRITE_LOCK.lock().ok();
        let mut current = Self::load_from_host_config_dir(Some(base));
        if current.show_dialog == show_dialog
            && (bounds.is_none() || current.dialog_bounds == bounds)
        {
            return Ok(());
        }
        current.show_dialog = show_dialog;
        if let Some(b) = bounds {
            current.dialog_bounds = Some(b);
        }
        let path = Self::plugin_ini_path(base);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_bytes_atomic(&path, current.to_ini_string().as_bytes())
    }
}
