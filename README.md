<p align="center">
  <img src="assets/logo_256.png" width="128" height="128" alt="Rusty DDS Logo" />
</p>

<h1 align="center">Rusty DDS (v1.1.2)</h1>

<p align="center">
  Native DDS codec plugin for <strong>ImageGlass 10</strong> with an interactive, theme-matched Fluent export &amp; live mipmap preview dialog, written in pure Rust.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v1.1.2-19ACF2" alt="Version v1.1.2" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/ImageGlass-10%20(ABI%201.3)-0D83D6" alt="ImageGlass 10" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64-0558C3" alt="Windows x64" />
</p>

---

> Original logo artwork in [`assets/logo.svg`](assets/logo.svg), [`assets/logo.png`](assets/logo.png), [`assets/logo_256.png`](assets/logo_256.png), and [`assets/icon.ico`](assets/icon.ico) is licensed under the MIT License and is visually original (not the trademarked ImageGlass logo).

**Rusty DDS** (`ig_rusty_dds.dll`) adds high-speed **.dds** decoding and **Save As** (`Ctrl+Shift+S`) encoding to **ImageGlass 10** via [`rusty_dds`](https://github.com/Remade-With-Rust/rusty_dds), linking statically against the Windows CRT with zero external DLL dependencies.

## Native DDS Viewing & Decoding

Rusty DDS implements `IGCodecApi` static metadata and raster decoding (`priority = 200`):

- **LDR & Uncompressed Formats:** Decodes legacy D3D9 (`DXT1`–`DXT5`, `ATI1`/`BC4U`, `ATI2`/`BC5U`, luminance, `BGRA8`/`RGBA8`) and DX10 formats (`BC1`–`BC5`, `BC7`, sRGB/linear variants) into `RGBA8`.
- **HDR Formats:** Decodes `BC6H_UF16` / `BC6H_SF16` and floating-point DDS textures (`R16G16B16A16_FLOAT`, `R32G32B32A32_FLOAT`, plus signed-normalized `SNORM` linear textures) directly to `RGBA_FLOAT16` or `RGBA8` with accurate color-space metadata.
- **Cubemaps & Texture Arrays:** Exposes all faces and array slices as multi-frame images in ImageGlass (rejects unsupported 3D volume depth cleanly).
- **Premultiplied Alpha & Legacy D3D9 Color Space:** Automatically unpremultiplies DX10 `AlphaMode::PreMultiplied` and legacy D3D9 `DXT2`/`DXT4` textures, enforces `AlphaMode::Opaque`, and preserves accurate linear/unspecified metadata for legacy D3D9 FourCC files.

## Interactive Export Dialog

When saving any image as `.dds` in ImageGlass (when `show_dialog = true`, or while holding **`Shift`** when `show_dialog = false`), Rusty DDS opens a modal **Save DDS** dialog themed dynamically from ImageGlass 10's active `igtheme.json` (`DarkTheme` / `LightTheme`), `CheckerboardSize`, and Windows accent color:

- **Texture Format:** `DXT1 (BC1)`, `DXT3 (BC2)`, `DXT5 (BC3)`, `BC4 (DX10)`, `BC5 (DX10)`, `BC7 (DX10)`, `BGRA8`, `RGBA8`
- **Header Container:** `D3D9 (Legacy FourCC)` or `DX10 (Modern DXGI)` (automatically locked to `DX10` for `BC4`, `BC5`, and `BC7`)
- **Mipmaps:** `Full chain` (down to `1×1`), capped chains (`Up to 8`, `Up to 4`, `Up to 2` levels; or `max2..max16` in INI), or `None` (`1` level)
- **Encoder Quality:** `Quality (Best PSNR)`, `Quality + RDO (Archive-friendly)`, or `Fast`
- **Alpha Mode & Color Space:** `Straight`, `Premultiplied`, or `Opaque` (on alpha-capable formats) plus `sRGB` toggle (on `DX10` color formats)
- **Quality Metrics & Live Preview:**
  - Shows output byte size, encode duration, and **Mip 0 PSNR (dB / Lossless)** in the summary card.
  - Step mips (`<` / `>`, `Left` / `Right`, or mouse wheel over canvas) while keeping your current zoom scale and pan position anchored to Mip 0 so pixelation across mip levels can be inspected directly at the same zoom.
  - Toggle **Alpha** (`A`) channel grayscale view, **Orig** (`O`) source comparison, and **Checker** transparency background.
  - Cycle zoom **Fit / 1:1 / 2:1 / 4:1** (`Z`, `Ctrl+Wheel`, or double-click preview canvas) and **click-drag to pan** when zoomed in.
  - Full keyboard accessibility (`Tab` / `Shift+Tab` focus ring, `Space`, `Enter`, `Esc`) and Per-Monitor DPI v2 support with persisted window position/size (`bounds`).
- **Remember & skip dialog:** Saves your selected settings with `show_dialog = false` into `dds_encoder.ini`. Hold **`Shift`** while saving, or set `show_dialog = true`, to reopen the dialog later.

## Smart Auto Defaults (`Reset to Auto`)

- **Saving from an existing `.dds` file:** Reads the source `.dds` header (`D3D9` vs `DX10`, `DXT1`/`DXT3`/`DXT5`/`BC4`/`BC5`/`BC7`/`BGRA8`/`RGBA8`, `sRGB`, `AlphaMode`, mipmap presence) and pre-selects matching settings—automatically upgrading `DXT1` to `DXT5` if transparent pixels were introduced.
- **Saving from PNG / JPG / TGA / clipboard / selection:** Pre-selects **D3D9 FourCC** with full mipmaps—`DXT1` when all pixels are opaque (`alpha == 255`), or `DXT5` when transparency is present.

## Optional Configuration (`dds_encoder.ini`)

Stored at `%LocalAppData%\ImageGlass\_plugins\Plugin_RustyDds\dds_encoder.ini` (see [`dds_encoder.ini.example`](dds_encoder.ini.example)):

```ini
format = auto       # auto | dxt1 | dxt3 | dxt5 | bc4 | bc5 | bc7 | rgba8 | bgra8
container = auto    # auto | d3d9 | dx10
mipmaps = auto      # auto | full | max8 | max4 | max2 | none  (max2..max16)
quality = auto      # auto | quality | rdo | fast
srgb = auto         # auto | linear | srgb
alpha = auto        # auto | straight | premultiplied | opaque
show_dialog = true  # true | false (hold Shift while saving to override once)
```

## Known Limitations

- **Canceling Save in ImageGlass 10:** Clicking **Cancel** (or pressing `Esc`) returns `IGStatus::Canceled` cleanly without creating or modifying the target `.dds` file. However, `ImageGlass.exe` (`10.1.0.1128`) currently treats any `Canceled` status returned by a save codec as an error (`"Could not save image — IGE: 'Rusty DDS' could not write the image. codec returned Canceled"`) because ImageGlass's own internal `CancellationToken` was not signaled, and there is no host API for a plugin to cancel the save silently.
- **DXT1 (BC1) 1-bit Alpha:** `rusty_dds 0.11.6` encodes BC1 in 4-color opaque mode, so `DXT1` exports opaque RGB (with transparent white pixels normalized cleanly so they do not turn into black punch-through blocks); select `DXT3`, `DXT5`, `BC7`, `BGRA8`, or `RGBA8` when preserving alpha.

## Changelog

### `v1.1.2`
- **Base-Anchored Mipmap Zoom & Pan:** Lower mip levels (`Mip 1..N`) now render scaled to the base (`Mip 0`) image dimensions rather than shrinking on the canvas when scrolled, keeping zoom (`1:1` / `2:1` / `4:1` / `Fit`) and pan crops locked while inspecting texel pixelation across mipmaps.
- **Original Rusty DDS Logo & Window Icon:** Added original frosted-blue squircle + stylized `DDS` + mipmap-pyramid icon assets (`assets/logo.svg`, `assets/logo.png`, `assets/logo_256.png`, `assets/icon.ico`) and embedded the multi-resolution `.ico` into the **Save DDS** dialog titlebar.

### `v1.1.0`

- **Fixed Dropdown Option Selection:** Clicking items inside the **Texture Format**, **Header Container**, **Mipmaps**, **Encoder Quality**, and **Alpha Mode** popup menus now reliably updates selection without deactivating or prematurely dismissing the popup (`MA_NOACTIVATE`, proper capture release order, and double-click/focus hardening).
- **Hardened Win32 UI & Theme Parsing:** Eliminated `WndProc` aliasing/re-entrancy hazards via `RefCell` + `catch_unwind` + RAII cleanup guards, added Per-Monitor DPI v2 & multi-monitor saved-bounds clamping, and replaced substring theme matching with token-aware JSON parsing and proper CSS hex alpha compositing.
- **Hardened FFI, Decoder, Encoder & Config:** Added ABI pointer/alignment/size validation, safe `IGPixelBuffer` context registry (preventing double-free or forged frees), OOM/dimension bounds checks, atomic temp-file writes (`dds_encoder.ini` and `.dds` output), and UTF-8/UTF-16 BOM INI decoding.

## Repository Structure

| Path | Purpose |
| :--- | :--- |
| [`src/lib.rs`](src/lib.rs) | C ABI entry point (`ig_plugin_get_api`), codec dispatch, cancellation, and host config resolution |
| [`src/abi.rs`](src/abi.rs) | ImageGlass 10 `ABI 1.3` C-ABI struct definitions and validated UTF-16 `IGStringRef` helpers |
| [`src/dds_decode.rs`](src/dds_decode.rs) | DDS metadata probing, LDR/HDR decoding, cubemap/array slicing, and safe context registry |
| [`src/dds_encode.rs`](src/dds_encode.rs) | Smart auto encode planning, `rusty_dds` compression, mipmap generation, PSNR, and atomic writes |
| [`src/config.rs`](src/config.rs) | INI parser (UTF-8 / UTF-16 BOM), atomic config persistence, and window bounds state |
| [`src/theme.rs`](src/theme.rs) | ImageGlass `igtheme.json`, `CheckerboardSize`, and Windows DWM accent integration |
| [`src/ui_layout.rs`](src/ui_layout.rs) | HiDPI layout geometry, controls/hit-testing, software canvas renderer, and mip-zoom blending |
| [`src/dialog.rs`](src/dialog.rs) | Win32 Per-Monitor DPI v2 modal dialog, custom popups, async preview worker, and embedded icon |
| [`tests/plugin_tests.rs`](tests/plugin_tests.rs) | Comprehensive unit, C-ABI, adversarial, and live Win32 UI integration test suite |
| [`assets/`](assets/) | Original Rusty DDS logo (`logo.svg`, `logo.png`, `logo_256.png`) and multi-res `icon.ico` |
| [`package.ps1`](package.ps1) | Release packager producing `dist\ig_rusty_dds_win-x64.igplugin.zip` |

## Build & Test

**Requirements:** Rust (MSVC toolchain on Windows x64) and PowerShell.

```pwsh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
```

See [CHANGELOG.md](CHANGELOG.md) for the full release history.

## Install / Update in ImageGlass 10

```pwsh
.\package.ps1 -Install
```

Or install manually via **ImageGlass -> Settings -> Plugins -> Add** using `dist\ig_rusty_dds_win-x64.igplugin.zip`. Whenever `ig_rusty_dds.dll` is rebuilt, ImageGlass re-verifies its SHA-256 hash—open **Settings -> Plugins** and click **Rusty DDS -> Trust and enable** once to activate the updated build.

## License & Acknowledgments

- **Rusty DDS** (source code & original logo artwork) is licensed under the **[MIT License](LICENSE)** — Copyright © 2026 CloudyTabzy.
- Built on [`rusty_dds`](https://github.com/Remade-With-Rust/rusty_dds) and Windows system APIs via [`windows-sys`](https://github.com/microsoft/windows-rs).
- Plugin ABI and host integration target **ImageGlass 10** (by Duong Dieu Phap; ImageGlass name and logo are trademarks of their respective owner).
