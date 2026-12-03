//! ImageGlass 10 native DDS encoder codec plugin (`ig_rusty_dds`).

pub mod abi;
pub mod config;
pub mod dds_decode;
pub mod dds_encode;
pub mod dialog;
pub mod theme;
pub mod ui_layout;

use std::ffi::c_void;
#[cfg(windows)]
use std::ffi::OsString;
use std::mem::{align_of, offset_of, size_of};
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use abi::{
    log_level, status, IGCodecApi, IGCodecCapability, IGEncodeOptions, IGHostApi, IGHostCoreApi,
    IGImageInfo, IGPixelBuffer, IGPluginApi, IGPluginInfo, IGStatus, IGStringRef,
    IG_PLUGIN_ABI_MAJOR, IG_PLUGIN_ABI_VERSION,
};
use config::EncoderConfig;

macro_rules! utf16_lit {
    ($s:expr) => {{
        const LEN: usize = $s.len();
        const ARR: [u16; LEN] = {
            let bytes = $s.as_bytes();
            let mut out = [0u16; LEN];
            let mut i = 0;
            while i < LEN {
                assert!(bytes[i] < 0x80, "utf16_lit! requires ASCII");
                out[i] = bytes[i] as u16;
                i += 1;
            }
            out
        };
        &ARR
    }};
}

static PLUGIN_ID: &[u16] = utf16_lit!("Plugin_RustyDds");
static PLUGIN_NAME: &[u16] = utf16_lit!("Rusty DDS");
static PLUGIN_VERSION: &[u16] = utf16_lit!("1.1.0");
static CODEC_ID: &[u16] = utf16_lit!("plugin.rusty_dds");
static CODEC_NAME: &[u16] = utf16_lit!("Rusty DDS");
static EXT_DDS: &[u16] = utf16_lit!(".dds");

static DDS_EXTENSIONS: [IGStringRef; 1] = [IGStringRef::from_static_utf16(EXT_DDS)];

// Copy the 40-byte function table by value so host calls stay safe and race-free.
static HOST_CORE: RwLock<Option<IGHostCoreApi>> = RwLock::new(None);
static CAPABILITY: OnceLock<IGCodecCapability> = OnceLock::new();
static CODEC_API: OnceLock<IGCodecApi> = OnceLock::new();
static PLUGIN_API: OnceLock<IGPluginApi> = OnceLock::new();

fn guard<F>(fallback: IGStatus, f: F) -> IGStatus
where
    F: FnOnce() -> IGStatus,
{
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(s) => s,
        Err(_) => fallback,
    }
}

fn current_host_core() -> Option<IGHostCoreApi> {
    HOST_CORE.read().ok().and_then(|g| *g)
}

unsafe fn host_log(level: i32, msg: &str) {
    let Some(core) = current_host_core() else {
        return;
    };
    if let Some(log_fn) = core.log {
        let utf16: Vec<u16> = msg.encode_utf16().collect();
        let sref = IGStringRef {
            data: utf16.as_ptr(),
            length: utf16.len() as i32,
        };
        log_fn(level, sref);
    }
}

unsafe fn host_config_dir() -> Option<PathBuf> {
    const MAX_CONFIG_DIR_UNITS: usize = 32_768;

    let core = current_host_core()?;
    let get_dir = core.get_config_directory?;

    let mut buf = Vec::new();
    buf.try_reserve_exact(512).ok()?;
    buf.resize(512, 0);

    let needed = get_dir(buf.as_mut_ptr(), buf.len() as i32);
    if needed <= 0 || needed as usize > MAX_CONFIG_DIR_UNITS {
        return None;
    }

    let actual_len = if (needed as usize) > buf.len() {
        let cap = needed as usize;
        buf.try_reserve_exact(cap - buf.len()).ok()?;
        buf.resize(cap, 0);
        let written = get_dir(buf.as_mut_ptr(), buf.len() as i32);
        if written <= 0 || (written as usize) > buf.len() {
            return None;
        }
        written as usize
    } else {
        needed as usize
    };

    let end = buf[..actual_len]
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(actual_len);
    if end == 0 {
        return None;
    }

    #[cfg(windows)]
    {
        Some(PathBuf::from(OsString::from_wide(&buf[..end])))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
    }
}

/// Checks whether the host requested cancellation for the opaque token.
///
/// # Safety
/// `cancellation` must match the opaque token passed by the ImageGlass host.
pub unsafe fn is_canceled(core: Option<&IGHostCoreApi>, cancellation: *mut c_void) -> bool {
    if cancellation.is_null() {
        return false;
    }
    let Some(core) = core else {
        return false;
    };
    match core.is_cancellation_requested {
        Some(f) => f(cancellation) != 0,
        None => false,
    }
}

