//! Canonical C ABI declarations matching `ImageGlass/SDK` `docs/ig_plugin_abi.h` (ABI 1.3.0).

use std::ffi::c_void;
#[cfg(windows)]
use std::ffi::OsString;
use std::mem::align_of;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

pub const IG_PLUGIN_ABI_VERSION: i32 = 1_003_000;
pub const IG_PLUGIN_ABI_MAJOR: i32 = 1;
pub const IG_PLUGIN_ENTRY_POINT_NAME: &str = "ig_plugin_get_api";

pub type IGStatus = i32;
pub mod status {
    use super::IGStatus;

    pub const OK: IGStatus = 0;
    pub const UNSUPPORTED: IGStatus = 1;
    pub const CANCELED: IGStatus = 2;
    pub const INVALID_ARG: IGStatus = 3;
    pub const DECODE_FAILED: IGStatus = 4;
    pub const OUT_OF_MEMORY: IGStatus = 5;
    pub const INTERNAL: IGStatus = 6;
    pub const NOT_IMPLEMENTED: IGStatus = 7;
    pub const IO_ERROR: IGStatus = 8;
    pub const ENCODE_FAILED: IGStatus = 9;
}

pub type IGPixelFormat = i32;
pub mod pixel_format {
    use super::IGPixelFormat;

    pub const UNKNOWN: IGPixelFormat = 0;
    pub const BGRA8_UNORM: IGPixelFormat = 1;
    pub const RGBA8_UNORM: IGPixelFormat = 2;
    pub const RGBA16_UNORM: IGPixelFormat = 3;
    pub const RGBA_FLOAT16: IGPixelFormat = 4;
}

pub mod log_level {
    pub const TRACE: i32 = 0;
    pub const DEBUG: i32 = 1;
    pub const INFO: i32 = 2;
    pub const WARN: i32 = 3;
    pub const ERROR: i32 = 4;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGStringRef {
    pub data: *const u16,
    pub length: i32,
}

impl Default for IGStringRef {
    fn default() -> Self {
        Self {
            data: std::ptr::null(),
            length: 0,
        }
    }
}

impl IGStringRef {
    const MAX_LEN: i32 = 65_536;

    /// Converts a `'static` UTF-16 slice (encoded via `utf16!` / `&[u16]`) to an `IGStringRef`.
    pub const fn from_static_utf16(slice: &'static [u16]) -> Self {
        Self {
            data: slice.as_ptr(),
            length: slice.len() as i32,
        }
    }

    /// Reads an `IGStringRef` into a UTF-16 vector (handling unaligned pointers, bounding
    /// length, and stripping trailing NUL code units).
    ///
    /// # Safety
    /// Caller must ensure `self.data` points to at least `self.length` readable `u16` code units
    /// for the duration of the call when `self.length > 0`.
    unsafe fn read_utf16_trimmed(self) -> Option<Vec<u16>> {
        if self.data.is_null() || self.length <= 0 || self.length > Self::MAX_LEN {
            return None;
        }
        let len = self.length as usize;
        let mut units = Vec::new();
        units.try_reserve_exact(len).ok()?;

        if (self.data as usize).is_multiple_of(align_of::<u16>()) {
            units.extend_from_slice(std::slice::from_raw_parts(self.data, len));
        } else {
            for idx in 0..len {
                units.push(std::ptr::read_unaligned(self.data.add(idx)));
            }
        }

        while units.last() == Some(&0) {
            units.pop();
        }
        if units.is_empty() {
            return None;
        }
        Some(units)
    }

    /// Reads an `IGStringRef` passed by the host during a call into a Rust `String`.
    ///
    /// # Safety
    /// Caller must ensure `self.data` points to at least `self.length` valid `u16` code units
    /// for the duration of the call when `self.length > 0`.
    pub unsafe fn to_string_lossy(self) -> Option<String> {
        let units = self.read_utf16_trimmed()?;
        Some(String::from_utf16_lossy(&units))
    }

