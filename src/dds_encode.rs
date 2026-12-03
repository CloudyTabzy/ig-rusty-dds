//! DDS encoding pipeline built on `rusty_dds`.

use std::borrow::Cow;
use std::fs::File;
use std::io::Read;
use std::mem::{align_of, offset_of};
use std::path::{Path, PathBuf};

use rusty_dds::{
    psnr_rgba8, AlphaMode, D3DFormat, Dds, DecodeContent, DecodeOptions, DxgiFormat, EncodeLayout,
    EncodeQuality, NewD3dParams, Rdo, SingleChannel, SubresourceId,
};

use crate::abi::{pixel_format, status, IGEncodeOptions, IGPixelBuffer, IGStatus};
use crate::config::{
    AlphaModeSetting, ColorSpaceSetting, ContainerSetting, EncoderConfig, FormatSetting,
    MipmapSetting, QualitySetting,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetFormat {
    Dxt1,
    Dxt3,
    Dxt5,
    Bc4,
    Bc5,
    Bc7,
    Rgba8,
    Bgra8,
}

impl TargetFormat {
    pub const fn supports_d3d9(self) -> bool {
        matches!(
            self,
            TargetFormat::Dxt1
                | TargetFormat::Dxt3
                | TargetFormat::Dxt5
                | TargetFormat::Rgba8
                | TargetFormat::Bgra8
        )
    }

    pub const fn supports_srgb(self) -> bool {
        matches!(
            self,
            TargetFormat::Dxt1
                | TargetFormat::Dxt3
                | TargetFormat::Dxt5
                | TargetFormat::Bc7
                | TargetFormat::Rgba8
                | TargetFormat::Bgra8
        )
    }

    pub const fn supports_alpha(self) -> bool {
        matches!(
            self,
            TargetFormat::Dxt3
                | TargetFormat::Dxt5
                | TargetFormat::Bc7
                | TargetFormat::Rgba8
                | TargetFormat::Bgra8
        )
    }

    pub const fn supports_rdo(self) -> bool {
        matches!(self, TargetFormat::Dxt1 | TargetFormat::Bc7)
    }

    fn to_decode_content(self) -> DecodeContent {
        match self {
            TargetFormat::Dxt1 => DecodeContent::Bc1,
            TargetFormat::Dxt3 => DecodeContent::Bc2,
            TargetFormat::Dxt5 => DecodeContent::Bc3,
            TargetFormat::Bc4 => DecodeContent::Bc4UNorm,
            TargetFormat::Bc5 => DecodeContent::Bc5UNorm,
            TargetFormat::Bc7 => DecodeContent::Bc7,
            TargetFormat::Rgba8 => DecodeContent::Rgba8,
            TargetFormat::Bgra8 => DecodeContent::Bgra8,
        }
    }

    fn to_d3d_format(self) -> Option<D3DFormat> {
        match self {
            TargetFormat::Dxt1 => Some(D3DFormat::DXT1),
            TargetFormat::Dxt3 => Some(D3DFormat::DXT3),
            TargetFormat::Dxt5 => Some(D3DFormat::DXT5),
            TargetFormat::Bgra8 => Some(D3DFormat::A8R8G8B8),
            TargetFormat::Rgba8 => Some(D3DFormat::A8B8G8R8),
            TargetFormat::Bc4 | TargetFormat::Bc5 | TargetFormat::Bc7 => None,
        }
    }

    fn to_srgb_dxgi_format(self) -> Option<DxgiFormat> {
        match self {
            TargetFormat::Dxt1 => Some(DxgiFormat::BC1_UNorm_sRGB),
            TargetFormat::Dxt3 => Some(DxgiFormat::BC2_UNorm_sRGB),
            TargetFormat::Dxt5 => Some(DxgiFormat::BC3_UNorm_sRGB),
            TargetFormat::Bc7 => Some(DxgiFormat::BC7_UNorm_sRGB),
            TargetFormat::Rgba8 => Some(DxgiFormat::R8G8B8A8_UNorm_sRGB),
            TargetFormat::Bgra8 => Some(DxgiFormat::B8G8R8A8_UNorm_sRGB),
            TargetFormat::Bc4 | TargetFormat::Bc5 => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    D3d9,
    Dx10,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceDdsMetadata {
    pub format: TargetFormat,
    pub container: ContainerKind,
    pub has_mipmaps: bool,
    pub is_srgb: bool,
    pub alpha_mode: Option<AlphaMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodePlan {
    pub format: TargetFormat,
    pub container: ContainerKind,
    pub mipmap_levels: u32,
    pub quality: EncodeQuality,
    pub use_rdo: bool,
    pub is_srgb: bool,
    pub alpha_mode: AlphaMode,
}

/// Reads up to 148 bytes of an existing `.dds` file to detect its compression format,
/// header type (legacy D3D9 vs DX10), sRGB transfer flag, alpha mode, and mipmap presence.
pub fn inspect_source_dds(path: &Path) -> Option<SourceDdsMetadata> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 148];
    let mut n = 0usize;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(read_n) => n += read_n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    if n < 128 || &buf[0..4] != b"DDS " {
        return None;
    }

    let mip_count = u32::from_le_bytes(buf[28..32].try_into().ok()?);
    let has_mipmaps = mip_count > 1;

    let pf_flags = u32::from_le_bytes(buf[80..84].try_into().ok()?);
    let fourcc = &buf[84..88];
    let rgb_bits = u32::from_le_bytes(buf[88..92].try_into().ok()?);
    let r_mask = u32::from_le_bytes(buf[92..96].try_into().ok()?);
    let g_mask = u32::from_le_bytes(buf[96..100].try_into().ok()?);
    let b_mask = u32::from_le_bytes(buf[100..104].try_into().ok()?);
    let a_mask = u32::from_le_bytes(buf[104..108].try_into().ok()?);

    // DDPF_FOURCC = 0x4
    if (pf_flags & 0x4) != 0 {
        if fourcc == b"DX10" {
            if n < 148 {
                return None;
            }
            let dxgi_raw = u32::from_le_bytes(buf[128..132].try_into().ok()?);
            let (format, is_srgb) = map_dxgi_raw(dxgi_raw)?;
            let alpha_raw = u32::from_le_bytes(buf[144..148].try_into().ok()?);
            let alpha_mode = match alpha_raw {
                1 => Some(AlphaMode::Straight),
                2 => Some(AlphaMode::PreMultiplied),
                3 => Some(AlphaMode::Opaque),
                _ => None,
            };
            return Some(SourceDdsMetadata {
                format,
                container: ContainerKind::Dx10,
                has_mipmaps,
                is_srgb,
                alpha_mode,
            });
        }

        let format = match fourcc {
            b"DXT1" => TargetFormat::Dxt1,
            b"DXT2" | b"DXT3" => TargetFormat::Dxt3,
            b"DXT4" | b"DXT5" => TargetFormat::Dxt5,
            b"ATI1" | b"BC4U" | b"BC4S" => TargetFormat::Bc4,
            b"ATI2" | b"BC5U" | b"BC5S" => TargetFormat::Bc5,
            _ => return None,
        };
        return Some(SourceDdsMetadata {
            format,
            container: ContainerKind::D3d9,
            has_mipmaps,
            is_srgb: false,
            alpha_mode: if (pf_flags & 0x1) == 0 || a_mask == 0 {
                Some(AlphaMode::Opaque)
            } else {
                None
            },
        });
    }

    // DDPF_RGB = 0x40
    if (pf_flags & 0x40) != 0 {
        let format = match (rgb_bits, r_mask, g_mask, b_mask, a_mask) {
            (32 | 24, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, _) => TargetFormat::Bgra8,
            (32 | 24, 0x0000_00FF, 0x0000_FF00, 0x00FF_0000, _) => TargetFormat::Rgba8,
            _ => return None,
        };
        return Some(SourceDdsMetadata {
            format,
            container: ContainerKind::D3d9,
            has_mipmaps,
            is_srgb: false,
            alpha_mode: if (pf_flags & 0x1) == 0 || a_mask == 0 {
                Some(AlphaMode::Opaque)
            } else {
                None
            },
        });
    }

    None
}

fn map_dxgi_raw(raw: u32) -> Option<(TargetFormat, bool)> {
    let fmt = dxgi_from_u32(raw)?;
    let is_srgb = matches!(
        fmt,
        DxgiFormat::BC1_UNorm_sRGB
            | DxgiFormat::BC2_UNorm_sRGB
            | DxgiFormat::BC3_UNorm_sRGB
            | DxgiFormat::BC7_UNorm_sRGB
            | DxgiFormat::R8G8B8A8_UNorm_sRGB
            | DxgiFormat::B8G8R8A8_UNorm_sRGB
            | DxgiFormat::B8G8R8X8_UNorm_sRGB
    );
    let target = match fmt {
        DxgiFormat::BC1_Typeless | DxgiFormat::BC1_UNorm | DxgiFormat::BC1_UNorm_sRGB => {
            TargetFormat::Dxt1
        }
        DxgiFormat::BC2_Typeless | DxgiFormat::BC2_UNorm | DxgiFormat::BC2_UNorm_sRGB => {
            TargetFormat::Dxt3
        }
        DxgiFormat::BC3_Typeless | DxgiFormat::BC3_UNorm | DxgiFormat::BC3_UNorm_sRGB => {
            TargetFormat::Dxt5
        }
        DxgiFormat::BC4_Typeless | DxgiFormat::BC4_UNorm | DxgiFormat::BC4_SNorm => {
            TargetFormat::Bc4
        }
        DxgiFormat::BC5_Typeless | DxgiFormat::BC5_UNorm | DxgiFormat::BC5_SNorm => {
            TargetFormat::Bc5
        }
        DxgiFormat::BC7_Typeless | DxgiFormat::BC7_UNorm | DxgiFormat::BC7_UNorm_sRGB => {
            TargetFormat::Bc7
        }
        DxgiFormat::R8G8B8A8_Typeless
        | DxgiFormat::R8G8B8A8_UNorm
        | DxgiFormat::R8G8B8A8_UNorm_sRGB => TargetFormat::Rgba8,
        DxgiFormat::B8G8R8A8_Typeless
        | DxgiFormat::B8G8R8A8_UNorm
        | DxgiFormat::B8G8R8A8_UNorm_sRGB
        | DxgiFormat::B8G8R8X8_Typeless
        | DxgiFormat::B8G8R8X8_UNorm
        | DxgiFormat::B8G8R8X8_UNorm_sRGB => TargetFormat::Bgra8,
        _ => return None,
    };
    Some((target, is_srgb))
}

fn dxgi_from_u32(raw: u32) -> Option<DxgiFormat> {
    match raw {
        27 => Some(DxgiFormat::R8G8B8A8_Typeless),
        28 => Some(DxgiFormat::R8G8B8A8_UNorm),
        29 => Some(DxgiFormat::R8G8B8A8_UNorm_sRGB),
        70 => Some(DxgiFormat::BC1_Typeless),
        71 => Some(DxgiFormat::BC1_UNorm),
        72 => Some(DxgiFormat::BC1_UNorm_sRGB),
        73 => Some(DxgiFormat::BC2_Typeless),
        74 => Some(DxgiFormat::BC2_UNorm),
        75 => Some(DxgiFormat::BC2_UNorm_sRGB),
        76 => Some(DxgiFormat::BC3_Typeless),
        77 => Some(DxgiFormat::BC3_UNorm),
        78 => Some(DxgiFormat::BC3_UNorm_sRGB),
        79 => Some(DxgiFormat::BC4_Typeless),
        80 => Some(DxgiFormat::BC4_UNorm),
        81 => Some(DxgiFormat::BC4_SNorm),
        82 => Some(DxgiFormat::BC5_Typeless),
        83 => Some(DxgiFormat::BC5_UNorm),
        84 => Some(DxgiFormat::BC5_SNorm),
        87 => Some(DxgiFormat::B8G8R8A8_UNorm),
        88 => Some(DxgiFormat::B8G8R8X8_UNorm),
        90 => Some(DxgiFormat::B8G8R8A8_Typeless),
        91 => Some(DxgiFormat::B8G8R8A8_UNorm_sRGB),
        92 => Some(DxgiFormat::B8G8R8X8_Typeless),
        93 => Some(DxgiFormat::B8G8R8X8_UNorm_sRGB),
        97 => Some(DxgiFormat::BC7_Typeless),
        98 => Some(DxgiFormat::BC7_UNorm),
        99 => Some(DxgiFormat::BC7_UNorm_sRGB),
        _ => None,
    }
}

/// Converts strided unpremultiplied `BGRA8` rows into tightly packed `RGBA8`
/// and reports whether any pixel carries non-opaque alpha (`a < 255`).
const MAX_ENCODE_DIMENSION: u32 = 32_768;
const MAX_ENCODE_PIXELS: u64 = 1u64 << 29; // Cap below rusty_dds mips u32 multiplication overflow (~536 MP)

fn validate_encode_dimensions(width: u32, height: u32) -> Result<(), IGStatus> {
    if width == 0 || height == 0 {
        return Err(status::INVALID_ARG);
    }
    let px = (width as u64).saturating_mul(height as u64);
    if width > MAX_ENCODE_DIMENSION || height > MAX_ENCODE_DIMENSION || px > MAX_ENCODE_PIXELS {
        return Err(status::OUT_OF_MEMORY);
    }
    Ok(())
}

pub fn bgra_to_rgba_packed_and_has_alpha(
    data: &[u8],
    width: u32,
    height: u32,
    stride: usize,
) -> Result<(Vec<u8>, bool), IGStatus> {
    validate_encode_dimensions(width, height)?;

    let w = width as usize;
    let h = height as usize;
    let row_bytes = w.checked_mul(4).ok_or(status::OUT_OF_MEMORY)?;
    if stride < row_bytes {
        return Err(status::INVALID_ARG);
    }

    let min_input_len = (h - 1)
        .checked_mul(stride)
        .and_then(|off| off.checked_add(row_bytes))
        .ok_or(status::INVALID_ARG)?;
    if data.len() < min_input_len {
        return Err(status::INVALID_ARG);
    }

    let out_len = row_bytes.checked_mul(h).ok_or(status::OUT_OF_MEMORY)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(out_len)
        .map_err(|_| status::OUT_OF_MEMORY)?;
    rgba.resize(out_len, 0);
    let mut has_alpha = false;

    for y in 0..h {
        let src_row = &data[y * stride..y * stride + row_bytes];
        let dst_row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];

        let (src_chunks, _) = src_row.as_chunks::<4>();
        let (dst_chunks, _) = dst_row.as_chunks_mut::<4>();
        for (src_px, dst_px) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
            dst_px[0] = src_px[2];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[0];
            dst_px[3] = src_px[3];
            has_alpha |= src_px[3] != 255;
        }
    }

    Ok((rgba, has_alpha))
}

pub fn resolve_encode_plan(
    width: u32,
    height: u32,
    preserve_alpha: bool,
    host_quality: i32,
    has_real_alpha: bool,
    source_meta: Option<SourceDdsMetadata>,
    config: EncoderConfig,
) -> EncodePlan {
    let effective_alpha = preserve_alpha && has_real_alpha;

    let format = match config.format {
        FormatSetting::Dxt1 => TargetFormat::Dxt1,
        FormatSetting::Dxt3 => TargetFormat::Dxt3,
        FormatSetting::Dxt5 => TargetFormat::Dxt5,
        FormatSetting::Bc4 => TargetFormat::Bc4,
        FormatSetting::Bc5 => TargetFormat::Bc5,
        FormatSetting::Bc7 => TargetFormat::Bc7,
        FormatSetting::Rgba8 => TargetFormat::Rgba8,
        FormatSetting::Bgra8 => TargetFormat::Bgra8,
        FormatSetting::Auto => match source_meta {
            Some(meta) => {
                // Upgrade opaque DXT1 -> DXT5 if edits introduced actual transparency.
                if meta.format == TargetFormat::Dxt1 && effective_alpha {
                    TargetFormat::Dxt5
                } else {
                    meta.format
                }
            }
            None => {
                if effective_alpha {
                    TargetFormat::Dxt5
                } else {
                    TargetFormat::Dxt1
                }
            }
        },
    };

    let mut container = if !format.supports_d3d9() {
        ContainerKind::Dx10
    } else {
        match config.container {
            ContainerSetting::D3d9 => ContainerKind::D3d9,
            ContainerSetting::Dx10 => ContainerKind::Dx10,
            ContainerSetting::Auto => match source_meta {
                Some(meta) => meta.container,
                None => ContainerKind::D3d9,
            },
        }
    };

    let full_mips = width.max(height).max(1).ilog2() + 1;
    let mipmap_levels = match config.mipmaps {
        MipmapSetting::Full => full_mips,
        MipmapSetting::Max(cap) => full_mips.min(cap).max(1),
        MipmapSetting::None => 1,
        MipmapSetting::Auto => match source_meta {
            Some(meta) if !meta.has_mipmaps => 1,
            _ => full_mips,
        },
    };

    let (quality, want_rdo) = match config.quality {
        QualitySetting::Quality => (EncodeQuality::Quality, false),
        QualitySetting::Rdo => (EncodeQuality::Quality, true),
        QualitySetting::Fast => (EncodeQuality::Fast, false),
        QualitySetting::Auto => {
            if host_quality < 50 {
                (EncodeQuality::Fast, false)
            } else {
                (EncodeQuality::Quality, false)
            }
        }
    };
    let use_rdo = want_rdo && format.supports_rdo();

    let mut alpha_mode = if !format.supports_alpha() {
        AlphaMode::Opaque
    } else {
        match config.alpha_mode {
            AlphaModeSetting::Straight => AlphaMode::Straight,
            AlphaModeSetting::Premultiplied => AlphaMode::PreMultiplied,
            AlphaModeSetting::Opaque => AlphaMode::Opaque,
            AlphaModeSetting::Auto => {
                if !effective_alpha {
                    AlphaMode::Opaque
                } else {
                    source_meta
                        .and_then(|m| m.alpha_mode)
                        .unwrap_or(AlphaMode::Straight)
                }
            }
        }
    };

    // Legacy D3D9 containers in this encoder do not emit DX10 AlphaMode metadata or DXT2/4;
    // keep Premultiplied restricted to DX10 (promoting Container=Auto when requested).
    if alpha_mode == AlphaMode::PreMultiplied && container == ContainerKind::D3d9 {
        if config.container == ContainerSetting::Auto {
            container = ContainerKind::Dx10;
        } else {
            alpha_mode = AlphaMode::Straight;
        }
    }

    let is_srgb = if container == ContainerKind::Dx10 && format.supports_srgb() {
        match config.color_space {
            ColorSpaceSetting::Srgb => true,
            ColorSpaceSetting::Linear => false,
            ColorSpaceSetting::Auto => source_meta.is_some_and(|m| m.is_srgb),
        }
    } else {
        false
    };

    EncodePlan {
        format,
        container,
        mipmap_levels,
        quality,
        use_rdo,
        is_srgb,
        alpha_mode,
    }
}

pub struct EncodeInput<'a> {
    pub bgra: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub preserve_alpha: bool,
    pub host_quality: i32,
    pub source_meta: Option<SourceDdsMetadata>,
    pub config: EncoderConfig,
}

