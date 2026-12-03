use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicBool, Ordering};

use ig_rusty_dds::abi::*;
use ig_rusty_dds::config::*;
use ig_rusty_dds::dds_encode::*;
use ig_rusty_dds::dialog::*;
use ig_rusty_dds::theme::*;
use ig_rusty_dds::ui_layout::*;
use ig_rusty_dds::ig_plugin_get_api;
use rusty_dds::{D3DFormat, Dds, DxgiFormat, SubresourceId};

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
        assert_eq!(cap.supports_static_raster_decoding, 0);
        assert_eq!(cap.supports_animation_decoding, 0);
        assert_eq!(cap.supports_static_raster_encoding, 1);
        assert_eq!(cap.supports_multi_frame_encoding, 0);
        assert_eq!(cap.encode_extension_count, 1);
        let exts = std::slice::from_raw_parts(cap.encode_extensions, 1);
        assert_eq!(ig_str_to_string(exts[0]), ".dds");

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
    let summary = format_summary_lines(256, 128, true, plan, Some(21_844), Some(12));
    assert_eq!(summary.len(), 4);
    assert!(summary[0].contains("DXT5"));
    assert!(summary[1].contains("9 levels"));
    assert!(summary[3].contains("21.3 KB"));

    // PreviewZoom::Actual centers an oversized source crop cleanly without panicking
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
        PreviewZoom::Actual,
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