    /// Reads an `IGStringRef` as a filesystem `PathBuf`, rejecting interior NULs and preserving
    /// raw UTF-16 code units on Windows.
    ///
    /// # Safety
    /// Caller must ensure `self.data` points to at least `self.length` readable `u16` code units
    /// for the duration of the call when `self.length > 0`.
    pub unsafe fn to_path_buf(self) -> Option<PathBuf> {
        let units = self.read_utf16_trimmed()?;
        if units.contains(&0) {
            return None;
        }
        #[cfg(windows)]
        {
            Some(PathBuf::from(OsString::from_wide(&units)))
        }
        #[cfg(not(windows))]
        {
            Some(PathBuf::from(String::from_utf16_lossy(&units)))
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGPixelBuffer {
    pub data: *mut u8,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixel_format: i32,
    pub release_context: *mut c_void,
}

impl Default for IGPixelBuffer {
    fn default() -> Self {
        Self {
            data: std::ptr::null_mut(),
            width: 0,
            height: 0,
            stride: 0,
            pixel_format: 0,
            release_context: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGImageInfo {
    pub width: i32,
    pub height: i32,
    pub pixel_format: i32,
    pub has_alpha: i32,
    pub hdr_transfer_fn: i32,
    pub color_space: i32,
    pub orientation: i32,
    pub frame_count: i32,
    pub file_size_bytes: i64,
    pub icc_profile_data: *const u8,
    pub icc_profile_size: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGAnimationFrameInfo {
    pub duration_ms: i32,
    pub has_alpha: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGAnimationInfo {
    pub frame_count: i32,
    pub loop_count: i32,
    pub frames: *mut IGAnimationFrameInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGEncodeOptions {
    pub struct_size: i32,
    pub quality: i32,
    pub lossless: i32,
    pub preserve_alpha: i32,
    pub source_file_path: IGStringRef,
    pub icc_profile_data: *const u8,
    pub icc_profile_size: i32,
}

impl Default for IGEncodeOptions {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as i32,
            quality: 100,
            lossless: 0,
            preserve_alpha: 1,
            source_file_path: IGStringRef::default(),
            icc_profile_data: std::ptr::null(),
            icc_profile_size: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGMultiFrameEncodeInfo {
    pub struct_size: i32,
    pub frame_count: i32,
    pub is_animated: i32,
    pub loop_count: i32,
    pub canvas_width: i32,
    pub canvas_height: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGEncodeFrameInfo {
    pub struct_size: i32,
    pub frame_index: i32,
    pub duration_ms: i32,
    pub has_alpha: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGCodecCapability {
    pub struct_size: i32,
    pub codec_id: IGStringRef,
    pub codec_name: IGStringRef,
    pub metadata_priority: i32,
    pub decode_priority: i32,
    pub supports_metadata: i32,
    pub supports_color_profiles: i32,
    pub supports_static_raster_decoding: i32,
    pub supports_animation_decoding: i32,
    pub decode_extension_count: i32,
    pub decode_extensions: *const IGStringRef,
    pub supports_static_raster_encoding: i32,
    pub supports_multi_frame_encoding: i32,
    pub encode_priority: i32,
    pub encode_extension_count: i32,
    pub encode_extensions: *const IGStringRef,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct IGPluginInfo {
    pub plugin_id: IGStringRef,
    pub name: IGStringRef,
    pub version: IGStringRef,
    pub abi_version: i32,
    pub codec_count: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IGHostCoreApi {
    pub log: Option<unsafe extern "C" fn(level: i32, message: IGStringRef)>,
    pub alloc: Option<unsafe extern "C" fn(size_in_bytes: usize) -> *mut c_void>,
    pub free: Option<unsafe extern "C" fn(ptr: *mut c_void)>,
    pub is_cancellation_requested: Option<unsafe extern "C" fn(cancellation: *mut c_void) -> i32>,
    pub get_config_directory:
        Option<unsafe extern "C" fn(buffer: *mut u16, buffer_length_in_code_units: i32) -> i32>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IGHostApi {
    pub struct_size: i32,
    pub abi_version: i32,
    pub core: *const IGHostCoreApi,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IGCodecApi {
    pub struct_size: i32,
    pub get_capability:
        Option<unsafe extern "C" fn(out_capability: *mut *mut IGCodecCapability) -> IGStatus>,
    pub can_handle_extension: Option<unsafe extern "C" fn(extension: IGStringRef) -> i32>,
    pub can_handle_signature:
        Option<unsafe extern "C" fn(signature: *const u8, length: i32) -> i32>,
    pub load_metadata: Option<
        unsafe extern "C" fn(
            file_path: IGStringRef,
            out_image_info: *mut IGImageInfo,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub decode_static_raster: Option<
        unsafe extern "C" fn(
            file_path: IGStringRef,
            frame_index: i32,
            out_buffer: *mut IGPixelBuffer,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub free_pixel_buffer: Option<unsafe extern "C" fn(buffer: *mut IGPixelBuffer)>,
    pub get_animation_info: Option<
        unsafe extern "C" fn(
            file_path: IGStringRef,
            out_info: *mut IGAnimationInfo,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub free_animation_info: Option<unsafe extern "C" fn(info: *mut IGAnimationInfo)>,
    pub decode_animation_frame: Option<
        unsafe extern "C" fn(
            file_path: IGStringRef,
            frame_index: i32,
            out_buffer: *mut IGPixelBuffer,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub encode_static_raster: Option<
        unsafe extern "C" fn(
            dest_file_path: IGStringRef,
            source: *const IGPixelBuffer,
            options: *const IGEncodeOptions,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub begin_encode_multi_frame: Option<
        unsafe extern "C" fn(
            dest_file_path: IGStringRef,
            info: *const IGMultiFrameEncodeInfo,
            options: *const IGEncodeOptions,
            out_session: *mut *mut c_void,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub encode_frame: Option<
        unsafe extern "C" fn(
            session: *mut c_void,
            frame: *const IGPixelBuffer,
            frame_info: *const IGEncodeFrameInfo,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub end_encode_multi_frame: Option<
        unsafe extern "C" fn(
            session: *mut c_void,
            commit: i32,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
    pub decode_static_raster_scaled: Option<
        unsafe extern "C" fn(
            file_path: IGStringRef,
            frame_index: i32,
            max_width: i32,
            max_height: i32,
            out_buffer: *mut IGPixelBuffer,
            cancellation: *mut c_void,
        ) -> IGStatus,
    >,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IGPluginApi {
    pub struct_size: i32,
    pub abi_version: i32,
    pub info: IGPluginInfo,
    pub get_codec:
        Option<unsafe extern "C" fn(index: i32, out_codec_api: *mut *mut IGCodecApi) -> IGStatus>,
    pub initialize: Option<unsafe extern "C" fn() -> IGStatus>,
    pub shutdown: Option<unsafe extern "C" fn()>,
    pub self_test: Option<unsafe extern "C" fn() -> IGStatus>,
}

unsafe impl Sync for IGStringRef {}
unsafe impl Send for IGStringRef {}
unsafe impl Sync for IGCodecCapability {}
unsafe impl Send for IGCodecCapability {}
unsafe impl Sync for IGPluginInfo {}
unsafe impl Send for IGPluginInfo {}
unsafe impl Sync for IGCodecApi {}
unsafe impl Send for IGCodecApi {}
unsafe impl Sync for IGPluginApi {}
unsafe impl Send for IGPluginApi {}
unsafe impl Sync for IGHostCoreApi {}
unsafe impl Send for IGHostCoreApi {}
unsafe impl Sync for IGHostApi {}
unsafe impl Send for IGHostApi {}
