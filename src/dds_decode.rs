//! Native DDS decoding via `rusty_dds` implementing ImageGlass 10's decode & metadata C ABI.

use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use rusty_dds::{
    AlphaMode, D3DFormat, DdsView, DecodeOptions, DxgiFormat, Error as DdsError, SingleChannel,
    SubresourceId,
};

use crate::abi::{pixel_format, status, IGImageInfo, IGPixelBuffer, IGStatus};

const MAX_DECODE_OUTPUT_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB per decoded frame
const MAX_DDS_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB file cap

static LIVE_PIXEL_CONTEXTS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

fn live_context_set() -> &'static Mutex<HashSet<usize>> {
    LIVE_PIXEL_CONTEXTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn register_pixel_context(ctx: usize) {
    if let Ok(mut guard) = live_context_set().lock() {
        guard.insert(ctx);
    }
}

fn unregister_pixel_context(ctx: usize) -> bool {
    live_context_set()
        .lock()
        .is_ok_and(|mut guard| guard.remove(&ctx))
}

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
            DxgiFormat::R32G32B32A32_Float
                | DxgiFormat::R32G32B32_Float
                | DxgiFormat::R16G16B16A16_Float
                | DxgiFormat::R32G32_Float
                | DxgiFormat::R11G11B10_Float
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
    // Only DX10 headers carry authoritative sRGB transfer tags; D3D9 FourCCs DXT1/3/5 are
    // unspecified/linear here so avoid rusty_dds's get_dxgi_format() D3D9->sRGB mapping.
    matches!(
        dds.header10.as_ref().map(|h| h.dxgi_format),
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

fn is_snorm_plain_dds(dds: &DdsView<'_>) -> bool {
    matches!(
        dds.header10.as_ref().map(|h| h.dxgi_format),
        Some(
            DxgiFormat::R16G16B16A16_SNorm
                | DxgiFormat::R16G16_SNorm
                | DxgiFormat::R16_SNorm
                | DxgiFormat::R8G8B8A8_SNorm
                | DxgiFormat::R8G8_SNorm
                | DxgiFormat::R8_SNorm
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
        DdsError::Io(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => status::DECODE_FAILED,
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

fn unpremultiply_rgba_f32(pixels: &mut [f32]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0.0 && a < 1.0 && a.is_finite() {
            px[0] /= a;
            px[1] /= a;
            px[2] /= a;
        }
    }
}

fn force_opaque_rgba8(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
}

fn verify_decodable_or_probe(dds: &DdsView<'_>) -> Result<(), IGStatus> {
    if dds.get_depth() > 1 {
        return Err(status::UNSUPPORTED);
    }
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
                | DxgiFormat::R8G8B8A8_SNorm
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

fn validate_dimensions_and_budget(
    width: u32,
    height: u32,
    bytes_per_px: u64,
) -> Result<(), IGStatus> {
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(status::DECODE_FAILED);
    }
    let Some(pixel_bytes) = (width as u64)
        .checked_mul(height as u64)
        .and_then(|px| px.checked_mul(bytes_per_px))
    else {
        return Err(status::OUT_OF_MEMORY);
    };
    if pixel_bytes > MAX_DECODE_OUTPUT_BYTES || pixel_bytes > isize::MAX as u64 {
        return Err(status::OUT_OF_MEMORY);
    }
    Ok(())
}

fn read_prefix(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut read_total = 0usize;
    while read_total < buf.len() {
        match file.read(&mut buf[read_total..]) {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(read_total)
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

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return status::IO_ERROR,
    };
    let file_size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut header_buf = [0u8; 148];
    let n = match read_prefix(&mut file, &mut header_buf) {
        Ok(n) => n,
        Err(_) => return status::IO_ERROR,
    };
    if is_canceled() {
        return status::CANCELED;
    }

    let dds = match DdsView::parse(&header_buf[..n]) {
        Ok(d) => d,
        Err(e) => return map_dds_err(e),
    };
    if let Err(st) = verify_decodable_or_probe(&dds) {
        return st;
    }

    let width = dds.get_width();
    let height = dds.get_height();
    let hdr = is_hdr_dds(&dds);
    let bpp = if hdr { 8 } else { 4 };
    if let Err(st) = validate_dimensions_and_budget(width, height, bpp) {
        return st;
    }

    let header_len = if dds.header10.is_some() { 148u64 } else { 128u64 };
    if file_size <= header_len {
        return status::DECODE_FAILED;
    }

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
        file_size_bytes: file_size.min(i64::MAX as u64) as i64,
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
    *out_buffer = IGPixelBuffer::default();
    if is_canceled() {
        return status::CANCELED;
    }

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return status::IO_ERROR,
    };
    let file_size = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => return status::IO_ERROR,
    };
    if file_size > MAX_DDS_FILE_BYTES {
        return status::OUT_OF_MEMORY;
    }

    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(file_size as usize).is_err() {
        return status::OUT_OF_MEMORY;
    }
    if file.read_to_end(&mut bytes).is_err() {
        return status::IO_ERROR;
    }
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

    let hdr = is_hdr_dds(&dds);
    let bpp = if hdr { 8 } else { 4 };
    if let Err(st) = validate_dimensions_and_budget(dds.get_width(), dds.get_height(), bpp) {
        return st;
    }

    let sub_id = match slice_id_for_frame(&dds, frame_index) {
        Ok(id) => id,
        Err(st) => return st,
    };

    let opts = DecodeOptions::new().single_channel(SingleChannel::Grey);
    let is_opaque_mode = dds
        .header10
        .as_ref()
        .is_some_and(|h| h.alpha_mode == AlphaMode::Opaque);
    let is_premul = !is_opaque_mode
        && (dds
            .header10
            .as_ref()
            .is_some_and(|h| h.alpha_mode == AlphaMode::PreMultiplied)
            || matches!(dds.get_d3d_format(), Some(D3DFormat::DXT2 | D3DFormat::DXT4)));

    let (mut pixels, width, height, stride, px_fmt) = if hdr {
        let mut img = match dds.decode_rgba_f32_with(sub_id, opts) {
            Ok(i) => i,
            Err(e) => return map_dds_err(e),
        };
        if is_premul {
            unpremultiply_rgba_f32(&mut img.pixels);
        } else if is_opaque_mode {
            for px in img.pixels.as_chunks_mut::<4>().0 {
                px[3] = 1.0;
            }
        }
        let Some(stride) = (img.width as usize).checked_mul(8) else {
            return status::OUT_OF_MEMORY;
        };
        let Some(total_bytes) = stride.checked_mul(img.height as usize) else {
            return status::OUT_OF_MEMORY;
        };
        let mut f16_bytes = Vec::new();
        if f16_bytes.try_reserve_exact(total_bytes).is_err() {
            return status::OUT_OF_MEMORY;
        }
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
                // Wide/luminance/packed-RGB/SNorm fallback via f32 path
                let fimg = match dds.decode_rgba_f32_with(sub_id, opts) {
                    Ok(i) => i,
                    Err(e) => return map_dds_err(e),
                };
                let is_snorm = is_snorm_plain_dds(&dds);
                let mut u8_px = Vec::new();
                if u8_px.try_reserve_exact(fimg.pixels.len()).is_err() {
                    return status::OUT_OF_MEMORY;
                }
                for &v in &fimg.pixels {
                    let norm = if is_snorm { v * 0.5 + 0.5 } else { v };
                    let b = (norm.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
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
        if is_opaque_mode {
            force_opaque_rgba8(&mut pixels);
        } else if is_premul {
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
    if width == 0
        || height == 0
        || width > i32::MAX as u32
        || height > i32::MAX as u32
        || stride > i32::MAX as usize
    {
        return status::DECODE_FAILED;
    }

    let _ = &mut pixels;
    let mut boxed = Box::new(pixels);
    let data_ptr = boxed.as_mut_ptr();
    let ctx = Box::into_raw(boxed).cast::<c_void>();
    register_pixel_context(ctx as usize);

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
/// `release_context` rather than buffer pointer identity. Double-free or unknown pointers are
/// safely ignored via an internal live-context registry.
///
/// # Safety
/// `buffer` may be null.
pub unsafe fn free_pixel_buffer_impl(buffer: *mut IGPixelBuffer) {
    if buffer.is_null() {
        return;
    }
    let ctx = (*buffer).release_context;
    if !ctx.is_null() && unregister_pixel_context(ctx as usize) {
        drop(Box::from_raw(ctx.cast::<Vec<u8>>()));
    }
    (*buffer).data = std::ptr::null_mut();
    (*buffer).release_context = std::ptr::null_mut();
}
