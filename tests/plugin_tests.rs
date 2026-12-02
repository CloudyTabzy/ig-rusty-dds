use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicBool, Ordering};

use ig_rusty_dds::abi::*;
use ig_rusty_dds::config::*;
use ig_rusty_dds::dds_encode::*;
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
unsafe extern "C" fn stub_get_config_dir(_buf: *mut u16, _len: i32) -> i32 {
    0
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
