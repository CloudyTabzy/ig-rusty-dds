//! Native DDS decoding via `rusty_dds` implementing ImageGlass 10's decode & metadata C ABI.

use std::ffi::c_void;
use std::path::Path;

use rusty_dds::{
    AlphaMode, D3DFormat, DdsView, DecodeOptions, DxgiFormat, Error as DdsError, SingleChannel,
    SubresourceId,
};

use crate::abi::{pixel_format, status, IGPixelBuffer, IGImageInfo, IGStatus};

/// Returns `true` if `sig` begins with the 4-byte `"DDS "` magic header.
pub fn can_handle_dds_signature(sig: &[u8]) -> bool {
    sig.len() >= 4 && &sig[..4] == b"DDS "
}

/// Converts a single-precision IEEE-754 float to IEEE-754 binary16 bits (round-to-nearest-even).
pub fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let abs = bits & 0x7FFF_FFFF;

    // Inf / NaN
    if abs >= 0x7F80_0000 {
        if abs > 0x7F80_0000 {
            // Preserve quiet NaN payload
            let nan_payload = ((abs >> 13) & 0x03FF).max(1) as u16;
            return sign | 0x7C00 | 0x0200 | nan_payload;
        }
        return sign | 0x7C00;
    }

    // Overflow -> Inf (max finite f16 is 65504.0 = 0x477FE000)
    if abs > 0x477F_E000 {
        return sign | 0x7C00;
    }

    // Normal f16 (>= 2^-14 = 0x38800000)
    if abs >= 0x3880_0000 {
        let exp = ((abs >> 23) as i32 - 127 + 15) as u32;
        let mant = abs & 0x007F_FFFF;
        let truncated = (mant >> 13) as u16;
        let round_bit = mant & 0x1000;
        let sticky = mant & 0x0FFF;
        let round_up = round_bit != 0 && (sticky != 0 || (truncated & 1) != 0);
        let mut h = sign | ((exp as u16) << 10) | truncated;
        if round_up {
            h += 1;
        }
        return h;
    }

    // Subnormal or underflow to zero (< 2^-25 = 0x33000000 rounds to +/-0)
    if abs < 0x3300_0000 {
        return sign;
    }

    let shift = 113i32 - ((abs >> 23) as i32);
    let mant = (abs & 0x007F_FFFF) | 0x0080_0000;
    let shifted = mant >> (shift + 13);
    let lost_shift = shift + 13;
    let half_bit = 1u32 << (lost_shift - 1);
    let mask = half_bit - 1;
    let rem = mant & (half_bit | mask);
    let mut h = sign | (shifted as u16);
    if rem > half_bit || (rem == half_bit && (h & 1) != 0) {
        h += 1;
    }
    h
}

fn is_hdr_dds(dds: &DdsView<'_>) -> bool {
    if dds.hdr_decode_content().is_ok() {
        return true;
    }
    if let Some(dxgi) = dds.get_dxgi_format() {
        return matches!(
            dxgi,
            DxgiFormat::R32G32B32A32_Typeless
                | DxgiFormat::R32G32B32A32_Float
                | DxgiFormat::R32G32B32_Typeless
                | DxgiFormat::R32G32B32_Float
                | DxgiFormat::R16G16B16A16_Typeless
                | DxgiFormat::R16G16B16A16_Float
                | DxgiFormat::R32G32_Typeless
                | DxgiFormat::R32G32_Float
                | DxgiFormat::R11G11B10_Float
                | DxgiFormat::R32_Typeless
                | DxgiFormat::R32_Float
                | DxgiFormat::R16G16_Float
                | DxgiFormat::R16_Float
                | DxgiFormat::R9G9B9E5_SharedExp
        );
    }
    if let Some(d3d) = dds.get_d3d_format() {
        return matches!(
            d3d,
            D3DFormat::A16B16G16R16F
                | D3DFormat::G16R16F
                | D3DFormat::R16F
                | D3DFormat::A32B32G32R32F
                | D3DFormat::G32R32F
                | D3DFormat::R32F
        );
    }
    false
}

fn is_srgb_dds(dds: &DdsView<'_>) -> bool {
    matches!(
        dds.get_dxgi_format(),
        Some(
            DxgiFormat::BC1_UNorm_sRGB
                | DxgiFormat::BC2_UNorm_sRGB
                | DxgiFormat::BC3_UNorm_sRGB
                | DxgiFormat::BC7_UNorm_sRGB
                | DxgiFormat::R8G8B8A8_UNorm_sRGB
                | DxgiFormat::B8G8R8A8_UNorm_sRGB
                | DxgiFormat::B8G8R8X8_UNorm_sRGB
        )
    )
}

