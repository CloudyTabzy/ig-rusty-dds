# Changelog

All notable changes to **Rusty DDS** are documented here.

## [1.1.2] - 2026-12-03

### Added
- **Base-Anchored Mipmap Zoom & Pan:** Lower mip levels (`Mip 1..N`) now render scaled to the base (`Mip 0`) image dimensions rather than shrinking toward the center when scrolled, keeping zoom (`1:1`, `2:1`, `4:1`, `Fit`) and pan crops locked for side-by-side mip texel inspection.
- **Original Logo Artwork & Window Icon:** Added original frosted-blue squircle + stylized `DDS` + 3-step mipmap pyramid assets (`assets/logo.svg`, `assets/logo.png`, `assets/logo_256.png`, `assets/icon.ico`) and embedded the multi-resolution icon into the Win32 **Save DDS** dialog titlebar.

## [1.1.0] - 2026-12-03

### Fixed
- **Dropdown Option Selection:** Fixed `popup_wnd_proc` returning `MA_ACTIVATE` on `WM_MOUSEACTIVATE` (which previously deactivated the parent dialog and closed dropdown popups before `WM_LBUTTONUP`) and fixed `ReleaseCapture()` ordering inside `WM_LBUTTONUP`.

### Changed / Hardened
- Replaced mutable pointer casts inside `WndProc` with `RefCell<DialogController>`, deferred popup actions, `catch_unwind` boundaries, and RAII `WindowCleanupGuard` cleanup.
- Added FFI ABI size/alignment/version validation, `LIVE_PIXEL_CONTEXTS` guard against double-frees or forged `release_context` pointers, legacy D3D9 sRGB metadata correction, 3D volume depth rejection, dimension/OOM bounds checks, DXT1 transparent-white normalization, atomic temp-file writes, UTF-8/UTF-16 BOM INI parsing, token-aware JSON theme parsing, and CSS hex alpha compositing.
- Expanded unit and live Win32 UI integration test suites (`DIALOG_TEST_LOCK` / `HOST_CORE_TEST_LOCK` serialization).

## [1.0.0] - 2026-12-03

### Added
- Bidirectional DDS decoder (`load_metadata`, `decode_static_raster`) supporting LDR, cubemaps/arrays, HDR (`BC6H`, `RGBA16F`, `RGBA32F` -> `RGBA_FLOAT16`), and premultiplied alpha unpremultiplication.
- Full encode support for `BC4`, `BC5`, `BC7`, `RGBA8`, `BGRA8`, `sRGB` DX10 tags, `RDO` quality mode, capped mipmap chains (`Max(2..16)`), `AlphaMode` (`Straight`, `Premultiplied`, `Opaque`), live PSNR telemetry, **Alpha** / **Orig** comparison views, `2:1` / `4:1` zoom + pan, saved window bounds, Per-Monitor DPI v2 scaling, and full keyboard accessibility.

## [0.1.0] - 2026-12-02

### Added
- Initial pure-Rust ImageGlass 10 native DDS encoder (`ig_plugin_get_api` C ABI), smart `DXT1`/`DXT5` auto defaults, source `.dds` metadata preservation, `dds_encoder.ini` config, and initial ImageGlass-themed settings/preview dialog.