fn try_clone_rgba(rgba: &[u8]) -> Result<Vec<u8>, IGStatus> {
    let mut out = Vec::new();
    out.try_reserve_exact(rgba.len())
        .map_err(|_| status::OUT_OF_MEMORY)?;
    out.extend_from_slice(rgba);
    Ok(out)
}

fn prepare_rgba_for_plan<'a>(
    rgba: &'a [u8],
    plan: EncodePlan,
) -> Result<Cow<'a, [u8]>, IGStatus> {
    if !plan.format.supports_alpha() {
        // Opaque DXT1 (BC1) in rusty_dds triggers 3-color punch-through mode on uniform white
        // blocks and turns pixels with alpha < 128 into transparent black; normalize alpha to 255.
        if plan.format == TargetFormat::Dxt1
            && rgba.as_chunks::<4>().0.iter().any(|px| px[3] != 255)
        {
            let mut out = try_clone_rgba(rgba)?;
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            return Ok(Cow::Owned(out));
        }
        return Ok(Cow::Borrowed(rgba));
    }
    match plan.alpha_mode {
        AlphaMode::Opaque => {
            let mut out = try_clone_rgba(rgba)?;
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            Ok(Cow::Owned(out))
        }
        AlphaMode::PreMultiplied => {
            let mut out = try_clone_rgba(rgba)?;
            for px in out.as_chunks_mut::<4>().0 {
                let a = px[3] as u16;
                px[0] = ((px[0] as u16 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * a + 127) / 255) as u8;
            }
            Ok(Cow::Owned(out))
        }
        AlphaMode::Straight | AlphaMode::Unknown | AlphaMode::Custom => Ok(Cow::Borrowed(rgba)),
    }
}

