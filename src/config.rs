//! Optional user override config (`dds_encoder.ini`) loader and writer.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatSetting {
    #[default]
    Auto,
    Dxt1,
    Dxt3,
    Dxt5,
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
    None,
}

impl MipmapSetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            MipmapSetting::Auto => "auto",
            MipmapSetting::Full => "full",
            MipmapSetting::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QualitySetting {
    #[default]
    Auto,
    Quality,
    Fast,
}

impl QualitySetting {
    pub const fn as_ini_str(self) -> &'static str {
        match self {
            QualitySetting::Auto => "auto",
            QualitySetting::Quality => "quality",
            QualitySetting::Fast => "fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderConfig {
    pub format: FormatSetting,
    pub container: ContainerSetting,
    pub mipmaps: MipmapSetting,
    pub quality: QualitySetting,
    pub show_dialog: bool,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            format: FormatSetting::Auto,
            container: ContainerSetting::Auto,
            mipmaps: MipmapSetting::Auto,
            quality: QualitySetting::Auto,
            show_dialog: true,
        }
    }
}

impl EncoderConfig {
    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();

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
                        "full" | "true" | "yes" | "1" => MipmapSetting::Full,
                        "none" | "false" | "no" | "0" => MipmapSetting::None,
                        _ => cfg.mipmaps,
                    };
                }
                "quality" => {
                    cfg.quality = match val.as_str() {
                        "auto" => QualitySetting::Auto,
                        "quality" | "high" => QualitySetting::Quality,
                        "fast" | "quick" => QualitySetting::Fast,
                        _ => cfg.quality,
                    };
                }
                "show_dialog" | "dialog" => {
                    cfg.show_dialog = match val.as_str() {
                        "true" | "yes" | "1" => true,
                        "false" | "no" | "0" => false,
                        _ => cfg.show_dialog,
                    };
                }
                _ => {}
            }
        }

        cfg
    }

    pub fn to_ini_string(self) -> String {
        format!(
            "# Rusty DDS ImageGlass 10 plugin configuration\n\
             format = {}\n\
             container = {}\n\
             mipmaps = {}\n\
             quality = {}\n\
             show_dialog = {}\n",
            self.format.as_ini_str(),
            self.container.as_ini_str(),
            self.mipmaps.as_ini_str(),
            self.quality.as_ini_str(),
            self.show_dialog
        )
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
            if let Ok(content) = std::fs::read_to_string(&candidate) {
                return Self::parse(&content);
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

        let path = Self::plugin_ini_path(base);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_ini_string())
    }
}
