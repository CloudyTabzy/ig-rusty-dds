use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicBool, Ordering};

use ig_rusty_dds::abi::*;
use ig_rusty_dds::config::*;
use ig_rusty_dds::dds_decode::*;
use ig_rusty_dds::dds_encode::*;
use ig_rusty_dds::dialog::*;
use ig_rusty_dds::theme::*;
use ig_rusty_dds::ui_layout::*;
use ig_rusty_dds::ig_plugin_get_api;
use rusty_dds::{AlphaMode, D3DFormat, Dds, DxgiFormat, SubresourceId};

fn to_utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn make_str_ref(buf: &[u16]) -> IGStringRef {
    IGStringRef {
        data: buf.as_ptr(),
        length: buf.len() as i32,
    }
}

fn ig_str_to_string(s: IGStringRef) -> String {
    assert!(!s.data.is_null());
    assert!(s.length >= 0);
    let slice = unsafe { std::slice::from_raw_parts(s.data, s.length as usize) };
    String::from_utf16_lossy(slice)
}

unsafe extern "C" fn stub_log(_level: i32, _msg: IGStringRef) {}
unsafe extern "C" fn stub_alloc(size: usize) -> *mut c_void {
    let layout = std::alloc::Layout::from_size_align(size.max(1), 8).unwrap();
    std::alloc::alloc(layout).cast()
}
unsafe extern "C" fn stub_free(_ptr: *mut c_void) {}
unsafe extern "C" fn stub_is_canceled(token: *mut c_void) -> i32 {
    if token.is_null() {
        return 0;
    }
    let flag = &*(token as *const AtomicBool);
    i32::from(flag.load(Ordering::Relaxed))
}
static TEST_CFG_DIR_UTF16: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();

fn ensure_headless_test_config_dir() -> &'static [u16] {
    TEST_CFG_DIR_UTF16.get_or_init(|| {
        let root = std::env::temp_dir().join("ig_rusty_dds_headless_host_cfg");
        let plugin_dir = root.join("_plugins").join("Plugin_RustyDds");
        let _ = std::fs::create_dir_all(&plugin_dir);
        let _ = std::fs::write(plugin_dir.join("dds_encoder.ini"), "show_dialog = false\n");
        root.to_string_lossy().encode_utf16().collect()
    })
}

unsafe extern "C" fn stub_get_config_dir(buf: *mut u16, len: i32) -> i32 {
    let utf16 = ensure_headless_test_config_dir();
    let needed = utf16.len() as i32;
    if !buf.is_null() && len >= needed {
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), buf, utf16.len());
    }
    needed
}

static TEST_HOST_CORE: IGHostCoreApi = IGHostCoreApi {
    log: Some(stub_log),
    alloc: Some(stub_alloc),
    free: Some(stub_free),
    is_cancellation_requested: Some(stub_is_canceled),
    get_config_directory: Some(stub_get_config_dir),
};

static TEST_HOST_API: IGHostApi = IGHostApi {
    struct_size: size_of::<IGHostApi>() as i32,
    abi_version: IG_PLUGIN_ABI_VERSION,
    core: &TEST_HOST_CORE,
};

fn test_host_api() -> *const IGHostApi {
    &TEST_HOST_API
}

#[test]
fn abi_struct_layouts_match_64bit_c_header() {
    assert_eq!(size_of::<IGStringRef>(), 16);
    assert_eq!(size_of::<IGPixelBuffer>(), 32);
    assert_eq!(size_of::<IGImageInfo>(), 56);
    assert_eq!(size_of::<IGAnimationFrameInfo>(), 8);
    assert_eq!(size_of::<IGAnimationInfo>(), 16);
    assert_eq!(size_of::<IGEncodeOptions>(), 48);
    assert_eq!(size_of::<IGMultiFrameEncodeInfo>(), 24);
    assert_eq!(size_of::<IGEncodeFrameInfo>(), 16);
    assert_eq!(size_of::<IGCodecCapability>(), 104);
    assert_eq!(size_of::<IGPluginInfo>(), 56);
    assert_eq!(size_of::<IGHostCoreApi>(), 40);
    assert_eq!(size_of::<IGHostApi>(), 16);
    assert_eq!(size_of::<IGCodecApi>(), 120);
    assert_eq!(size_of::<IGPluginApi>(), 96);

    assert_eq!(offset_of!(IGCodecCapability, struct_size), 0);
    assert_eq!(offset_of!(IGCodecCapability, codec_id), 8);
    assert_eq!(offset_of!(IGCodecCapability, encode_extensions), 96);
    assert_eq!(offset_of!(IGEncodeOptions, quality), 4);
    assert_eq!(offset_of!(IGEncodeOptions, source_file_path), 16);
    assert_eq!(offset_of!(IGCodecApi, encode_static_raster), 80);
    assert_eq!(offset_of!(IGCodecApi, decode_static_raster_scaled), 112);
}

#[test]
fn entry_point_rejects_bad_major_abi_or_null_host() {
    let host = test_host_api();

    unsafe {
        assert!(ig_plugin_get_api(2_000_000, host).is_null());
        assert!(ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, std::ptr::null()).is_null());
    }
}

#[test]
fn entry_point_advertises_dds_encode_only_codec() {
    let host = test_host_api();

    unsafe {
        let plugin_api = ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, host);
        assert!(!plugin_api.is_null());
        let plugin = &*plugin_api;
        assert_eq!(plugin.struct_size, size_of::<IGPluginApi>() as i32);
        assert_eq!(plugin.abi_version, IG_PLUGIN_ABI_VERSION);
        assert_eq!(ig_str_to_string(plugin.info.plugin_id), "Plugin_RustyDds");
        assert_eq!(plugin.info.codec_count, 1);

        let get_codec = plugin.get_codec.expect("GetCodec must be wired");
        let mut codec_ptr: *mut IGCodecApi = std::ptr::null_mut();
        assert_eq!(get_codec(0, &mut codec_ptr), status::OK);
        assert!(!codec_ptr.is_null());
        let mut bad_ptr: *mut IGCodecApi = codec_ptr;
        assert_eq!(get_codec(1, &mut bad_ptr), status::INVALID_ARG);
        assert!(bad_ptr.is_null());

        let codec = &*codec_ptr;
        assert_eq!(codec.struct_size, size_of::<IGCodecApi>() as i32);

        let get_cap = codec.get_capability.expect("GetCapability must be wired");
        let mut cap_ptr: *mut IGCodecCapability = std::ptr::null_mut();
        assert_eq!(get_cap(&mut cap_ptr), status::OK);
        assert!(!cap_ptr.is_null());

        let cap = &*cap_ptr;
        assert_eq!(cap.struct_size, size_of::<IGCodecCapability>() as i32);
        assert_eq!(cap.supports_metadata, 1);
        assert_eq!(cap.supports_static_raster_decoding, 1);
        assert_eq!(cap.supports_animation_decoding, 0);
        assert_eq!(cap.decode_extension_count, 1);
        let dec_exts = std::slice::from_raw_parts(cap.decode_extensions, 1);
        assert_eq!(ig_str_to_string(dec_exts[0]), ".dds");
        assert_eq!(cap.supports_static_raster_encoding, 1);
        assert_eq!(cap.supports_multi_frame_encoding, 0);
        assert_eq!(cap.encode_extension_count, 1);
        let exts = std::slice::from_raw_parts(cap.encode_extensions, 1);
        assert_eq!(ig_str_to_string(exts[0]), ".dds");

        let can_sig = codec.can_handle_signature.expect("CanHandleSignature required");
        assert_eq!(
            can_sig([b'D', b'D', b'S', b' ', 0x7c, 0x00, 0x00, 0x00].as_ptr(), 8),
            1
        );
        assert_eq!(can_sig(b"\x89PNG".as_ptr(), 4), 0);
        assert_eq!(can_sig(b"DDS".as_ptr(), 3), 0);
        assert_eq!(can_sig(std::ptr::null(), 4), 0);

        let can_ext = codec.can_handle_extension.expect("CanHandleExtension required");
        let dds_lower = to_utf16(".dds");
        let dds_upper = to_utf16(".DDS");
        let png_ext = to_utf16(".png");
        assert_eq!(can_ext(make_str_ref(&dds_lower)), 1);
        assert_eq!(can_ext(make_str_ref(&dds_upper)), 1);
        assert_eq!(can_ext(make_str_ref(&png_ext)), 0);
    }
}

#[test]
fn bgra_to_rgba_swizzles_strided_rows_and_detects_alpha() {
    // 2x2 image with stride 12 (4 padding bytes per row):
    // Row 0: (B=10, G=20, R=30, A=255), (B=40, G=50, R=60, A=255), [pad x4]
    // Row 1: (B=1, G=2, R=3, A=128), (B=7, G=8, R=9, A=255), [pad x4]
    let bgra = vec![
        10, 20, 30, 255, 40, 50, 60, 255, 0xAA, 0xBB, 0xCC, 0xDD, // row 0
        1, 2, 3, 128, 7, 8, 9, 255, 0xEE, 0xFF, 0x11, 0x22, // row 1
    ];

    let (rgba, has_alpha) = bgra_to_rgba_packed_and_has_alpha(&bgra, 2, 2, 12).unwrap();
    assert!(has_alpha);
    assert_eq!(
        rgba,
        vec![
            30, 20, 10, 255, 60, 50, 40, 255, // row 0
            3, 2, 1, 128, 9, 8, 7, 255, // row 1
        ]
    );

    let opaque_bgra = vec![
        10, 20, 30, 255, 40, 50, 60, 255, // row 0
        1, 2, 3, 255, 7, 8, 9, 255, // row 1
    ];
    let (_, opaque_alpha) = bgra_to_rgba_packed_and_has_alpha(&opaque_bgra, 2, 2, 8).unwrap();
    assert!(!opaque_alpha);
}