fn init_capability() -> &'static IGCodecCapability {
    CAPABILITY.get_or_init(|| IGCodecCapability {
        struct_size: size_of::<IGCodecCapability>() as i32,
        codec_id: IGStringRef::from_static_utf16(CODEC_ID),
        codec_name: IGStringRef::from_static_utf16(CODEC_NAME),
        metadata_priority: 200,
        decode_priority: 200,
        supports_metadata: 1,
        supports_color_profiles: 0,
        supports_static_raster_decoding: 1,
        supports_animation_decoding: 0,
        decode_extension_count: DDS_EXTENSIONS.len() as i32,
        decode_extensions: DDS_EXTENSIONS.as_ptr(),
        supports_static_raster_encoding: 1,
        supports_multi_frame_encoding: 0,
        encode_priority: 200,
        encode_extension_count: DDS_EXTENSIONS.len() as i32,
        encode_extensions: DDS_EXTENSIONS.as_ptr(),
    })
}

fn init_codec_api() -> &'static IGCodecApi {
    CODEC_API.get_or_init(|| IGCodecApi {
        struct_size: size_of::<IGCodecApi>() as i32,
        get_capability: Some(codec_get_capability),
        can_handle_extension: Some(codec_can_handle_extension),
        can_handle_signature: Some(codec_can_handle_signature),
        load_metadata: Some(codec_load_metadata),
        decode_static_raster: Some(codec_decode_static_raster),
        free_pixel_buffer: Some(codec_free_pixel_buffer),
        get_animation_info: None,
        free_animation_info: None,
        decode_animation_frame: None,
        encode_static_raster: Some(codec_encode_static_raster),
        begin_encode_multi_frame: None,
        encode_frame: None,
        end_encode_multi_frame: None,
        decode_static_raster_scaled: None,
    })
}

fn init_plugin_api() -> &'static IGPluginApi {
    PLUGIN_API.get_or_init(|| IGPluginApi {
        struct_size: size_of::<IGPluginApi>() as i32,
        abi_version: IG_PLUGIN_ABI_VERSION,
        info: IGPluginInfo {
            plugin_id: IGStringRef::from_static_utf16(PLUGIN_ID),
            name: IGStringRef::from_static_utf16(PLUGIN_NAME),
            version: IGStringRef::from_static_utf16(PLUGIN_VERSION),
            abi_version: IG_PLUGIN_ABI_VERSION,
            codec_count: 1,
        },
        get_codec: Some(plugin_get_codec),
        initialize: Some(plugin_initialize),
        shutdown: Some(plugin_shutdown),
        self_test: None,
    })
}

/// Entry point called by ImageGlass 10 when loading a native codec plugin.
///
/// # Safety
/// `host_api` must be a valid pointer to an `IGHostApi` for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn ig_plugin_get_api(
    host_abi_version: i32,
    host_api: *const IGHostApi,
) -> *const IGPluginApi {
    let res = catch_unwind(AssertUnwindSafe(|| {
        const ABI_1_3_0: i32 = 1_003_000;

        if host_abi_version < 1_000_000
            || host_abi_version / 1_000_000 != IG_PLUGIN_ABI_MAJOR
        {
            return std::ptr::null();
        }
        let min_host_size = (offset_of!(IGHostApi, core) + size_of::<*const c_void>()) as i32;
        if host_api.is_null() || !(host_api as usize).is_multiple_of(align_of::<IGHostApi>()) {
            return std::ptr::null();
        }
        if (*host_api).struct_size < min_host_size
            || (*host_api).abi_version < 1_000_000
            || (*host_api).abi_version / 1_000_000 != IG_PLUGIN_ABI_MAJOR
        {
            return std::ptr::null();
        }
        let core_ptr = (*host_api).core;
        if core_ptr.is_null() || !(core_ptr as usize).is_multiple_of(align_of::<IGHostCoreApi>()) {
            return std::ptr::null();
        }

        let effective_abi = host_abi_version.min((*host_api).abi_version);
        let copied_core = IGHostCoreApi {
            log: std::ptr::addr_of!((*core_ptr).log).read(),
            alloc: std::ptr::addr_of!((*core_ptr).alloc).read(),
            free: std::ptr::addr_of!((*core_ptr).free).read(),
            is_cancellation_requested: std::ptr::addr_of!((*core_ptr).is_cancellation_requested)
                .read(),
            get_config_directory: if effective_abi >= ABI_1_3_0 {
                std::ptr::addr_of!((*core_ptr).get_config_directory).read()
            } else {
                None
            },
        };

        if let Ok(mut guard_core) = HOST_CORE.write() {
            *guard_core = Some(copied_core);
        }
        let _ = init_capability();
        let _ = init_codec_api();
        init_plugin_api() as *const IGPluginApi
    }));

    res.unwrap_or(std::ptr::null())
}