pub fn encode_rgba_with_plan(
    rgba: &[u8],
    width: u32,
    height: u32,
    plan: EncodePlan,
    is_canceled: &dyn Fn() -> bool,
) -> Result<(Dds, Vec<u8>), IGStatus> {
    if is_canceled() {
        return Err(status::CANCELED);
    }
    validate_encode_dimensions(width, height)?;
    let expected_rgba = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(status::OUT_OF_MEMORY)?;
    if rgba.len() < expected_rgba {
        return Err(status::INVALID_ARG);
    }

    let prepared = prepare_rgba_for_plan(rgba, plan)?;

    let mut layout = EncodeLayout::flat_2d(plan.format.to_decode_content(), width, height)
        .with_mips(plan.mipmap_levels)
        .with_quality(plan.quality);
    if plan.use_rdo {
        let lambda = match plan.format {
            TargetFormat::Dxt1 => 25.0,
            TargetFormat::Bc7 => 4.0,
            _ => 0.0,
        };
        if lambda > 0.0 {
            layout = layout.with_rdo(Rdo::lambda(lambda));
        }
    }

    let mut encoded_dxgi =
        Dds::encode_from_rgba8(prepared.as_ref(), layout).map_err(|_| status::ENCODE_FAILED)?;
    if is_canceled() {
        return Err(status::CANCELED);
    }

    let output_dds = match plan.container {
        ContainerKind::Dx10 => {
            if let Some(h10) = encoded_dxgi.header10.as_mut() {
                h10.alpha_mode = plan.alpha_mode;
                if plan.is_srgb {
                    if let Some(srgb_fmt) = plan.format.to_srgb_dxgi_format() {
                        h10.dxgi_format = srgb_fmt;
                    }
                }
            }
            encoded_dxgi
        }
        ContainerKind::D3d9 => {
            let Some(d3d_fmt) = plan.format.to_d3d_format() else {
                return Err(status::ENCODE_FAILED);
            };
            let mut d3d_dds = Dds::new_d3d(NewD3dParams {
                height,
                width,
                depth: None,
                format: d3d_fmt,
                mipmap_levels: (plan.mipmap_levels > 1).then_some(plan.mipmap_levels),
                caps2: None,
            })
            .map_err(|_| status::ENCODE_FAILED)?;

            if d3d_dds.data.len() != encoded_dxgi.data.len() {
                return Err(status::ENCODE_FAILED);
            }
            d3d_dds.data = encoded_dxgi.data;
            d3d_dds
        }
    };

    let mut out_bytes = Vec::new();
    let cap = 148usize
        .checked_add(output_dds.data.len())
        .ok_or(status::OUT_OF_MEMORY)?;
    out_bytes
        .try_reserve_exact(cap)
        .map_err(|_| status::OUT_OF_MEMORY)?;
    output_dds
        .write(&mut out_bytes)
        .map_err(|_| status::ENCODE_FAILED)?;

    Ok((output_dds, out_bytes))
}