#[test]
fn encode_opaque_png_source_produces_legacy_d3d9_dxt1_with_full_mipmaps() {
    let w = 16u32;
    let h = 16u32;
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            bgra.extend_from_slice(&[(x * 15) as u8, (y * 15) as u8, 200, 255]);
        }
    }

    let dds_bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: w,
            height: h,
            stride: (w * 4) as usize,
            preserve_alpha: true, // even if PreserveAlpha=1, all pixels have alpha=255
            host_quality: 100,
            source_meta: None,
            config: EncoderConfig::default(),
        },
        &|| false,
    )
    .expect("encode should succeed");

    let dds = Dds::read(&mut dds_bytes.as_slice()).expect("valid DDS");
    assert!(dds.header10.is_none(), "expected legacy D3D9 header without DX10");
    assert_eq!(dds.get_d3d_format(), Some(D3DFormat::DXT1));
    assert_eq!(dds.get_width(), w);
    assert_eq!(dds.get_height(), h);
    assert_eq!(dds.get_num_mipmap_levels(), 5); // 16, 8, 4, 2, 1

    let decoded = dds.decode_rgba8(SubresourceId::default()).expect("decode roundtrip");
    assert_eq!(decoded.width, w);
    assert_eq!(decoded.height, h);
    // Check average red dominance didn't get swapped to blue
    let avg_r: u32 = decoded
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[0] as u32)
        .sum::<u32>()
        / (w * h);
    let avg_b: u32 = decoded
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[2] as u32)
        .sum::<u32>()
        / (w * h);
    assert!(avg_r > avg_b + 50, "channels look swapped: avg_r={avg_r}, avg_b={avg_b}");
}

#[test]
fn encode_transparent_image_produces_legacy_d3d9_dxt5_with_full_mipmaps() {
    let w = 8u32;
    let h = 8u32;
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let alpha = if (x + y) % 2 == 0 { 255 } else { 64 };
            bgra.extend_from_slice(&[20, 220, 40, alpha]);
        }
    }

    let dds_bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: w,
            height: h,
            stride: (w * 4) as usize,
            preserve_alpha: true,
            host_quality: 100,
            source_meta: None,
            config: EncoderConfig::default(),
        },
        &|| false,
    )
    .expect("encode should succeed");

    let dds = Dds::read(&mut dds_bytes.as_slice()).expect("valid DDS");
    assert!(dds.header10.is_none());
    assert_eq!(dds.get_d3d_format(), Some(D3DFormat::DXT5));
    assert_eq!(dds.get_num_mipmap_levels(), 4); // 8, 4, 2, 1

    let decoded = dds.decode_rgba8(SubresourceId::default()).expect("decode roundtrip");
    assert!(decoded.pixels.as_chunks::<4>().0.iter().any(|p| p[3] < 128));
}

#[test]
fn encode_handles_npot_and_tiny_dimensions() {
    for (w, h) in [(1u32, 1u32), (3, 3), (13, 7)] {
        let bgra = vec![255u8; (w * h * 4) as usize];
        let dds_bytes = encode_bgra8_to_dds_bytes(
            &EncodeInput {
                bgra: &bgra,
                width: w,
                height: h,
                stride: (w * 4) as usize,
                preserve_alpha: false,
                host_quality: 100,
                source_meta: None,
                config: EncoderConfig::default(),
            },
            &|| false,
        )
        .expect("tiny/NPOT encode must succeed");
        let dds = Dds::read(&mut dds_bytes.as_slice()).expect("valid DDS");
        assert_eq!(dds.get_d3d_format(), Some(D3DFormat::DXT1));
        assert_eq!(dds.get_width(), w);
        assert_eq!(dds.get_height(), h);
    }
}

#[test]
fn d3d9_fixtures_preserve_format_and_mipmap_presence() {
    let cases = [
        ("dxt1_mip.dds", FormatSetting::Dxt1, MipmapSetting::Full, D3DFormat::DXT1, true),
        ("dxt5_mip.dds", FormatSetting::Dxt5, MipmapSetting::Full, D3DFormat::DXT5, true),
        ("dxt3_mip.dds", FormatSetting::Dxt3, MipmapSetting::Full, D3DFormat::DXT3, true),
        ("dxt1_nomip.dds", FormatSetting::Dxt1, MipmapSetting::None, D3DFormat::DXT1, false),
    ];
    let tmp = std::env::temp_dir().join("ig_rusty_dds_d3d9_roundtrip");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let rgba_16x16 = [40u8, 120, 200, 180].repeat(16 * 16);

    for (name, fmt, mips, expected_fmt, expected_mips) in cases {
        let plan = resolve_encode_plan(
            16,
            16,
            true,
            100,
            fmt != FormatSetting::Dxt1,
            None,
            EncoderConfig {
                format: fmt,
                container: ContainerSetting::D3d9,
                mipmaps: mips,
                ..EncoderConfig::default()
            },
        );
        let (_dds, orig_bytes) = encode_rgba_with_plan(&rgba_16x16, 16, 16, plan, &|| false).unwrap();
        let path = tmp.join(name);
        std::fs::write(&path, &orig_bytes).unwrap();

        let meta = inspect_source_dds(&path).expect("should inspect D3D9 header");
        assert_eq!(meta.container, ContainerKind::D3d9);
        assert_eq!(meta.has_mipmaps, expected_mips);

        let orig_dds = Dds::read(&mut orig_bytes.as_slice()).unwrap();
        let rgba = orig_dds.decode_rgba8(SubresourceId::default()).unwrap();
        let mut bgra = Vec::with_capacity(rgba.pixels.len());
        for px in rgba.pixels.as_chunks::<4>().0 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }

        let reencoded = encode_bgra8_to_dds_bytes(
            &EncodeInput {
                bgra: &bgra,
                width: rgba.width,
                height: rgba.height,
                stride: (rgba.width * 4) as usize,
                preserve_alpha: true,
                host_quality: 100,
                source_meta: Some(meta),
                config: EncoderConfig::default(),
            },
            &|| false,
        )
        .expect("re-encode D3D9 fixture");

        let out_dds = Dds::read(&mut reencoded.as_slice()).unwrap();
        assert!(out_dds.header10.is_none());
        assert_eq!(out_dds.get_d3d_format(), Some(expected_fmt));
        if expected_mips {
            assert!(out_dds.get_num_mipmap_levels() > 1);
        } else {
            assert_eq!(out_dds.get_num_mipmap_levels(), 1);
        }
        let roundtrip = out_dds.decode_rgba8(SubresourceId::default()).unwrap();
        assert_eq!(roundtrip.width, rgba.width);
        assert_eq!(roundtrip.height, rgba.height);
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn config_parser_handles_overrides_and_bc7_dx10() {
    let cfg = EncoderConfig::parse(
        "
        # comment
        format = bc7
        mipmaps = none
        quality = fast
        ",
    );
    assert_eq!(cfg.format, FormatSetting::Bc7);
    assert_eq!(cfg.mipmaps, MipmapSetting::None);
    assert_eq!(cfg.quality, QualitySetting::Fast);

    let bgra = vec![255u8; 8 * 8 * 4];
    let bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: 8,
            height: 8,
            stride: 32,
            preserve_alpha: false,
            host_quality: 100,
            source_meta: None,
            config: cfg,
        },
        &|| false,
    )
    .expect("BC7 encode");
    let dds = Dds::read(&mut bytes.as_slice()).unwrap();
    assert_eq!(dds.get_dxgi_format(), Some(DxgiFormat::BC7_UNorm));
    assert_eq!(dds.get_num_mipmap_levels(), 1);
}