fn dds_has_alpha(dds: &DdsView<'_>) -> bool {
    if dds
        .header10
        .as_ref()
        .is_some_and(|h| h.alpha_mode == AlphaMode::Opaque)
    {
        return false;
    }
    if let Some(dxgi) = dds.get_dxgi_format() {
        return matches!(
            dxgi,
            DxgiFormat::BC1_Typeless
                | DxgiFormat::BC1_UNorm
                | DxgiFormat::BC1_UNorm_sRGB
                | DxgiFormat::BC2_Typeless
                | DxgiFormat::BC2_UNorm
                | DxgiFormat::BC2_UNorm_sRGB
                | DxgiFormat::BC3_Typeless
                | DxgiFormat::BC3_UNorm
                | DxgiFormat::BC3_UNorm_sRGB
                | DxgiFormat::BC7_Typeless
                | DxgiFormat::BC7_UNorm
                | DxgiFormat::BC7_UNorm_sRGB
                | DxgiFormat::R8G8B8A8_Typeless
                | DxgiFormat::R8G8B8A8_UNorm
                | DxgiFormat::R8G8B8A8_UNorm_sRGB
                | DxgiFormat::R8G8B8A8_SNorm
                | DxgiFormat::R8G8B8A8_UInt
                | DxgiFormat::B8G8R8A8_Typeless
                | DxgiFormat::B8G8R8A8_UNorm
                | DxgiFormat::B8G8R8A8_UNorm_sRGB
                | DxgiFormat::R16G16B16A16_Typeless
                | DxgiFormat::R16G16B16A16_Float
                | DxgiFormat::R16G16B16A16_UNorm
                | DxgiFormat::R16G16B16A16_SNorm
                | DxgiFormat::R32G32B32A32_Typeless
                | DxgiFormat::R32G32B32A32_Float
                | DxgiFormat::R10G10B10A2_Typeless
                | DxgiFormat::R10G10B10A2_UNorm
                | DxgiFormat::B5G5R5A1_UNorm
                | DxgiFormat::B4G4R4A4_UNorm
                | DxgiFormat::A8_UNorm
        );
    }
    if let Some(d3d) = dds.get_d3d_format() {
        return matches!(
            d3d,
            D3DFormat::DXT1
                | D3DFormat::DXT2
                | D3DFormat::DXT3
                | D3DFormat::DXT4
                | D3DFormat::DXT5
                | D3DFormat::A8R8G8B8
                | D3DFormat::A8B8G8R8
                | D3DFormat::A16B16G16R16
                | D3DFormat::A16B16G16R16F
                | D3DFormat::A32B32G32R32F
                | D3DFormat::A2R10G10B10
                | D3DFormat::A2B10G10R10
                | D3DFormat::A1R5G5B5
                | D3DFormat::A4R4G4B4
                | D3DFormat::A8
                | D3DFormat::A8L8
                | D3DFormat::A4L4
        );
    }
    false
}

fn slice_id_for_frame(dds: &DdsView<'_>, frame_index: i32) -> Result<SubresourceId, IGStatus> {
    if frame_index < 0 {
        return Err(status::INVALID_ARG);
    }
    let idx = frame_index as u32;
    let total = dds.physical_slice_count().max(1);
    if idx >= total {
        return Err(status::INVALID_ARG);
    }
    let (layer, face) = if dds.is_cubemap() {
        (idx / 6, idx % 6)
    } else {
        (idx, 0)
    };
    Ok(SubresourceId {
        mip: 0,
        layer,
        face,
    })
}

fn map_dds_err(err: DdsError) -> IGStatus {
    match err {
        DdsError::UnsupportedFormat => status::UNSUPPORTED,
        DdsError::Io(_) => status::IO_ERROR,
        _ => status::DECODE_FAILED,
    }
}

fn unpremultiply_rgba8(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let a_u16 = a as u16;
            px[0] = (((px[0] as u16 * 255) + a_u16 / 2) / a_u16).min(255) as u8;
            px[1] = (((px[1] as u16 * 255) + a_u16 / 2) / a_u16).min(255) as u8;
            px[2] = (((px[2] as u16 * 255) + a_u16 / 2) / a_u16).min(255) as u8;
        }
    }
}