unsafe extern "C" fn plugin_initialize() -> IGStatus {
    guard(status::INTERNAL, || {
        host_log(log_level::INFO, "Rusty DDS encoder plugin initialized.");
        status::OK
    })
}

unsafe extern "C" fn plugin_shutdown() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Ok(mut guard_core) = HOST_CORE.write() {
            *guard_core = None;
        }
    }));
}

unsafe extern "C" fn plugin_get_codec(
    index: i32,
    out_codec_api: *mut *mut IGCodecApi,
) -> IGStatus {
    guard(status::INTERNAL, || {
        if out_codec_api.is_null() {
            return status::INVALID_ARG;
        }
        if index != 0 {
            *out_codec_api = std::ptr::null_mut();
            return status::INVALID_ARG;
        }
        *out_codec_api = (init_codec_api() as *const IGCodecApi).cast_mut();
        status::OK
    })
}

unsafe extern "C" fn codec_get_capability(
    out_capability: *mut *mut IGCodecCapability,
) -> IGStatus {
    guard(status::INTERNAL, || {
        if out_capability.is_null() {
            return status::INVALID_ARG;
        }
        *out_capability = (init_capability() as *const IGCodecCapability).cast_mut();
        status::OK
    })
}

unsafe extern "C" fn codec_can_handle_extension(extension: IGStringRef) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(ext) = extension.to_string_lossy() else {
            return 0;
        };
        i32::from(ext.eq_ignore_ascii_case(".dds"))
    }));
    res.unwrap_or(0)
}

unsafe extern "C" fn codec_can_handle_signature(signature: *const u8, length: i32) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if signature.is_null() || length < 4 {
            return 0;
        }
        let inspect_len = (length as usize).min(4);
        let slice = std::slice::from_raw_parts(signature, inspect_len);
        i32::from(dds_decode::can_handle_dds_signature(slice))
    }));
    res.unwrap_or(0)
}

unsafe extern "C" fn codec_load_metadata(
    file_path: IGStringRef,
    out_image_info: *mut IGImageInfo,
    cancellation: *mut c_void,
) -> IGStatus {
    guard(status::INTERNAL, || {
        let Some(path) = file_path.to_path_buf() else {
            return status::INVALID_ARG;
        };
        let core = current_host_core();
        let cancel_check = || is_canceled(core.as_ref(), cancellation);
        dds_decode::load_metadata_from_path(&path, out_image_info, &cancel_check)
    })
}

unsafe extern "C" fn codec_decode_static_raster(
    file_path: IGStringRef,
    frame_index: i32,
    out_buffer: *mut IGPixelBuffer,
    cancellation: *mut c_void,
) -> IGStatus {
    guard(status::INTERNAL, || {
        let Some(path) = file_path.to_path_buf() else {
            return status::INVALID_ARG;
        };
        let core = current_host_core();
        let cancel_check = || is_canceled(core.as_ref(), cancellation);
        dds_decode::decode_static_raster_from_path(&path, frame_index, out_buffer, &cancel_check)
    })
}

unsafe extern "C" fn codec_free_pixel_buffer(buffer: *mut IGPixelBuffer) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        dds_decode::free_pixel_buffer_impl(buffer);
    }));
}

unsafe extern "C" fn codec_encode_static_raster(
    dest_file_path: IGStringRef,
    source: *const IGPixelBuffer,
    options: *const IGEncodeOptions,
    cancellation: *mut c_void,
) -> IGStatus {
    guard(status::INTERNAL, || {
        let Some(dest_path) = dest_file_path.to_path_buf() else {
            return status::INVALID_ARG;
        };

        let core = current_host_core();
        let cfg_dir = host_config_dir();
        let cfg = EncoderConfig::load_from_host_config_dir(cfg_dir.as_deref());
        let cancel_check = || is_canceled(core.as_ref(), cancellation);

        let st = dds_encode::encode_to_path(
            &dest_path,
            source,
            options,
            cfg,
            cfg_dir.as_deref(),
            &cancel_check,
        );

        if st != status::OK && st != status::UNSUPPORTED && st != status::CANCELED {
            host_log(
                log_level::ERROR,
                &format!(
                    "Rusty DDS encode failed for '{}' with status {st}.",
                    dest_path.display()
                ),
            );
        }

        st
    })
}