#[test]
fn load_from_host_config_dir_reads_plugin_ini() {
    let temp_root = std::env::temp_dir().join("ig_rusty_dds_cfg_test");
    let plugin_cfg_dir = temp_root.join("_plugins").join("Plugin_RustyDds");
    let _ = std::fs::remove_dir_all(&temp_root);
    std::fs::create_dir_all(&plugin_cfg_dir).unwrap();
    std::fs::write(
        plugin_cfg_dir.join("dds_encoder.ini"),
        "format = dxt3\nmipmaps = none\n",
    )
    .unwrap();

    let cfg = EncoderConfig::load_from_host_config_dir(Some(&temp_root));
    assert_eq!(cfg.format, FormatSetting::Dxt3);
    assert_eq!(cfg.mipmaps, MipmapSetting::None);
    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn c_abi_encode_static_raster_writes_file_and_validates_inputs() {
    let host = test_host_api();

    unsafe {
        let plugin_api = ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, host);
        assert!(!plugin_api.is_null());
        let plugin = &*plugin_api;
        let mut codec_ptr: *mut IGCodecApi = std::ptr::null_mut();
        assert_eq!((plugin.get_codec.unwrap())(0, &mut codec_ptr), status::OK);
        let encode = (*codec_ptr).encode_static_raster.expect("EncodeStaticRaster");

        let temp_dir = std::env::temp_dir();
        let out_path = temp_dir.join("ig_rusty_dds_test_out.dds");
        let _ = std::fs::remove_file(&out_path);
        let out_utf16 = to_utf16(out_path.to_str().unwrap());

        let mut pixels = vec![255u8; 8 * 8 * 4];
        let mut buf = IGPixelBuffer {
            data: pixels.as_mut_ptr(),
            width: 8,
            height: 8,
            stride: 32,
            pixel_format: pixel_format::RGBA16_UNORM,
            release_context: std::ptr::dangling_mut::<c_void>(),
        };
        let opts = IGEncodeOptions::default();

        // High-precision format returns Unsupported so host retries with Bgra8Unorm
        assert_eq!(
            encode(make_str_ref(&out_utf16), &buf, &opts, std::ptr::null_mut()),
            status::UNSUPPORTED
        );

        // Null pixel buffer returns InvalidArg
        assert_eq!(
            encode(make_str_ref(&out_utf16), std::ptr::null(), &opts, std::ptr::null_mut()),
            status::INVALID_ARG
        );

        // Canceled token returns Canceled and writes no file
        buf.pixel_format = pixel_format::BGRA8_UNORM;
        let canceled = AtomicBool::new(true);
        assert_eq!(
            encode(
                make_str_ref(&out_utf16),
                &buf,
                &opts,
                (&canceled as *const AtomicBool).cast_mut().cast(),
            ),
            status::CANCELED
        );
        assert!(!out_path.exists());

        // Normal opaque BGRA8 encode writes valid DXT1 DDS and closes handle
        canceled.store(false, Ordering::Relaxed);
        assert_eq!(
            encode(make_str_ref(&out_utf16), &buf, &opts, std::ptr::null_mut()),
            status::OK
        );
        assert!(out_path.exists());
        let written = std::fs::read(&out_path).unwrap();
        let dds = Dds::read(&mut written.as_slice()).unwrap();
        assert_eq!(dds.get_d3d_format(), Some(D3DFormat::DXT1));
        std::fs::remove_file(&out_path).unwrap();

        // Semi-transparent BGRA8 encode writes valid DXT5 DDS
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 128;
        }
        assert_eq!(
            encode(make_str_ref(&out_utf16), &buf, &opts, std::ptr::null_mut()),
            status::OK
        );
        let written_alpha = std::fs::read(&out_path).unwrap();
        let dds_alpha = Dds::read(&mut written_alpha.as_slice()).unwrap();
        assert_eq!(dds_alpha.get_d3d_format(), Some(D3DFormat::DXT5));
        std::fs::remove_file(&out_path).unwrap();

        // PreserveAlpha=0 forces DXT1 even when pixels have alpha < 255
        let no_alpha_opts = IGEncodeOptions {
            preserve_alpha: 0,
            ..Default::default()
        };
        assert_eq!(
            encode(
                make_str_ref(&out_utf16),
                &buf,
                &no_alpha_opts,
                std::ptr::null_mut()
            ),
            status::OK
        );
        let written_opaque = std::fs::read(&out_path).unwrap();
        let dds_opaque = Dds::read(&mut written_opaque.as_slice()).unwrap();
        assert_eq!(dds_opaque.get_d3d_format(), Some(D3DFormat::DXT1));
        std::fs::remove_file(&out_path).unwrap();

        // SourceFilePath pointing to no-mip D3D9 DXT1 preserves no-mipmap DXT1 over C ABI
        let synth_src = temp_dir.join("ig_rusty_dds_nomip_src.dds");
        let nomip_plan = resolve_encode_plan(
            8,
            8,
            false,
            100,
            false,
            None,
            EncoderConfig {
                format: FormatSetting::Dxt1,
                container: ContainerSetting::D3d9,
                mipmaps: MipmapSetting::None,
                ..EncoderConfig::default()
            },
        );
        let (_, synth_bytes) = encode_rgba_with_plan(&vec![255u8; 8 * 8 * 4], 8, 8, nomip_plan, &|| false).unwrap();
        std::fs::write(&synth_src, &synth_bytes).unwrap();
        let src_dds_path = to_utf16(synth_src.to_str().unwrap());
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let src_opts = IGEncodeOptions {
            source_file_path: make_str_ref(&src_dds_path),
            ..Default::default()
        };
        assert_eq!(
            encode(make_str_ref(&out_utf16), &buf, &src_opts, std::ptr::null_mut()),
            status::OK
        );
        let written_src = std::fs::read(&out_path).unwrap();
        let dds_src = Dds::read(&mut written_src.as_slice()).unwrap();
        assert_eq!(dds_src.get_d3d_format(), Some(D3DFormat::DXT1));
        assert_eq!(dds_src.get_num_mipmap_levels(), 1);
        std::fs::remove_file(&out_path).unwrap();
        let _ = std::fs::remove_file(&synth_src);
    }
}

#[test]
fn config_parses_show_dialog_and_roundtrips_save_to_host_dir() {
    let default_cfg = EncoderConfig::default();
    assert!(default_cfg.show_dialog);

    let parsed = EncoderConfig::parse(
        "format = bc7\ncontainer = dx10\nmipmaps = none\nquality = fast\nshow_dialog = false\n",
    );
    assert!(!parsed.show_dialog);

    let temp_root = std::env::temp_dir().join("ig_rusty_dds_save_cfg_test");
    let _ = std::fs::remove_dir_all(&temp_root);
    parsed
        .save_to_host_config_dir(Some(&temp_root))
        .expect("save_to_host_config_dir must write ini");

    let reloaded = EncoderConfig::load_from_host_config_dir(Some(&temp_root));
    assert_eq!(reloaded, parsed);
    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn theme_matches_imageglass_kobe_dark_and_light_palettes() {
    let dark = build_palette(true, Some(0xFFD4_7800), 10);
    assert!(dark.is_dark);
    assert_eq!(dark.window_bg, RgbColor::new(0x15, 0x1B, 0x1F));
    assert_eq!(dark.card_bg, RgbColor::new(0x1E, 0x24, 0x29));
    assert_eq!(dark.text_primary, RgbColor::new(0xDE, 0xDE, 0xDE));
    assert_eq!(dark.checkerboard_size, 10);
    // Light accent has dark text for WCAG legibility
    let bright_accent = RgbColor::new(0x60, 0xCD, 0xFF);
    assert_eq!(contrast_text_for(bright_accent), RgbColor::new(0, 0, 0));

    let light = build_palette(false, Some(0xFFD4_7800), 12);
    assert!(!light.is_dark);
    assert_eq!(light.window_bg, RgbColor::new(0xFF, 0xFF, 0xFF));
    assert_eq!(light.card_bg, RgbColor::new(0xF5, 0xF6, 0xF7));
    assert_eq!(light.accent, RgbColor::new(0x00, 0x78, 0xD4));
    assert_eq!(contrast_text_for(light.accent), RgbColor::new(255, 255, 255));
    assert_eq!(light.checkerboard_size, 12);

    assert_eq!(
        parse_checkerboard_size_from_igconfig(r#"{ "CheckerboardSize": 14, "DarkTheme": "Kobe" }"#),
        Some(14)
    );
}

#[test]
fn encode_with_plan_and_decode_mip_rgba8_exposes_all_mip_levels() {
    let w = 16u32;
    let h = 8u32;
    let rgba = vec![200u8; (w * h * 4) as usize];
    let plan = resolve_encode_plan(
        w,
        h,
        false,
        100,
        false,
        None,
        EncoderConfig::default(),
    );
    assert_eq!(plan.mipmap_levels, 5); // 16x8 -> 8x4 -> 4x2 -> 2x1 -> 1x1

    let (dds, bytes) =
        encode_rgba_with_plan(&rgba, w, h, plan, &|| false).expect("encode_rgba_with_plan");
    assert!(!bytes.is_empty());

    let (m0, m0_w, m0_h) = decode_mip_rgba8(&dds, 0).expect("mip 0");
    assert_eq!((m0_w, m0_h), (16, 8));
    assert_eq!(m0.len(), 16 * 8 * 4);

    let (m1, m1_w, m1_h) = decode_mip_rgba8(&dds, 1).expect("mip 1");
    assert_eq!((m1_w, m1_h), (8, 4));
    assert_eq!(m1.len(), 8 * 4 * 4);

    let (_m4, m4_w, m4_h) = decode_mip_rgba8(&dds, 4).expect("mip 4");
    assert_eq!((m4_w, m4_h), (1, 1));
    assert!(decode_mip_rgba8(&dds, 5).is_none());
}

#[test]
fn ui_layout_computes_non_overlapping_controls_and_hits_accurately() {
    let layout = DialogLayout::compute(920, 620, 96);
    assert!(layout.left_pane.w > 250);
    assert!(layout.right_pane.w > 400);
    assert!(layout.footer.h >= 52);
    assert!(layout.preview_canvas.w > 300 && layout.preview_canvas.h > 300);

    // Clicking inside SaveBtn hits SaveBtn, FormatBox hits FormatDropdown
    let save_cx = layout.save_btn.x + layout.save_btn.w / 2;
    let save_cy = layout.save_btn.y + layout.save_btn.h / 2;
    assert_eq!(layout.hit_test(save_cx, save_cy, true), Some(ControlId::SaveBtn));

    let fmt_cx = layout.format_box.x + layout.format_box.w / 2;
    let fmt_cy = layout.format_box.y + layout.format_box.h / 2;
    assert_eq!(
        layout.hit_test(fmt_cx, fmt_cy, true),
        Some(ControlId::FormatDropdown)
    );

    // When container is disabled (e.g. BC7 selected), container dropdown does not hit
    let cont_cx = layout.container_box.x + layout.container_box.w / 2;
    let cont_cy = layout.container_box.y + layout.container_box.h / 2;
    assert_eq!(
        layout.hit_test(cont_cx, cont_cy, true),
        Some(ControlId::ContainerDropdown)
    );
    assert_eq!(layout.hit_test(cont_cx, cont_cy, false), None);

    // HiDPI scaling increases button dimensions proportionally
    let hi = DialogLayout::compute(1380, 930, 144);
    assert!(hi.save_btn.h > layout.save_btn.h);
}

#[test]
fn blend_preview_canvas_renders_alpha_over_checkerboard() {
    let pal = build_palette(true, None, 4);
    let canvas_w = 40usize;
    let canvas_h = 40usize;
    let mut fb = vec![0u32; canvas_w * canvas_h];
    // Transparent red pixel (R=255, G=0, B=0, A=0) -> reveals checkerboard colors
    let mip = [255u8, 0, 0, 0].repeat(4 * 4);
    let rect = Rect::new(4, 4, 32, 32);

    blend_preview_canvas(
        &mut fb,
        canvas_w,
        canvas_h,
        rect,
        Some((&mip, 4, 4)),
        &pal,
        true,
        PreviewZoom::Fit,
        (0, 0),
        PreviewChannelView::Rgba,
        false,
    );

    let p0 = fb[6 * canvas_w + 6];
    let p1 = fb[6 * canvas_w + 10];
    assert_ne!(p0, p1, "checkerboard cells must alternate under transparent alpha");
    assert_eq!(p0, pal.checker1.to_bgra_u32());
    assert_eq!(p1, pal.checker2.to_bgra_u32());
}

#[test]
fn ui_layout_hit_tests_remaining_controls_actual_zoom_and_summary() {
    let layout = DialogLayout::compute(920, 620, 96);
    let controls = [
        (ControlId::MipmapsDropdown, layout.mipmaps_box),
        (ControlId::QualityDropdown, layout.quality_box),
        (ControlId::PrevMipBtn, layout.prev_mip_btn),
        (ControlId::NextMipBtn, layout.next_mip_btn),
        (ControlId::CheckerboardBtn, layout.checkerboard_btn),
        (ControlId::ZoomToggleBtn, layout.zoom_btn),
        (ControlId::RememberSkipCheck, layout.remember_check),
        (ControlId::ResetAutoBtn, layout.reset_btn),
        (ControlId::CancelBtn, layout.cancel_btn),
    ];
    for (expected_id, rect) in controls {
        let cx = rect.x + rect.w / 2;
        let cy = rect.y + rect.h / 2;
        assert_eq!(layout.hit_test(cx, cy, true), Some(expected_id));
    }

    let plan = resolve_encode_plan(
        256,
        128,
        true,
        100,
        true,
        None,
        EncoderConfig::default(),
    );
    let summary = format_summary_lines(256, 128, true, plan, Some(21_844), Some(12), Some(42.5));
    assert_eq!(summary.len(), 4);
    assert!(summary[0].contains("DXT5"));
    assert!(summary[1].contains("9 levels"));
    assert!(summary[3].contains("21.3 KB"));
    assert!(summary[3].contains("42.5 dB"));

    // PreviewZoom::Zoom1x centers an oversized source crop cleanly without panicking
    let pal = build_palette(false, None, 10);
    let mut fb = vec![0u32; 40 * 40];
    let big_rgba = [12u8, 34, 56, 255].repeat(64 * 64);
    blend_preview_canvas(
        &mut fb,
        40,
        40,
        Rect::new(5, 5, 20, 20),
        Some((&big_rgba, 64, 64)),
        &pal,
        false,
        PreviewZoom::Zoom1x,
        (0, 0),
        PreviewChannelView::Rgba,
        false,
    );
    assert_eq!(fb[10 * 40 + 10], RgbColor::new(12, 34, 56).to_bgra_u32());
}

#[cfg(windows)]
#[test]
fn dialog_window_opens_renders_and_cancels_cleanly() {
    let cancel = AtomicBool::new(false);
    let rgba = [90u8, 140, 220, 255].repeat(16 * 16);
    let out_path = std::env::temp_dir().join("ig_rusty_dds_dialog_cancel_probe.dds");

    let outcome = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(180));
            cancel.store(true, Ordering::SeqCst);
        });

        let input = DialogInput {
            rgba: &rgba,
            width: 16,
            height: 16,
            preserve_alpha: true,
            has_real_alpha: false,
            host_quality: 100,
            source_meta: None,
            dest_path: &out_path,
            host_config_dir: None,
            initial_config: EncoderConfig::default(),
            is_canceled: &|| cancel.load(Ordering::Relaxed),
        };
        show_export_dialog(&input)
    });

    assert!(
        matches!(outcome, DialogOutcome::Canceled),
        "expected Canceled after host cancel signal, got {outcome:?}"
    );
}