fn verify_decodable_or_probe(dds: &DdsView<'_>) -> Result<(), IGStatus> {
    if is_hdr_dds(dds) {
        return Ok(());
    }
    // Check fast LDR path or f32 wide path without full image work when possible.
    if dds.decode_content().is_ok() {
        return Ok(());
    }
    if matches!(
        dds.get_dxgi_format(),
        Some(
            DxgiFormat::B8G8R8X8_UNorm
                | DxgiFormat::B8G8R8X8_Typeless
                | DxgiFormat::B8G8R8X8_UNorm_sRGB
                | DxgiFormat::R16G16B16A16_UNorm
                | DxgiFormat::R16G16B16A16_SNorm
                | DxgiFormat::R16G16_UNorm
                | DxgiFormat::R16G16_SNorm
                | DxgiFormat::R16_UNorm
                | DxgiFormat::R16_SNorm
                | DxgiFormat::R8G8_UNorm
                | DxgiFormat::R8G8_SNorm
                | DxgiFormat::R8_UNorm
                | DxgiFormat::R8_SNorm
                | DxgiFormat::A8_UNorm
                | DxgiFormat::R10G10B10A2_UNorm
                | DxgiFormat::B5G6R5_UNorm
                | DxgiFormat::B5G5R5A1_UNorm
                | DxgiFormat::B4G4R4A4_UNorm
        )
    ) || matches!(
        dds.get_d3d_format(),
        Some(
            D3DFormat::X8R8G8B8
                | D3DFormat::X8B8G8R8
                | D3DFormat::R8G8B8
                | D3DFormat::R5G6B5
                | D3DFormat::A1R5G5B5
                | D3DFormat::X1R5G5B5
                | D3DFormat::A4R4G4B4
                | D3DFormat::X4R4G4B4
                | D3DFormat::A8
                | D3DFormat::L8
                | D3DFormat::L16
                | D3DFormat::A8L8
                | D3DFormat::A4L4
                | D3DFormat::A16B16G16R16
                | D3DFormat::A2R10G10B10
                | D3DFormat::A2B10G10R10
                | D3DFormat::G16R16
        )
    ) {
        return Ok(());
    }
    Err(status::UNSUPPORTED)
}

/// Populates `out_info` for `path` using `rusty_dds`.
///
/// # Safety
/// `out_info` must point to a valid writable `IGImageInfo`.
pub unsafe fn load_metadata_from_path(
    path: &Path,
    out_info: *mut IGImageInfo,
    is_canceled: &dyn Fn() -> bool,
) -> IGStatus {
    if out_info.is_null() {
        return status::INVALID_ARG;
    }
    if is_canceled() {
        return status::CANCELED;
    }

    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return status::IO_ERROR,
    };
    if is_canceled() {
        return status::CANCELED;
    }

    let dds = match DdsView::parse(&bytes) {
        Ok(d) => d,
        Err(e) => return map_dds_err(e),
    };
    if let Err(st) = verify_decodable_or_probe(&dds) {
        return st;
    }

    let width = dds.get_width();
    let height = dds.get_height();
    if width == 0 || height == 0 {
        return status::DECODE_FAILED;
    }

    let hdr = is_hdr_dds(&dds);
    let srgb = !hdr && is_srgb_dds(&dds);
    let frames = dds.physical_slice_count().clamp(1, i32::MAX as u32) as i32;

    *out_info = IGImageInfo {
        width: width as i32,
        height: height as i32,
        pixel_format: if hdr {
            pixel_format::RGBA_FLOAT16
        } else {
            pixel_format::RGBA8_UNORM
        },
        has_alpha: i32::from(dds_has_alpha(&dds)),
        hdr_transfer_fn: if hdr { 2 } else { 0 },
        color_space: if hdr {
            2
        } else if srgb {
            1
        } else {
            0
        },
        orientation: 1,
        frame_count: frames,
        file_size_bytes: bytes.len() as i64,
        icc_profile_data: std::ptr::null(),
        icc_profile_size: 0,
    };

    status::OK
}

