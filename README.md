# Rusty DDS — ImageGlass 10 Native Codec Plugin

A pure-Rust native codec plugin (`ig_rusty_dds.dll`) that adds **.dds** export to **ImageGlass 10**'s **Save As** (`Ctrl+Shift+S`) dialog using [`rusty_dds`](https://github.com/Remade-With-Rust/rusty_dds).

## Default behavior

When saving any image as `.dds` in ImageGlass:

- **Saving from an existing `.dds` file:** Reads the source `.dds` header and preserves its container (`D3D9` vs `DX10`), compression (`DXT1`, `DXT3`, `DXT5`, `BC7`, or uncompressed `BGRA8`/`RGBA8`), and whether mipmaps are present. If a `DXT1` source gained transparent pixels, it automatically upgrades to `DXT5`.
- **Saving from PNG / JPG / TGA / clipboard / selection:** Writes a **legacy D3D9 FourCC `.dds`** with a full mipmap chain—**`DXT1`** when all pixels are opaque (`alpha == 255`), or **`DXT5`** when any pixel has transparency.

## Optional configuration (`dds_encoder.ini`)

Create `%LocalAppData%\ImageGlass\_plugins\Plugin_RustyDds\dds_encoder.ini` to override defaults:

```ini
# format = auto | dxt1 | dxt3 | dxt5 | bc7 | rgba8 | bgra8
format = auto

# container = auto | d3d9 | dx10
container = auto

# mipmaps = auto | full | none
mipmaps = auto

# quality = auto | quality | fast
quality = auto
```

## Build

```pwsh
cargo test
cargo build --release
```

## Install in ImageGlass 10

1. Open **ImageGlass → Settings → Plugins → Add** and select `dist/ig_rusty_dds_win-x64.igplugin.zip` (or copy `igplugin.json` and `target\release\ig_rusty_dds.dll` to `%LocalAppData%\ImageGlass\_plugins\Plugin_RustyDds\`).
2. Click **Rusty DDS → Trust and enable**.
3. Open any image, press `Ctrl+Shift+S`, and choose **DDS – Rusty DDS (*.dds)**.