#[test]
fn plugin_version_is_1_0_0_across_metadata() {
    let host = test_host_api();
    unsafe {
        let plugin_api = ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, host);
        assert!(!plugin_api.is_null());
        let plugin = &*plugin_api;
        assert_eq!(ig_str_to_string(plugin.info.version), "1.0.0");
    }
    assert_eq!(env!("CARGO_PKG_VERSION"), "1.0.0");
}

#[test]
fn config_parses_v1_formats_srgb_rdo_alpha_mips_and_bounds() {
    let cfg = EncoderConfig::parse(
        "format = bc5\n\
         container = dx10\n\
         mipmaps = max4\n\
         quality = rdo\n\
         srgb = srgb\n\
         alpha = premultiplied\n\
         show_dialog = false\n\
         bounds = 120, 80, 1020, 700\n",
    );
    assert_eq!(cfg.format, FormatSetting::Bc5);
    assert_eq!(cfg.container, ContainerSetting::Dx10);
    assert_eq!(cfg.mipmaps, MipmapSetting::Max(4));
    assert_eq!(cfg.quality, QualitySetting::Rdo);
    assert_eq!(cfg.color_space, ColorSpaceSetting::Srgb);
    assert_eq!(cfg.alpha_mode, AlphaModeSetting::Premultiplied);
    assert!(!cfg.show_dialog);
    assert_eq!(
        cfg.dialog_bounds,
        Some(DialogBounds {
            x: 120,
            y: 80,
            w: 1020,
            h: 700
        })
    );

    let reparsed = EncoderConfig::parse(&cfg.to_ini_string());
    assert_eq!(reparsed, cfg);

    // Updating bounds alone preserves existing INI choices
    let temp_root = std::env::temp_dir().join("ig_rusty_dds_bounds_only_test");
    let _ = std::fs::remove_dir_all(&temp_root);
    let initial = EncoderConfig {
        format: FormatSetting::Bc4,
        ..EncoderConfig::default()
    };
    initial.save_to_host_config_dir(Some(&temp_root)).unwrap();
    EncoderConfig::update_bounds_only_in_host_config_dir(
        Some(&temp_root),
        DialogBounds {
            x: 50,
            y: 60,
            w: 980,
            h: 660,
        },
    )
    .unwrap();
    let loaded = EncoderConfig::load_from_host_config_dir(Some(&temp_root));
    assert_eq!(loaded.format, FormatSetting::Bc4);
    assert!(loaded.show_dialog);
    assert_eq!(
        loaded.dialog_bounds,
        Some(DialogBounds {
            x: 50,
            y: 60,
            w: 980,
            h: 660,
        })
    );
    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn theme_loads_active_igtheme_json_from_host_config_dir() {
    let temp_root = std::env::temp_dir().join("ig_rusty_dds_theme_json_test");
    let _ = std::fs::remove_dir_all(&temp_root);
    let themes_dir = temp_root.join("_themes");
    std::fs::create_dir_all(themes_dir.join("OceanDark")).unwrap();
    std::fs::create_dir_all(themes_dir.join("PaperLight")).unwrap();

    std::fs::write(
        temp_root.join("igconfig.json"),
        r#"{
  "CheckerboardSize": 16,
  "DarkTheme": "OceanDark",
  "LightTheme": "PaperLight"
}"#,
    )
    .unwrap();

    std::fs::write(
        themes_dir.join("OceanDark").join("igtheme.json"),
        r##"{
  "Settings": { "IsDarkMode": true },
  "Colors": {
    "BgColor": "#122334dd",
    "TextColor": "#e1e8f0",
    "MenuBgColor": "#1b2e42"
  }
}"##,
    )
    .unwrap();
    std::fs::write(
        themes_dir.join("PaperLight").join("igtheme.json"),
        r##"{
  "Settings": { "IsDarkMode": false },
  "Colors": {
    "BgColor": "#f9f8f4ff",
    "TextColor": "#111",
    "MenuBgColor": "#eceae2"
  }
}"##,
    )
    .unwrap();

    let pal_dark = load_theme_with_system_mode(Some(&temp_root), true, Some(0xFFD4_7800));
    assert!(pal_dark.is_dark);
    assert_eq!(pal_dark.window_bg, RgbColor::new(0x12, 0x23, 0x34));
    assert_eq!(pal_dark.card_bg, RgbColor::new(0x1B, 0x2E, 0x42));
    assert_eq!(pal_dark.text_primary, RgbColor::new(0xE1, 0xE8, 0xF0));
    assert_eq!(pal_dark.checkerboard_size, 16);

    let pal_light = load_theme_with_system_mode(Some(&temp_root), false, Some(0xFFD4_7800));
    assert!(!pal_light.is_dark);
    assert_eq!(pal_light.window_bg, RgbColor::new(0xF9, 0xF8, 0xF4));
    assert_eq!(pal_light.card_bg, RgbColor::new(0xEC, 0xEA, 0xE2));
    assert_eq!(pal_light.text_primary, RgbColor::new(0x11, 0x11, 0x11));

    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn encode_bc4_and_bc5_use_dx10_and_roundtrip_with_inspect_source_dds() {
    let w = 16u32;
    let h = 16u32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for i in 0..(w * h) as usize {
        // BGRA pixel: R=200, G=120, B=40, A=255
        bgra[i * 4] = 40;
        bgra[i * 4 + 1] = 120;
        bgra[i * 4 + 2] = 200;
        bgra[i * 4 + 3] = 255;
    }

    for (fmt_cfg, expected_target, expected_dxgi) in [
        (FormatSetting::Bc4, TargetFormat::Bc4, DxgiFormat::BC4_UNorm),
        (FormatSetting::Bc5, TargetFormat::Bc5, DxgiFormat::BC5_UNorm),
    ] {
        let cfg = EncoderConfig {
            format: fmt_cfg,
            container: ContainerSetting::D3d9, // should lock to DX10 automatically
            color_space: ColorSpaceSetting::Srgb, // BC4/BC5 have no sRGB DXGI variant
            ..EncoderConfig::default()
        };
        let bytes = encode_bgra8_to_dds_bytes(
            &EncodeInput {
                bgra: &bgra,
                width: w,
                height: h,
                stride: (w * 4) as usize,
                preserve_alpha: false,
                host_quality: 100,
                source_meta: None,
                config: cfg,
            },
            &|| false,
        )
        .expect("BC4/BC5 encode must succeed");

        let dds = Dds::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(dds.get_dxgi_format(), Some(expected_dxgi));

        let (m0, _, _) = decode_mip_rgba8(&dds, 0).unwrap();
        if expected_target == TargetFormat::Bc4 {
            // SingleChannel::Grey replicates Red into Green and Blue for intuitive previewing
            assert_eq!(m0[0], m0[1]);
            assert_eq!(m0[1], m0[2]);
            assert!((m0[0] as i32 - 200).abs() <= 4);
        } else {
            assert!((m0[0] as i32 - 200).abs() <= 4);
            assert!((m0[1] as i32 - 120).abs() <= 4);
        }

        let tmp = std::env::temp_dir().join(format!("ig_rusty_dds_{expected_dxgi:?}.dds"));
        std::fs::write(&tmp, &bytes).unwrap();
        let meta = inspect_source_dds(&tmp).expect("inspect BC4/BC5 DX10");
        assert_eq!(meta.format, expected_target);
        assert_eq!(meta.container, ContainerKind::Dx10);
        assert!(!meta.is_srgb);
        let _ = std::fs::remove_file(&tmp);
    }
}