pub fn decode_mip_rgba8(dds: &Dds, mip_level: u32) -> Option<(Vec<u8>, u32, u32)> {
    if mip_level >= dds.get_num_mipmap_levels() {
        return None;
    }
    let decoded = dds
        .decode_rgba8_with(
            SubresourceId {
                mip: mip_level,
                layer: 0,
                face: 0,
            },
            DecodeOptions::new().single_channel(SingleChannel::Grey),
        )
        .ok()?;
    Some((decoded.pixels, decoded.width, decoded.height))
}

pub fn compute_mip0_psnr_db(orig_rgba: &[u8], mip0_rgba: &[u8]) -> Option<f64> {
    psnr_rgba8(orig_rgba, mip0_rgba)
}

#[cfg(windows)]
fn is_shift_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    let state = unsafe { GetAsyncKeyState(VK_SHIFT as i32) as u16 };
    (state & 0x8000) != 0
}

#[cfg(not(windows))]
fn is_shift_held() -> bool {
    false
}

pub fn encode_bgra8_to_dds_bytes(
    input: &EncodeInput<'_>,
    is_canceled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, IGStatus> {
    if is_canceled() {
        return Err(status::CANCELED);
    }

    let (rgba, has_real_alpha) =
        bgra_to_rgba_packed_and_has_alpha(input.bgra, input.width, input.height, input.stride)?;
    if is_canceled() {
        return Err(status::CANCELED);
    }

    let plan = resolve_encode_plan(
        input.width,
        input.height,
        input.preserve_alpha,
        input.host_quality,
        has_real_alpha,
        input.source_meta,
        input.config,
    );

    let (_dds, out_bytes) =
        encode_rgba_with_plan(&rgba, input.width, input.height, plan, is_canceled)?;
    Ok(out_bytes)
}

struct ParsedEncodeOptions {
    quality: i32,
    preserve_alpha: bool,
    source_path: Option<PathBuf>,
}

unsafe fn parse_encode_options(
    options: *const IGEncodeOptions,
) -> Result<ParsedEncodeOptions, IGStatus> {
    let mut parsed = ParsedEncodeOptions {
        quality: 100,
        preserve_alpha: true,
        source_path: None,
    };

    if options.is_null() {
        return Ok(parsed);
    }
    if !(options as usize).is_multiple_of(align_of::<IGEncodeOptions>()) {
        return Err(status::INVALID_ARG);
    }

    let raw_size = std::ptr::addr_of!((*options).struct_size).read();
    let Ok(size) = usize::try_from(raw_size) else {
        return Err(status::INVALID_ARG);
    };
    if size < std::mem::size_of::<i32>() {
        return Err(status::INVALID_ARG);
    }

    let quality_end = offset_of!(IGEncodeOptions, quality) + std::mem::size_of::<i32>();
    if size >= quality_end {
        parsed.quality = (*options).quality.clamp(1, 100);
    }

    let preserve_alpha_end =
        offset_of!(IGEncodeOptions, preserve_alpha) + std::mem::size_of::<i32>();
    if size >= preserve_alpha_end {
        parsed.preserve_alpha = (*options).preserve_alpha != 0;
    }

    let source_path_end = offset_of!(IGEncodeOptions, source_file_path)
        + std::mem::size_of::<crate::abi::IGStringRef>();
    if size >= source_path_end {
        parsed.source_path = (*options).source_file_path.to_path_buf();
    }

    Ok(parsed)
}

/// Encodes an ImageGlass `IGPixelBuffer` directly to `dest_path`.
///
/// # Safety
/// Caller must ensure `source` and its `data` buffer are valid for the duration of the call,
/// and `options` (if non-null) is valid up to its `struct_size`.
pub unsafe fn encode_to_path(
    dest_path: &Path,
    source: *const IGPixelBuffer,
    options: *const IGEncodeOptions,
    config: EncoderConfig,
    host_config_dir: Option<&Path>,
    is_canceled: &dyn Fn() -> bool,
) -> IGStatus {
    encode_to_path_with_shift(
        dest_path,
        source,
        options,
        config,
        host_config_dir,
        is_canceled,
        is_shift_held(),
    )
}

/// Testable seam for [`encode_to_path`] with explicit Shift-override flag.
///
/// # Safety
/// Same invariants as [`encode_to_path`].
pub unsafe fn encode_to_path_with_shift(
    dest_path: &Path,
    source: *const IGPixelBuffer,
    options: *const IGEncodeOptions,
    config: EncoderConfig,
    host_config_dir: Option<&Path>,
    is_canceled: &dyn Fn() -> bool,
    shift_held: bool,
) -> IGStatus {
    if source.is_null() {
        return status::INVALID_ARG;
    }

    let buf = &*source;
    if buf.data.is_null() || buf.width <= 0 || buf.height <= 0 || buf.stride <= 0 {
        return status::INVALID_ARG;
    }

    if buf.pixel_format != pixel_format::BGRA8_UNORM {
        return status::UNSUPPORTED;
    }

    if is_canceled() {
        return status::CANCELED;
    }

    let width = buf.width as u32;
    let height = buf.height as u32;
    if let Err(st) = validate_encode_dimensions(width, height) {
        return st;
    }
    let stride = buf.stride as usize;
    let Some(row_bytes) = (width as usize).checked_mul(4) else {
        return status::OUT_OF_MEMORY;
    };
    if stride < row_bytes {
        return status::INVALID_ARG;
    }

    let Some(slice_len) = (height as usize - 1)
        .checked_mul(stride)
        .and_then(|off| off.checked_add(row_bytes))
    else {
        return status::INVALID_ARG;
    };

    let opts = match parse_encode_options(options) {
        Ok(o) => o,
        Err(st) => return st,
    };

    let bgra = std::slice::from_raw_parts(buf.data, slice_len);

    let source_meta = opts
        .source_path
        .as_deref()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
        })
        .and_then(inspect_source_dds);

    let show_ui = config.show_dialog || shift_held;

    let dds_bytes = if show_ui {
        let (rgba, has_real_alpha) = match bgra_to_rgba_packed_and_has_alpha(bgra, width, height, stride) {
            Ok(v) => v,
            Err(err_status) => return err_status,
        };
        let dialog_input = crate::dialog::DialogInput {
            rgba: &rgba,
            width,
            height,
            preserve_alpha: opts.preserve_alpha,
            has_real_alpha,
            host_quality: opts.quality,
            source_meta,
            dest_path,
            host_config_dir,
            initial_config: config,
            is_canceled,
        };
        match crate::dialog::show_export_dialog(&dialog_input) {
            crate::dialog::DialogOutcome::Save {
                dds_bytes,
                updated_config,
            } => {
                if let Some(new_cfg) = updated_config {
                    let _ = new_cfg.save_to_host_config_dir(host_config_dir);
                }
                dds_bytes
            }
            crate::dialog::DialogOutcome::Canceled => return status::CANCELED,
            crate::dialog::DialogOutcome::Error(err) => return err,
        }
    } else {
        let input = EncodeInput {
            bgra,
            width,
            height,
            stride,
            preserve_alpha: opts.preserve_alpha,
            host_quality: opts.quality,
            source_meta,
            config,
        };
        match encode_bgra8_to_dds_bytes(&input, is_canceled) {
            Ok(bytes) => bytes,
            Err(err_status) => return err_status,
        }
    };

    if is_canceled() {
        return status::CANCELED;
    }

    match crate::config::write_bytes_atomic(dest_path, &dds_bytes) {
        Ok(()) => status::OK,
        Err(_) => status::IO_ERROR,
    }
}
