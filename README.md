# Rusty DDS — ImageGlass 10 Native Codec Plugin

A pure-Rust native codec plugin (`ig_rusty_dds.dll`) that adds **.dds** export to **ImageGlass 10**'s **Save As** (`Ctrl+Shift+S`) dialog using [`rusty_dds`](https://github.com/Remade-With-Rust/rusty_dds), featuring an ImageGlass-themed interactive settings and live mipmap preview window.

## Interactive Export Dialog

When saving any image as `.dds` in ImageGlass (unless `show_dialog = false` is configured), Rusty DDS opens a **Save DDS** dialog matching ImageGlass 10's `Kobe` dark / `Kobe-Light` theme and Windows accent color:

- **Texture Format:** `DXT1 (BC1)`, `DXT3 (BC2)`, `DXT5 (BC3)`, `BC7 (DX10)`, `BGRA8`, `RGBA8`
- **Header Container:** `D3D9 (Legacy FourCC)` vs `DX10 (Modern DXGI)` (auto-locked to `DX10` when `BC7` is selected)
- **Mipmaps:** `Full chain` (automatic power-of-two chain down to `1×1`) or `None` (`1` level only)
- **Encoder Quality:** `Quality (Best PSNR)` vs `Fast`
- **Live Compressed Mipmap Preview:** Decodes the encoded DDS back via `rusty_dds` so you inspect actual block compression artifacts at each mip level (`<` / `>`, `Left` / `Right` keys, or mouse wheel over preview), toggle **Checkerboard** transparency, and switch between **Zoom: Fit** and **Zoom: 1:1**.
- **Remember & skip dialog:** Checks and saves your chosen settings plus `show_dialog = false` into `dds_encoder.ini` for instant headless exports on future saves. Delete or edit `show_dialog = true` in `dds_encoder.ini` to bring the dialog back.

## Smart Auto Defaults (`Reset to Auto`)

- **Saving from an existing `.dds` file:** Reads the source `.dds` header and pre-selects its container (`D3D9` vs `DX10`), compression (`DXT1`, `DXT3`, `DXT5`, `BC7`, or `BGRA8`/`RGBA8`), and mipmap mode. If a `DXT1` source gained transparent pixels, it automatically upgrades to `DXT5`.
- **Saving from PNG / JPG / TGA / clipboard / selection:** Pre-selects a **legacy D3D9 FourCC `.dds`** with a full mipmap chain—**`DXT1`** when all pixels are opaque (`alpha == 255`), or **`DXT5`** when any pixel has transparency.

## Optional configuration (`dds_encoder.ini`)

Stored at `%LocalAppData%\ImageGlass\_plugins\Plugin_RustyDds\dds_encoder.ini`:

```ini
# format = auto | dxt1 | dxt3 | dxt5 | bc7 | rgba8 | bgra8
format = auto

# container = auto | d3d9 | dx10
container = auto

# mipmaps = auto | full | none
mipmaps = auto

# quality = auto | quality | fast
quality = auto

# show_dialog = true | false
show_dialog = true
```

## Build & Test

```pwsh
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

## Install / Update in ImageGlass 10

```pwsh
.\package.ps1 -Install
```

Or manually via **ImageGlass → Settings → Plugins → Add** selecting `dist\ig_rusty_dds_win-x64.igplugin.zip`. After any rebuild of `ig_rusty_dds.dll`, ImageGlass verifies the new SHA-256 hash—open **Settings → Plugins** and click **Rusty DDS → Trust and enable** once to activate the updated DLL.