#[test]
fn encode_dx10_srgb_preserves_and_overrides_dxgi_srgb_format() {
    let rgba = vec![128u8; 8 * 8 * 4];
    let srgb_cfg = EncoderConfig {
        format: FormatSetting::Bc7,
        container: ContainerSetting::Dx10,
        color_space: ColorSpaceSetting::Srgb,
        mipmaps: MipmapSetting::None,
        ..EncoderConfig::default()
    };
    let plan = resolve_encode_plan(8, 8, true, 100, false, None, srgb_cfg);
    assert!(plan.is_srgb);
    let (_dds, srgb_bytes) = encode_rgba_with_plan(&rgba, 8, 8, plan, &|| false).unwrap();
    let parsed_srgb = Dds::read(&mut srgb_bytes.as_slice()).unwrap();
    assert_eq!(parsed_srgb.get_dxgi_format(), Some(DxgiFormat::BC7_UNorm_sRGB));

    // Source metadata with sRGB auto-preserves sRGB when Auto is kept
    let srgb_tmp = std::env::temp_dir().join("ig_rusty_dds_srgb_preserve.dds");
    std::fs::write(&srgb_tmp, &srgb_bytes).unwrap();
    let meta = inspect_source_dds(&srgb_tmp).unwrap();
    assert!(meta.is_srgb);
    let _ = std::fs::remove_file(&srgb_tmp);

    let auto_plan = resolve_encode_plan(8, 8, true, 100, true, Some(meta), EncoderConfig::default());
    assert_eq!(auto_plan.format, TargetFormat::Bc7);
    assert!(auto_plan.is_srgb);

    // D3D9 container forces is_srgb = false
    let d3d9_srgb = EncoderConfig {
        format: FormatSetting::Dxt1,
        container: ContainerSetting::D3d9,
        color_space: ColorSpaceSetting::Srgb,
        ..EncoderConfig::default()
    };
    let d3d9_plan = resolve_encode_plan(8, 8, false, 100, false, None, d3d9_srgb);
    assert!(!d3d9_plan.is_srgb);
}

#[test]
fn encode_rdo_and_max_mip_cap_and_alpha_modes() {
    let w = 64u32;
    let h = 64u32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            bgra[idx] = ((x * 4) & 0xFF) as u8;     // B = vary
            bgra[idx + 1] = ((y * 4) & 0xFF) as u8; // G = vary
            bgra[idx + 2] = 200;                    // R = 200
            bgra[idx + 3] = 128;                    // A = ~50%
        }
    }

    // Max(3) clamps 64x64 (7 full levels) to 3, RDO + Premultiplied alpha
    let cfg = EncoderConfig {
        format: FormatSetting::Rgba8,
        container: ContainerSetting::Dx10,
        mipmaps: MipmapSetting::Max(3),
        quality: QualitySetting::Rdo,
        alpha_mode: AlphaModeSetting::Premultiplied,
        ..EncoderConfig::default()
    };
    let plan = resolve_encode_plan(w, h, true, 100, true, None, cfg);
    assert_eq!(plan.mipmap_levels, 3);
    assert_eq!(plan.alpha_mode, AlphaMode::PreMultiplied);

    let bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: w,
            height: h,
            stride: (w * 4) as usize,
            preserve_alpha: true,
            host_quality: 100,
            source_meta: None,
            config: cfg,
        },
        &|| false,
    )
    .unwrap();
    let dds = Dds::read(&mut bytes.as_slice()).unwrap();
    assert_eq!(dds.get_num_mipmap_levels(), 3);
    assert_eq!(
        dds.header10.as_ref().map(|h| h.alpha_mode),
        Some(AlphaMode::PreMultiplied)
    );
    let (m0, _, _) = decode_mip_rgba8(&dds, 0).unwrap();
    // R=200 premultiplied by A=128/255 => ~100
    assert!((m0[0] as i32 - 100).abs() <= 1, "expected premult R~100, got {}", m0[0]);

    // RDO on BC7 completes cleanly and encodes valid mip chain
    let bc7_rdo = EncoderConfig {
        format: FormatSetting::Bc7,
        container: ContainerSetting::Dx10,
        mipmaps: MipmapSetting::Max(2),
        quality: QualitySetting::Rdo,
        ..EncoderConfig::default()
    };
    let bc7_plan = resolve_encode_plan(w, h, true, 100, true, None, bc7_rdo);
    assert!(bc7_plan.use_rdo);
    let bc7_bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: w,
            height: h,
            stride: (w * 4) as usize,
            preserve_alpha: true,
            host_quality: 100,
            source_meta: None,
            config: bc7_rdo,
        },
        &|| false,
    )
    .unwrap();
    let bc7_dds = Dds::read(&mut bc7_bytes.as_slice()).unwrap();
    assert_eq!(bc7_dds.get_dxgi_format(), Some(DxgiFormat::BC7_UNorm));
    assert_eq!(bc7_dds.get_num_mipmap_levels(), 2);

    // Opaque alpha mode strips transparency
    let opaque_cfg = EncoderConfig {
        format: FormatSetting::Rgba8,
        container: ContainerSetting::Dx10,
        mipmaps: MipmapSetting::None,
        alpha_mode: AlphaModeSetting::Opaque,
        ..EncoderConfig::default()
    };
    let opaque_bytes = encode_bgra8_to_dds_bytes(
        &EncodeInput {
            bgra: &bgra,
            width: w,
            height: h,
            stride: (w * 4) as usize,
            preserve_alpha: true,
            host_quality: 100,
            source_meta: None,
            config: opaque_cfg,
        },
        &|| false,
    )
    .unwrap();
    let opaque_dds = Dds::read(&mut opaque_bytes.as_slice()).unwrap();
    let (op0, _, _) = decode_mip_rgba8(&opaque_dds, 0).unwrap();
    assert_eq!(op0[3], 255);
}

