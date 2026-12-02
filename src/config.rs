//! Optional user override config (`dds_encoder.ini`) loader.

use std::path::Path;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContainerSetting {
    #[default]
    Auto,
    D3d9,
    Dx10,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MipmapSetting {
    #[default]
    Auto,
    Full,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QualitySetting {
    #[default]
    Auto,
    Quality,
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EncoderConfig {
    pub format: FormatSetting,
    pub container: ContainerSetting,
    pub mipmaps: MipmapSetting,
    pub quality: QualitySetting,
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
                _ => {}
            }
        }

        cfg
    }

    pub fn load_from_host_config_dir(host_config_dir: Option<&Path>) -> Self {
        let Some(base) = host_config_dir else {
            return Self::default();
        };

        let candidates = [
            base.join("_plugins")
                .join("Plugin_RustyDds")
                .join("dds_encoder.ini"),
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
}