/// Decodes frame `frame_index` (slice/cubemap face) of `path` into `out_buffer`.
///
/// # Safety
/// `out_buffer` must point to a valid writable `IGPixelBuffer`. The buffer must later be
/// released through [`free_pixel_buffer_impl`].
pub unsafe fn decode_static_raster_from_path(
    path: &Path,
    frame_index: i32,
    out_buffer: *mut IGPixelBuffer,
    is_canceled: &dyn Fn() -> bool,
) -> IGStatus {
    if out_buffer.is_null() {
        return status::INVALID_ARG;
    }
    if is_canceled() {
        return status::CANCELED;
    }

    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return status::IO_ERROR,
    };
    if is_canceled() {
        return status::CANCELED;
    }

    let dds = match DdsView::parse(&bytes) {
        Ok(d) => d,
        Err(e) => return map_dds_err(e),
    };
    let sub_id = match slice_id_for_frame(&dds, frame_index) {
        Ok(id) => id,
        Err(st) => return st,
    };

    let opts = DecodeOptions::new().single_channel(SingleChannel::Grey);
    let is_premul = dds
        .header10
        .as_ref()
        .is_some_and(|h| h.alpha_mode == AlphaMode::PreMultiplied);

    let (mut pixels, width, height, stride, px_fmt) = if is_hdr_dds(&dds) {
        let img = match dds.decode_rgba_f32_with(sub_id, opts) {
            Ok(i) => i,
            Err(e) => return map_dds_err(e),
        };
        let Some(stride) = (img.width as usize).checked_mul(8) else {
            return status::OUT_OF_MEMORY;
        };
        let Some(total_bytes) = stride.checked_mul(img.height as usize) else {
            return status::OUT_OF_MEMORY;
        };
        let mut f16_bytes = Vec::with_capacity(total_bytes);
        for &val in &img.pixels {
            f16_bytes.extend_from_slice(&f32_to_f16_bits(val).to_le_bytes());
        }
        (
            f16_bytes,
            img.width,
            img.height,
            stride,
            pixel_format::RGBA_FLOAT16,
        )
    } else {
        let img = match dds.decode_rgba8_with(sub_id, opts) {
            Ok(i) => i,
            Err(DdsError::UnsupportedFormat) => {
                // Wide/luminance/packed-RGB fallback via f32 path
                let fimg = match dds.decode_rgba_f32_with(sub_id, opts) {
                    Ok(i) => i,
                    Err(e) => return map_dds_err(e),
                };
                let mut u8_px = Vec::with_capacity(fimg.pixels.len());
                for &v in &fimg.pixels {
                    let b = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    u8_px.push(b);
                }
                rusty_dds::ImageRgba8 {
                    width: fimg.width,
                    height: fimg.height,
                    depth: fimg.depth,
                    pixels: u8_px,
                }
            }
            Err(e) => return map_dds_err(e),
        };
        let mut pixels = img.pixels;
        if is_premul {
            unpremultiply_rgba8(&mut pixels);
        }
        let Some(stride) = (img.width as usize).checked_mul(4) else {
            return status::OUT_OF_MEMORY;
        };
        (
            pixels,
            img.width,
            img.height,
            stride,
            pixel_format::RGBA8_UNORM,
        )
    };

    if is_canceled() {
        return status::CANCELED;
    }
    if width == 0 || height == 0 || stride > i32::MAX as usize {
        return status::DECODE_FAILED;
    }

    let data_ptr = pixels.as_mut_ptr();
    let ctx = Box::into_raw(Box::new(pixels)).cast::<c_void>();

    *out_buffer = IGPixelBuffer {
        data: data_ptr,
        width: width as i32,
        height: height as i32,
        stride: stride as i32,
        pixel_format: px_fmt,
        release_context: ctx,
    };

    status::OK
}

/// Releases pixel buffer storage referenced by `release_context`.
///
/// Note: ImageGlass copies `IGPixelBuffer` fields into managed state and passes a stack
/// copy of `IGPixelBuffer` back into this function, so ownership relies strictly on
/// `release_context` rather than buffer pointer identity.
///
/// # Safety
/// `buffer` may be null; if non-null, its `release_context` must either be null or a pointer
/// created by [`decode_static_raster_from_path`] that has not yet been freed.
pub unsafe fn free_pixel_buffer_impl(buffer: *mut IGPixelBuffer) {
    if buffer.is_null() {
        return;
    }
    let ctx = (*buffer).release_context;
    if !ctx.is_null() {
        drop(Box::from_raw(ctx.cast::<Vec<u8>>()));
    }
    (*buffer).data = std::ptr::null_mut();
    (*buffer).release_context = std::ptr::null_mut();
}