#[test]
fn c_abi_decodes_ldr_srgb_bc4_cubemap_and_hdr_bc6h_and_frees_stack_copy() {
    let host = test_host_api();
    let plugin_api = unsafe { ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, host) };
    let plugin = unsafe { &*plugin_api };
    let mut codec_ptr: *mut IGCodecApi = std::ptr::null_mut();
    assert_eq!(
        unsafe { (plugin.get_codec.unwrap())(0, &mut codec_ptr) },
        status::OK
    );
    let codec = unsafe { &*codec_ptr };
    let load_meta = codec.load_metadata.expect("load_metadata");
    let decode = codec.decode_static_raster.expect("decode_static_raster");
    let free_buf = codec.free_pixel_buffer.expect("free_pixel_buffer");

    // 1. DX10 sRGB BC7 file -> metadata has sRGB color_space=1 and decode returns RGBA8_UNORM
    let w = 8u32;
    let h = 8u32;
    let rgba = [30u8, 120, 210, 180].repeat((w * h) as usize);
    let plan = resolve_encode_plan(
        w,
        h,
        true,
        100,
        true,
        None,
        EncoderConfig {
            format: FormatSetting::Bc7,
            container: ContainerSetting::Dx10,
            color_space: ColorSpaceSetting::Srgb,
            mipmaps: MipmapSetting::None,
            ..EncoderConfig::default()
        },
    );
    let (_dds, bc7_bytes) = encode_rgba_with_plan(&rgba, w, h, plan, &|| false).unwrap();
    let bc7_path = std::env::temp_dir().join("ig_rusty_dds_dec_bc7.dds");
    std::fs::write(&bc7_path, &bc7_bytes).unwrap();
    let bc7_w = to_utf16(bc7_path.to_str().unwrap());

    unsafe {
        let mut info: IGImageInfo = std::mem::zeroed();
        assert_eq!(
            load_meta(make_str_ref(&bc7_w), &mut info, std::ptr::null_mut()),
            status::OK
        );
        assert_eq!((info.width, info.height), (8, 8));
        assert_eq!(info.pixel_format, pixel_format::RGBA8_UNORM);
        assert_eq!(info.has_alpha, 1);
        assert_eq!(info.color_space, 1);
        assert_eq!(info.frame_count, 1);

        let mut buf = IGPixelBuffer::default();
        assert_eq!(
            decode(make_str_ref(&bc7_w), 0, &mut buf, std::ptr::null_mut()),
            status::OK
        );
        assert_eq!(buf.width, 8);
        assert_eq!(buf.height, 8);
        assert_eq!(buf.stride, 32);
        assert_eq!(buf.pixel_format, pixel_format::RGBA8_UNORM);
        let px = std::slice::from_raw_parts(buf.data, (buf.stride * buf.height) as usize);
        assert!((px[0] as i32 - 30).abs() <= 4);
        assert!((px[1] as i32 - 120).abs() <= 4);
        assert!((px[2] as i32 - 210).abs() <= 4);

        // Pass a value copy of IGPixelBuffer just like ImageGlass.exe sub_14050ff90 does.
        let mut copied = buf;
        free_buf(&mut copied);
        assert!(copied.data.is_null());
    }
    let _ = std::fs::remove_file(&bc7_path);

    // 2. HDR BC6H_UF16 -> decodes as RGBA_FLOAT16 with linear color space
    let hdr_f32: Vec<f32> = [2.5f32, 0.5, 0.0, 1.0].repeat(4 * 4);
    let hdr_dds = Dds::encode_bc6h_uf16(&hdr_f32, 4, 4).unwrap();
    let mut hdr_bytes = Vec::new();
    hdr_dds.write(&mut hdr_bytes).unwrap();
    let hdr_path = std::env::temp_dir().join("ig_rusty_dds_dec_bc6h.dds");
    std::fs::write(&hdr_path, &hdr_bytes).unwrap();
    let hdr_w = to_utf16(hdr_path.to_str().unwrap());

    unsafe {
        let mut info: IGImageInfo = std::mem::zeroed();
        assert_eq!(
            load_meta(make_str_ref(&hdr_w), &mut info, std::ptr::null_mut()),
            status::OK
        );
        assert_eq!(info.pixel_format, pixel_format::RGBA_FLOAT16);
        assert_eq!(info.color_space, 2);

        let mut buf = IGPixelBuffer::default();
        assert_eq!(
            decode(make_str_ref(&hdr_w), 0, &mut buf, std::ptr::null_mut()),
            status::OK
        );
        assert_eq!(buf.pixel_format, pixel_format::RGBA_FLOAT16);
        assert_eq!(buf.stride, 4 * 8);
        let raw = std::slice::from_raw_parts(buf.data, (buf.stride * buf.height) as usize);
        let r_f16 = u16::from_le_bytes([raw[0], raw[1]]);
        let decoded_ref = hdr_dds.decode_rgba_f32(SubresourceId::mip_layer(0, 0)).unwrap();
        assert_eq!(r_f16, f32_to_f16_bits(decoded_ref.pixels[0]));
        assert!((decoded_ref.pixels[0] - 2.5).abs() < 0.05);
        free_buf(&mut buf);
    }
    let _ = std::fs::remove_file(&hdr_path);

    // Lossless f32->f16 conversion checks (normal, negative, Inf, subnormal, NaN)
    assert_eq!(f32_to_f16_bits(2.5), 0x4100);
    assert_eq!(f32_to_f16_bits(-0.0), 0x8000);
    assert_eq!(f32_to_f16_bits(70_000.0), 0x7C00);
    assert_eq!(f32_to_f16_bits(6.1035156e-5), 0x0400); // smallest normal f16
    assert_eq!(f32_to_f16_bits(3.0517578e-5), 0x0200); // subnormal f16
    assert_ne!(f32_to_f16_bits(f32::NAN) & 0x7FFF, 0x7C00);

    // 3. Cubemap 6 faces expose frame_count=6 and distinct slices
    let mut cube_px = Vec::with_capacity(6 * 4 * 4 * 4);
    for face in 0..6u8 {
        cube_px.extend(std::iter::repeat_n([face * 40, 10, 200 - face * 20, 255], 16).flatten());
    }
    let cube_layout = rusty_dds::EncodeLayout::flat_2d(rusty_dds::DecodeContent::Rgba8, 4, 4).cubemap();
    let cube_dds = Dds::encode_from_rgba8(&cube_px, cube_layout).unwrap();
    let mut cube_bytes = Vec::new();
    cube_dds.write(&mut cube_bytes).unwrap();
    let cube_path = std::env::temp_dir().join("ig_rusty_dds_dec_cube.dds");
    std::fs::write(&cube_path, &cube_bytes).unwrap();
    let cube_w = to_utf16(cube_path.to_str().unwrap());

    unsafe {
        let mut info: IGImageInfo = std::mem::zeroed();
        assert_eq!(
            load_meta(make_str_ref(&cube_w), &mut info, std::ptr::null_mut()),
            status::OK
        );
        assert_eq!(info.frame_count, 6);

        let mut f3 = IGPixelBuffer::default();
        assert_eq!(
            decode(make_str_ref(&cube_w), 3, &mut f3, std::ptr::null_mut()),
            status::OK
        );
        let px3 = std::slice::from_raw_parts(f3.data, 4 * 4 * 4);
        assert_eq!(px3[0], 120);
        free_buf(&mut f3);
    }
    let _ = std::fs::remove_file(&cube_path);
}

#[test]
fn ui_layout_supports_v1_controls_non_overlapping_at_min_and_default_sizes() {
    for (w, h, dpi) in [(740, 540, 96u32), (960, 672, 96), (1440, 1008, 144)] {
        let lay = DialogLayout::compute(w, h, dpi);
        let controls = [
            (ControlId::FormatDropdown, lay.format_box),
            (ControlId::ContainerDropdown, lay.container_box),
            (ControlId::MipmapsDropdown, lay.mipmaps_box),
            (ControlId::QualityDropdown, lay.quality_box),
            (ControlId::AlphaDropdown, lay.alpha_box),
            (ControlId::SrgbCheck, lay.srgb_check),
            (ControlId::PrevMipBtn, lay.prev_mip_btn),
            (ControlId::NextMipBtn, lay.next_mip_btn),
            (ControlId::AlphaViewBtn, lay.alpha_view_btn),
            (ControlId::CompareOrigBtn, lay.compare_btn),
            (ControlId::CheckerboardBtn, lay.checkerboard_btn),
            (ControlId::ZoomToggleBtn, lay.zoom_btn),
            (ControlId::RememberSkipCheck, lay.remember_check),
            (ControlId::ResetAutoBtn, lay.reset_btn),
            (ControlId::SaveBtn, lay.save_btn),
            (ControlId::CancelBtn, lay.cancel_btn),
        ];

        for (i, (id_a, rect_a)) in controls.iter().enumerate() {
            assert!(rect_a.w > 0 && rect_a.h > 0, "{id_a:?} collapsed at {w}x{h}@{dpi}");
            let hit = lay.hit_test_state(
                rect_a.x + rect_a.w / 2,
                rect_a.y + rect_a.h / 2,
                true,
                true,
                true,
                true,
            );
            assert_eq!(hit, Some(*id_a), "hit mismatch for {id_a:?} at {w}x{h}@{dpi}");

            for (id_b, rect_b) in controls.iter().skip(i + 1) {
                let overlap_x = rect_a.x < rect_b.x + rect_b.w && rect_a.x + rect_a.w > rect_b.x;
                let overlap_y = rect_a.y < rect_b.y + rect_b.h && rect_a.y + rect_a.h > rect_b.y;
                assert!(
                    !(overlap_x && overlap_y),
                    "controls {id_a:?} and {id_b:?} overlap at {w}x{h}@{dpi}: {rect_a:?} vs {rect_b:?}"
                );
            }
        }
        assert!(lay.summary_card.h >= 90, "summary card too small at {w}x{h}@{dpi}");
        assert!(lay.mip_label.x >= lay.prev_mip_btn.x + lay.prev_mip_btn.w);
        assert!(lay.next_mip_btn.x + lay.next_mip_btn.w < lay.alpha_view_btn.x);
    }
}

#[test]
fn ui_layout_pan_clamping_zoom2x_alpha_view_and_premult_rendering() {
    assert_eq!(clamp_preview_pan(20, 20, 16, 16, PreviewZoom::Fit, 50, -50), (0, 0));
    assert_eq!(clamp_preview_pan(20, 20, 16, 16, PreviewZoom::Zoom1x, 50, -50), (0, 0));
    assert_eq!(clamp_preview_pan(20, 20, 16, 16, PreviewZoom::Zoom2x, 50, -50), (6, -6));

    let pal = build_palette(true, None, 4);
    let mut img = vec![0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let idx = (y * 16 + x) * 4;
            if x < 8 {
                img[idx..idx + 4].copy_from_slice(&[240, 10, 10, 40]);
            } else {
                img[idx..idx + 4].copy_from_slice(&[10, 220, 20, 250]);
            }
        }
    }
    let rect = Rect::new(0, 0, 16, 16);
    let mut fb_left = vec![0u32; 16 * 16];
    blend_preview_canvas(
        &mut fb_left,
        16,
        16,
        rect,
        Some((&img, 16, 16)),
        &pal,
        false,
        PreviewZoom::Zoom2x,
        (8, 0),
        PreviewChannelView::Rgba,
        false,
    );
    let mut fb_right = vec![0u32; 16 * 16];
    blend_preview_canvas(
        &mut fb_right,
        16,
        16,
        rect,
        Some((&img, 16, 16)),
        &pal,
        false,
        PreviewZoom::Zoom2x,
        (-8, 0),
        PreviewChannelView::Rgba,
        false,
    );
    assert_ne!(fb_left[8 * 16 + 8], fb_right[8 * 16 + 8]);

    let mut fb_alpha = vec![0u32; 16 * 16];
    blend_preview_canvas(
        &mut fb_alpha,
        16,
        16,
        rect,
        Some((&img, 16, 16)),
        &pal,
        false,
        PreviewZoom::Zoom1x,
        (0, 0),
        PreviewChannelView::Alpha,
        false,
    );
    assert_eq!(fb_alpha[0], RgbColor::new(40, 40, 40).to_bgra_u32());
    assert_eq!(fb_alpha[15], RgbColor::new(250, 250, 250).to_bgra_u32());

    let premult_white_half = [128u8, 128, 128, 128].repeat(4 * 4);
    let light_pal = build_palette(false, None, 4);
    let mut fb_pm = vec![0u32; 4 * 4];
    blend_preview_canvas(
        &mut fb_pm,
        4,
        4,
        Rect::new(0, 0, 4, 4),
        Some((&premult_white_half, 4, 4)),
        &light_pal,
        false,
        PreviewZoom::Zoom1x,
        (0, 0),
        PreviewChannelView::Rgba,
        true,
    );
    let r = ((fb_pm[0] >> 16) & 0xFF) as u8;
    assert!(r >= 245, "premultiplied white over near-white bg must stay >=245, got {r}");
}

