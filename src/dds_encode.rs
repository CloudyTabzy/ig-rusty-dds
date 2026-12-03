//! DDS encoding pipeline built on `rusty_dds`.

use std::fs::File;
use std::io::{Read, Write};
use std::mem::offset_of;
use std::path::Path;

use rusty_dds::{
    D3DFormat, Dds, DecodeContent, DxgiFormat, EncodeLayout, EncodeQuality, NewD3dParams,
    SubresourceId,
};

use crate::abi::{pixel_format, status, IGEncodeOptions, IGPixelBuffer, IGStatus};
use crate::config::{
    ContainerSetting, EncoderConfig, FormatSetting, MipmapSetting, QualitySetting,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetFormat {
    Dxt1,
    Dxt3,
    Dxt5,
    Bc7,
    Rgba8,
    Bgra8,
}

impl TargetFormat {
    fn to_decode_content(self) -> DecodeContent {
        match self {
            TargetFormat::Dxt1 => DecodeContent::Bc1,
            TargetFormat::Dxt3 => DecodeContent::Bc2,
            TargetFormat::Dxt5 => DecodeContent::Bc3,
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
            TargetFormat::Bc7 => None,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodePlan {
    pub format: TargetFormat,
    pub container: ContainerKind,
    pub mipmap_levels: u32,
    pub quality: EncodeQuality,
}

/// Reads up to 148 bytes of an existing `.dds` file to detect its compression format,
/// header type (legacy D3D9 vs DX10), and whether it stores a mipmap chain.
pub fn inspect_source_dds(path: &Path) -> Option<SourceDdsMetadata> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 148];
    let n = file.read(&mut buf).ok()?;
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
            let format = map_dxgi_raw(dxgi_raw)?;
            return Some(SourceDdsMetadata {
                format,
                container: ContainerKind::Dx10,
                has_mipmaps,
            });
        }

        let format = match fourcc {
            b"DXT1" => TargetFormat::Dxt1,
            b"DXT2" | b"DXT3" => TargetFormat::Dxt3,
            b"DXT4" | b"DXT5" => TargetFormat::Dxt5,
            _ => return None,
        };
        return Some(SourceDdsMetadata {
            format,
            container: ContainerKind::D3d9,
            has_mipmaps,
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
        });
    }

    None
}

fn map_dxgi_raw(raw: u32) -> Option<TargetFormat> {
    let fmt = dxgi_from_u32(raw)?;
    match fmt {
        DxgiFormat::BC1_Typeless | DxgiFormat::BC1_UNorm | DxgiFormat::BC1_UNorm_sRGB => {
            Some(TargetFormat::Dxt1)
        }
        DxgiFormat::BC2_Typeless | DxgiFormat::BC2_UNorm | DxgiFormat::BC2_UNorm_sRGB => {
            Some(TargetFormat::Dxt3)
        }
        DxgiFormat::BC3_Typeless | DxgiFormat::BC3_UNorm | DxgiFormat::BC3_UNorm_sRGB => {
            Some(TargetFormat::Dxt5)
        }
        DxgiFormat::BC7_Typeless | DxgiFormat::BC7_UNorm | DxgiFormat::BC7_UNorm_sRGB => {
            Some(TargetFormat::Bc7)
        }
        DxgiFormat::R8G8B8A8_Typeless
        | DxgiFormat::R8G8B8A8_UNorm
        | DxgiFormat::R8G8B8A8_UNorm_sRGB => Some(TargetFormat::Rgba8),
        DxgiFormat::B8G8R8A8_Typeless
        | DxgiFormat::B8G8R8A8_UNorm
        | DxgiFormat::B8G8R8A8_UNorm_sRGB
        | DxgiFormat::B8G8R8X8_Typeless
        | DxgiFormat::B8G8R8X8_UNorm
        | DxgiFormat::B8G8R8X8_UNorm_sRGB => Some(TargetFormat::Bgra8),
        _ => None,
    }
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
pub fn bgra_to_rgba_packed_and_has_alpha(
    data: &[u8],
    width: u32,
    height: u32,
    stride: usize,
) -> Result<(Vec<u8>, bool), IGStatus> {
    if width == 0 || height == 0 {
        return Err(status::INVALID_ARG);
    }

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
    let mut rgba = vec![0u8; out_len];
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

    let container = if format == TargetFormat::Bc7 {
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
        MipmapSetting::None => 1,
        MipmapSetting::Auto => match source_meta {
            Some(meta) if !meta.has_mipmaps => 1,
            _ => full_mips,
        },
    };

    let quality = match config.quality {
        QualitySetting::Quality => EncodeQuality::Quality,
        QualitySetting::Fast => EncodeQuality::Fast,
        QualitySetting::Auto => {
            if host_quality < 50 {
                EncodeQuality::Fast
            } else {
                EncodeQuality::Quality
            }
        }
    };

    EncodePlan {
        format,
        container,
        mipmap_levels,
        quality,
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

    let layout = EncodeLayout::flat_2d(plan.format.to_decode_content(), width, height)
        .with_mips(plan.mipmap_levels)
        .with_quality(plan.quality);

    let encoded_dxgi = Dds::encode_from_rgba8(rgba, layout).map_err(|_| status::ENCODE_FAILED)?;
    if is_canceled() {
        return Err(status::CANCELED);
    }

    let output_dds = match plan.container {
        ContainerKind::Dx10 => encoded_dxgi,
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

    let mut out_bytes = Vec::with_capacity(148 + output_dds.data.len());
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
        .decode_rgba8(SubresourceId {
            mip: mip_level,
            layer: 0,
            face: 0,
        })
        .ok()?;
    Some((decoded.pixels, decoded.width, decoded.height))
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
    source_path: Option<String>,
}

unsafe fn parse_encode_options(options: *const IGEncodeOptions) -> ParsedEncodeOptions {
    let mut parsed = ParsedEncodeOptions {
        quality: 100,
        preserve_alpha: true,
        source_path: None,
    };

    if options.is_null() {
        return parsed;
    }

    let size = (*options).struct_size as usize;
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
        parsed.source_path = (*options).source_file_path.to_string_lossy();
    }

    parsed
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

    let bgra = std::slice::from_raw_parts(buf.data, slice_len);
    let opts = parse_encode_options(options);

    let source_meta = opts
        .source_path
        .as_deref()
        .map(Path::new)
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
        })
        .and_then(inspect_source_dds);

    let dds_bytes = if config.show_dialog {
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

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(dest_path)?;
        file.write_all(&dds_bytes)?;
        file.flush()?;
        Ok(())
    })();

    match write_res {
        Ok(()) => status::OK,
        Err(_) => status::IO_ERROR,
    }
}