#[test]
fn ui_layout_tab_order_respects_disabled_controls_and_summary_formats_v1_metadata() {
    let tab_all = DialogLayout::tab_order(true, true, true, true);
    assert!(tab_all.contains(&ControlId::ContainerDropdown));
    assert!(tab_all.contains(&ControlId::SrgbCheck));
    assert!(tab_all.contains(&ControlId::SaveBtn));

    let tab_locked = DialogLayout::tab_order(false, false, false, false);
    assert!(!tab_locked.contains(&ControlId::ContainerDropdown));
    assert!(!tab_locked.contains(&ControlId::SrgbCheck));
    assert!(!tab_locked.contains(&ControlId::SaveBtn));

    let plan = resolve_encode_plan(
        64,
        64,
        true,
        100,
        true,
        None,
        EncoderConfig {
            format: FormatSetting::Bc7,
            container: ContainerSetting::Dx10,
            color_space: ColorSpaceSetting::Srgb,
            quality: QualitySetting::Rdo,
            mipmaps: MipmapSetting::Max(4),
            ..EncoderConfig::default()
        },
    );
    let lines = format_summary_lines(64, 64, true, plan, Some(8192), Some(25), Some(f64::INFINITY));
    assert!(lines[0].contains("BC7") && lines[0].contains("sRGB"));
    assert!(lines[1].contains("4 levels"));
    assert!(lines[2].contains("RDO"));
    assert!(lines[3].contains("Lossless"));
}

#[cfg(windows)]
#[test]
fn dialog_modal_owner_guard_and_live_keyboard_interactions_work() {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        EnableWindow, IsWindowEnabled, VK_ESCAPE, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    };

    // 1. Verify RAII ModalOwnerGuard restores enabled state on drop
    let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let title: Vec<u16> = "OwnerProbe\0".encode_utf16().collect();
    let owner = unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            10,
            10,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!owner.is_null());
    unsafe {
        EnableWindow(owner, 1);
        assert_ne!(IsWindowEnabled(owner), 0);
        {
            let _guard = ModalOwnerGuard::acquire(owner);
            assert_eq!(IsWindowEnabled(owner), 0);
        }
        assert_ne!(IsWindowEnabled(owner), 0);
        DestroyWindow(owner);
    }

    // 2. Drive the live Export DDS dialog with Tab, Alpha('A'), Compare('O'), Zoom('Z'), and Esc
    let rgba = [90u8, 140, 220, 128].repeat(16 * 16);
    let out_path = std::env::temp_dir().join("ig_rusty_dds_live_ux_probe.dds");
    let target_title: Vec<u16> = "Save DDS — ig_rusty_dds_live_ux_probe.dds\0"
        .encode_utf16()
        .collect();
    let fallback_cancel = AtomicBool::new(false);
    let esc_posted = AtomicBool::new(false);

    let outcome = std::thread::scope(|s| {
        s.spawn(|| {
            struct FindCtx {
                title: Vec<u16>,
                found: isize,
            }
            unsafe extern "system" fn find_proc(hwnd: HWND, lparam: isize) -> i32 {
                let ctx = &mut *(lparam as *mut FindCtx);
                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != std::process::id() {
                    return 1;
                }
                let mut buf = [0u16; 128];
                let len = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                    hwnd,
                    buf.as_mut_ptr(),
                    buf.len() as i32,
                );
                if len > 0 && buf[..len as usize] == ctx.title[..ctx.title.len() - 1] {
                    ctx.found = hwnd as isize;
                    return 0;
                }
                1
            }

            let mut hwnd: HWND = std::ptr::null_mut();
            for _ in 0..80 {
                let mut ctx = FindCtx {
                    title: target_title.clone(),
                    found: 0,
                };
                unsafe {
                    EnumWindows(Some(find_proc), (&mut ctx as *mut FindCtx) as isize);
                }
                if ctx.found != 0 {
                    hwnd = ctx.found as HWND;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            if !hwnd.is_null() {
                unsafe {
                    PostMessageW(hwnd, WM_KEYDOWN, VK_TAB as usize, 0);
                    PostMessageW(hwnd, WM_KEYDOWN, 'A' as usize, 0);
                    PostMessageW(hwnd, WM_KEYDOWN, 'O' as usize, 0);
                    PostMessageW(hwnd, WM_KEYDOWN, 'Z' as usize, 0);
                    PostMessageW(hwnd, WM_LBUTTONDBLCLK, 0, ((400i32 << 16) | 500i32) as isize);
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    if PostMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0) != 0 {
                        esc_posted.store(true, Ordering::SeqCst);
                    } else {
                        fallback_cancel.store(true, Ordering::SeqCst);
                    }
                }
            } else {
                fallback_cancel.store(true, Ordering::SeqCst);
            }
        });

        let input = DialogInput {
            rgba: &rgba,
            width: 16,
            height: 16,
            preserve_alpha: true,
            has_real_alpha: true,
            host_quality: 100,
            source_meta: None,
            dest_path: &out_path,
            host_config_dir: None,
            initial_config: EncoderConfig::default(),
            is_canceled: &|| fallback_cancel.load(Ordering::Relaxed),
        };
        show_export_dialog(&input)
    });

    assert!(
        esc_posted.load(Ordering::SeqCst),
        "live dialog window with expected title did not appear"
    );
    assert!(
        matches!(outcome, DialogOutcome::Canceled),
        "expected Canceled after VK_ESCAPE, got {outcome:?}"
    );
}

#[test]
fn c_abi_decodes_d3d9_fixtures_and_applies_full_custom_ini_over_abi() {
    use ig_rusty_dds::abi::{IGImageInfo, IGPixelBuffer, IG_PLUGIN_ABI_VERSION};
    use ig_rusty_dds::ig_plugin_get_api;

    let host = test_host_api();
    let plugin = unsafe { &*ig_plugin_get_api(IG_PLUGIN_ABI_VERSION, host) };
    let mut codec_ptr: *mut ig_rusty_dds::abi::IGCodecApi = std::ptr::null_mut();
    assert_eq!(unsafe { plugin.get_codec.unwrap()(0, &mut codec_ptr) }, status::OK);
    let codec = unsafe { &*codec_ptr };
    let can_sig = codec.can_handle_signature.unwrap();
    let load_meta = codec.load_metadata.unwrap();
    let decode = codec.decode_static_raster.unwrap();
    let free_buf = codec.free_pixel_buffer.unwrap();

    // 1. Decode synthetic D3D9 textures through the C ABI decoder entry points.
    let d3d9_tmp = std::env::temp_dir().join("ig_rusty_dds_c_abi_d3d9");
    let _ = std::fs::remove_dir_all(&d3d9_tmp);
    std::fs::create_dir_all(&d3d9_tmp).unwrap();
    let sample_rgba = [60u8, 140, 210, 160].repeat(16 * 16);
    for (name, fmt, mips) in [
        ("dxt1_mip.dds", FormatSetting::Dxt1, MipmapSetting::Full),
        ("dxt3_mip.dds", FormatSetting::Dxt3, MipmapSetting::Full),
        ("dxt5_mip.dds", FormatSetting::Dxt5, MipmapSetting::Full),
        ("dxt1_nomip.dds", FormatSetting::Dxt1, MipmapSetting::None),
    ] {
        let plan = resolve_encode_plan(
            16,
            16,
            true,
            100,
            fmt != FormatSetting::Dxt1,
            None,
            EncoderConfig {
                format: fmt,
                container: ContainerSetting::D3d9,
                mipmaps: mips,
                ..EncoderConfig::default()
            },
        );
        let (_, header) = encode_rgba_with_plan(&sample_rgba, 16, 16, plan, &|| false).unwrap();
        let p = d3d9_tmp.join(name);
        std::fs::write(&p, &header).unwrap();
        let path_w = to_utf16(p.to_str().unwrap());
        unsafe {
            assert_ne!(
                can_sig(header.as_ptr(), header.len().min(64) as i32),
                0
            );
            let mut info: IGImageInfo = std::mem::zeroed();
            assert_eq!(load_meta(make_str_ref(&path_w), &mut info, std::ptr::null_mut()), status::OK);
            assert_eq!((info.width, info.height), (16, 16));
            assert_eq!(info.pixel_format, pixel_format::RGBA8_UNORM);
            let mut buf = IGPixelBuffer::default();
            assert_eq!(decode(make_str_ref(&path_w), 0, &mut buf, std::ptr::null_mut()), status::OK);
            assert_eq!(buf.width, info.width);
            assert_eq!(buf.height, info.height);
            assert!(!buf.data.is_null());
            free_buf(&mut buf);
        }
    }
    let _ = std::fs::remove_dir_all(&d3d9_tmp);

    // 2. Verify custom dds_encoder.ini with all v1.0.0 keys drives headless encode_to_path cleanly (race-free).
    let custom_root = std::env::temp_dir().join("ig_rusty_dds_full_ini_abi_test");
    let plugin_dir = custom_root.join("_plugins").join("Plugin_RustyDds");
    let _ = std::fs::remove_dir_all(&custom_root);
    std::fs::create_dir_all(&plugin_dir).unwrap();
    std::fs::write(
        plugin_dir.join("dds_encoder.ini"),
        "format = bc5\ncontainer = dx10\nmipmaps = max4\nquality = rdo\nsrgb = linear\nalpha = premultiplied\nshow_dialog = false\nbounds = 100, 120, 960, 672\n",
    )
    .unwrap();

    let cfg = EncoderConfig::load_from_host_config_dir(Some(&custom_root));
    assert_eq!(cfg.format, FormatSetting::Bc5);
    assert_eq!(cfg.container, ContainerSetting::Dx10);
    assert_eq!(cfg.mipmaps, MipmapSetting::Max(4));
    assert_eq!(cfg.quality, QualitySetting::Rdo);
    assert_eq!(cfg.color_space, ColorSpaceSetting::Linear);
    assert_eq!(cfg.alpha_mode, AlphaModeSetting::Premultiplied);
    assert!(!cfg.show_dialog);

    let bgra = [80u8, 160, 200, 255].repeat(32 * 32);
    let src_buf = IGPixelBuffer {
        data: bgra.as_ptr().cast_mut(),
        width: 32,
        height: 32,
        stride: 32 * 4,
        pixel_format: pixel_format::BGRA8_UNORM,
        release_context: std::ptr::null_mut(),
    };
    let out_path = custom_root.join("out_bc5.dds");
    let opts = IGEncodeOptions::default();

    let st = unsafe {
        ig_rusty_dds::dds_encode::encode_to_path(
            &out_path,
            &src_buf,
            &opts,
            cfg,
            Some(&custom_root),
            &|| false,
        )
    };
    assert_eq!(st, status::OK);

    let out_bytes = std::fs::read(&out_path).unwrap();
    let dds = Dds::read(&mut out_bytes.as_slice()).unwrap();
    assert_eq!(dds.get_dxgi_format(), Some(DxgiFormat::BC5_UNorm));
    assert_eq!(dds.get_num_mipmap_levels(), 4);
    let _ = std::fs::remove_dir_all(&custom_root);
}

#[cfg(windows)]
#[test]
fn dialog_dropdown_click_changes_format_and_saves() {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClientRect, GetWindow, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SendMessageW, GW_OWNER,
        WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };

    let rgba = [90u8, 140, 220, 255].repeat(16 * 16);
    let out_path = std::env::temp_dir().join("ig_rusty_dds_dropdown_probe.dds");
    let target_title: Vec<u16> = "Save DDS — ig_rusty_dds_dropdown_probe.dds\0"
        .encode_utf16()
        .collect();
    let fallback_cancel = AtomicBool::new(false);

    let outcome = std::thread::scope(|s| {
        s.spawn(|| {
            struct FindMain {
                title: Vec<u16>,
                found: isize,
            }
            unsafe extern "system" fn find_main_proc(hwnd: HWND, lparam: isize) -> i32 {
                let ctx = &mut *(lparam as *mut FindMain);
                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != std::process::id() {
                    return 1;
                }
                let mut buf = [0u16; 128];
                let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if len > 0 && buf[..len as usize] == ctx.title[..ctx.title.len() - 1] {
                    ctx.found = hwnd as isize;
                    return 0;
                }
                1
            }

            struct FindPopup {
                owner: isize,
                found: isize,
            }
            unsafe extern "system" fn find_popup_proc(hwnd: HWND, lparam: isize) -> i32 {
                let ctx = &mut *(lparam as *mut FindPopup);
                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }
                let own = GetWindow(hwnd, GW_OWNER);
                if own as isize == ctx.owner {
                    ctx.found = hwnd as isize;
                    return 0;
                }
                1
            }

            let find_visible_popup = |owner: HWND| -> HWND {
                for _ in 0..20 {
                    let mut fpop = FindPopup {
                        owner: owner as isize,
                        found: 0,
                    };
                    unsafe {
                        EnumWindows(Some(find_popup_proc), (&mut fpop as *mut FindPopup) as isize);
                    }
                    if fpop.found != 0 {
                        return fpop.found as HWND;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                std::ptr::null_mut()
            };

            let click_client = |hwnd: HWND, cx: i32, cy: i32| unsafe {
                let lp = (((cy & 0xFFFF) << 16) | (cx & 0xFFFF)) as isize;
                PostMessageW(hwnd, WM_LBUTTONDOWN, 1, lp);
                PostMessageW(hwnd, WM_LBUTTONUP, 0, lp);
            };

            let mut main_hwnd: HWND = std::ptr::null_mut();
            for _ in 0..80 {
                let mut ctx = FindMain {
                    title: target_title.clone(),
                    found: 0,
                };
                unsafe {
                    EnumWindows(Some(find_main_proc), (&mut ctx as *mut FindMain) as isize);
                }
                if ctx.found != 0 {
                    main_hwnd = ctx.found as HWND;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            if main_hwnd.is_null() {
                fallback_cancel.store(true, Ordering::SeqCst);
                return;
            }

            let mut cr = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let dpi = unsafe {
                GetClientRect(main_hwnd, &mut cr);
                GetDpiForWindow(main_hwnd).max(96)
            };
            let layout = DialogLayout::compute(cr.right, cr.bottom, dpi);
            let pad = scale_dip(4, dpi);
            let row_h = scale_dip(32, dpi);

            // 1. Open Format dropdown and verify WM_MOUSEACTIVATE keeps main dialog active (MA_NOACTIVATE=3)
            click_client(
                main_hwnd,
                layout.format_box.x + layout.format_box.w / 2,
                layout.format_box.y + layout.format_box.h / 2,
            );
            std::thread::sleep(std::time::Duration::from_millis(60));

            let popup_hwnd = find_visible_popup(main_hwnd);
            if popup_hwnd.is_null() {
                unsafe {
                    PostMessageW(main_hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                }
                fallback_cancel.store(true, Ordering::SeqCst);
                return;
            }

            let mut pr = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            unsafe {
                GetWindowRect(popup_hwnd, &mut pr);
            }
            let click_screen_x = pr.left + (pr.right - pr.left) / 2;
            let click_screen_y = pr.top + pad + 5 * row_h + row_h / 2;
            let nchit_lp = (((click_screen_y & 0xFFFF) << 16) | (click_screen_x & 0xFFFF)) as isize;
            let nc_res = unsafe { SendMessageW(popup_hwnd, 0x0084, 0, nchit_lp) };
            assert_eq!(nc_res, 1, "popup client area should hit-test HTCLIENT");
            let ma_res = unsafe {
                SendMessageW(
                    popup_hwnd,
                    0x0021,
                    main_hwnd as usize,
                    (1 | (WM_LBUTTONDOWN << 16)) as isize,
                )
            };
            assert_eq!(
                ma_res, 3,
                "popup WM_MOUSEACTIVATE must return MA_NOACTIVATE (3) so mousedown doesn't close popup"
            );

            // Defend even against WM_ACTIVATE(WA_INACTIVE, popup_hwnd)
            unsafe {
                SendMessageW(main_hwnd, WM_ACTIVATE, 0, popup_hwnd as isize);
            }
            assert_ne!(unsafe { IsWindowVisible(popup_hwnd) }, 0);

            // Select row 5 (BC7) via click
            click_client(
                popup_hwnd,
                (pr.right - pr.left) / 2,
                pad + 5 * row_h + row_h / 2,
            );
            std::thread::sleep(std::time::Duration::from_millis(80));
            assert_eq!(unsafe { IsWindowVisible(popup_hwnd) }, 0);

            // 2. Open Mipmaps dropdown and select row 4 (None -> 1 level) via click
            click_client(
                main_hwnd,
                layout.mipmaps_box.x + layout.mipmaps_box.w / 2,
                layout.mipmaps_box.y + layout.mipmaps_box.h / 2,
            );
            std::thread::sleep(std::time::Duration::from_millis(60));
            let popup2 = find_visible_popup(main_hwnd);
            assert!(!popup2.is_null());
            unsafe {
                GetWindowRect(popup2, &mut pr);
            }
            click_client(popup2, (pr.right - pr.left) / 2, pad + 4 * row_h + row_h / 2);
            std::thread::sleep(std::time::Duration::from_millis(120));

            unsafe {
                PostMessageW(main_hwnd, WM_KEYDOWN, VK_RETURN as usize, 0);
            }
        });

        let input = DialogInput {
            rgba: &rgba,
            width: 16,
            height: 16,
            preserve_alpha: false,
            has_real_alpha: false,
            host_quality: 100,
            source_meta: None,
            dest_path: &out_path,
            host_config_dir: None,
            initial_config: EncoderConfig::default(),
            is_canceled: &|| fallback_cancel.load(Ordering::Relaxed),
        };
        show_export_dialog(&input)
    });

    match outcome {
        DialogOutcome::Save { dds_bytes, .. } => {
            let dds = Dds::read(&mut dds_bytes.as_slice()).unwrap();
            assert_eq!(
                dds.get_dxgi_format(),
                Some(DxgiFormat::BC7_UNorm),
                "clicking BC7 in Format dropdown should switch output format from default DXT1 to BC7"
            );
            assert_eq!(
                dds.get_num_mipmap_levels(),
                1,
                "clicking None in Mipmaps dropdown should disable mip chain"
            );
        }
        other => panic!("expected Save outcome after clicking popup options + Enter, got {other:?}"),
    }
}
