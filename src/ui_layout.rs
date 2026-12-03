//! DPI-aware ImageGlass / Fluent UI layout, hit-testing, pixel-buffer UI primitives, and preview compositor.

use rusty_dds::EncodeQuality;

use crate::config::{
    ContainerSetting, EncoderConfig, FormatSetting, MipmapSetting, QualitySetting,
};
use crate::dds_encode::{ContainerKind, EncodePlan, TargetFormat};
use crate::theme::{RgbColor, ThemePalette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub const fn inset(self, pad_x: i32, pad_y: i32) -> Self {
        Self {
            x: self.x + pad_x,
            y: self.y + pad_y,
            w: if self.w > 2 * pad_x {
                self.w - 2 * pad_x
            } else {
                0
            },
            h: if self.h > 2 * pad_y {
                self.h - 2 * pad_y
            } else {
                0
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlId {
    FormatDropdown,
    ContainerDropdown,
    MipmapsDropdown,
    QualityDropdown,
    PrevMipBtn,
    NextMipBtn,
    CheckerboardBtn,
    ZoomToggleBtn,
    RememberSkipCheck,
    ResetAutoBtn,
    SaveBtn,
    CancelBtn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogLayout {
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub left_pane: Rect,
    pub right_pane: Rect,
    pub footer: Rect,
    pub heading: Rect,
    pub subtitle: Rect,
    pub format_label: Rect,
    pub format_box: Rect,
    pub container_label: Rect,
    pub container_box: Rect,
    pub mipmaps_label: Rect,
    pub mipmaps_box: Rect,
    pub quality_label: Rect,
    pub quality_box: Rect,
    pub summary_card: Rect,
    pub preview_bar: Rect,
    pub prev_mip_btn: Rect,
    pub mip_label: Rect,
    pub next_mip_btn: Rect,
    pub checkerboard_btn: Rect,
    pub zoom_btn: Rect,
    pub preview_canvas: Rect,
    pub preview_status: Rect,
    pub remember_check: Rect,
    pub reset_btn: Rect,
    pub save_btn: Rect,
    pub cancel_btn: Rect,
}

#[inline]
pub fn scale_dip(val: i32, dpi: u32) -> i32 {
    let d = dpi.max(96) as f32;
    ((val as f32) * d / 96.0).round() as i32
}

impl DialogLayout {
    pub fn compute(width: i32, height: i32, dpi: u32) -> Self {
        let s = |v: i32| scale_dip(v, dpi);
        let width = width.max(s(540));
        let height = height.max(s(420));

        let footer_h = s(58);
        let content_h = (height - footer_h).max(s(300));
        let footer = Rect::new(0, content_h, width, height - content_h);

        let left_w = s(316).min((width * 42) / 100).max(s(260));
        let left_pane = Rect::new(0, 0, left_w, content_h);
        let right_pane = Rect::new(left_w, 0, (width - left_w).max(0), content_h);

        // Left settings column (ImageGlass PrintWindowView-inspired)
        let pad = s(20);
        let lx = left_pane.x + pad;
        let lw = (left_pane.w - 2 * pad).max(40);
        let mut y = s(18);

        let heading = Rect::new(lx, y, lw, s(26));
        y += s(27);
        let subtitle = Rect::new(lx, y, lw, s(18));
        y += s(26);

        let label_h = s(18);
        let box_h = s(32);
        let label_gap = s(21);
        let section_gap = s(42);

        let format_label = Rect::new(lx, y, lw, label_h);
        y += label_gap;
        let format_box = Rect::new(lx, y, lw, box_h);
        y += section_gap;

        let container_label = Rect::new(lx, y, lw, label_h);
        y += label_gap;
        let container_box = Rect::new(lx, y, lw, box_h);
        y += section_gap;

        let mipmaps_label = Rect::new(lx, y, lw, label_h);
        y += label_gap;
        let mipmaps_box = Rect::new(lx, y, lw, box_h);
        y += section_gap;

        let quality_label = Rect::new(lx, y, lw, label_h);
        y += label_gap;
        let quality_box = Rect::new(lx, y, lw, box_h);
        y += s(44);

        let summary_h = (content_h - s(16) - y).max(s(72));
        let summary_card = Rect::new(lx, y, lw, summary_h);

        // Right live mipmap preview pane
        let rpad = s(18);
        let rx = right_pane.x + rpad;
        let rw = (right_pane.w - 2 * rpad).max(s(180));
        let bar_y = s(16);
        let bar_h = s(32);
        let preview_bar = Rect::new(rx, bar_y, rw, bar_h);

        let step_w = s(30);
        let prev_mip_btn = Rect::new(rx, bar_y, step_w, bar_h);
        let mip_label_w = s(144).min((rw - s(246)).max(s(86)));
        let mip_label = Rect::new(rx + step_w + s(4), bar_y, mip_label_w, bar_h);
        let next_mip_btn = Rect::new(mip_label.x + mip_label.w + s(4), bar_y, step_w, bar_h);

        let zoom_w = s(72);
        let checker_w = s(96);
        let zoom_btn = Rect::new(rx + rw - zoom_w, bar_y, zoom_w, bar_h);
        let checkerboard_btn = Rect::new(zoom_btn.x - s(8) - checker_w, bar_y, checker_w, bar_h);

        let status_h = s(22);
        let preview_status = Rect::new(rx, content_h - s(14) - status_h, rw, status_h);

        let canvas_y = preview_bar.y + preview_bar.h + s(12);
        let canvas_h = (preview_status.y - s(8) - canvas_y).max(s(80));
        let preview_canvas = Rect::new(rx, canvas_y, rw, canvas_h);

        // DialogWindow footer bar
        let fpad = s(20);
        let btn_h = s(32);
        let btn_y = footer.y + (footer.h - btn_h) / 2;
        let btn_gap = s(10);

        let cancel_w = s(92);
        let save_w = s(106);
        let reset_w = s(112);

        let cancel_btn = Rect::new(width - fpad - cancel_w, btn_y, cancel_w, btn_h);
        let save_btn = Rect::new(cancel_btn.x - btn_gap - save_w, btn_y, save_w, btn_h);
        let reset_btn = Rect::new(save_btn.x - btn_gap - reset_w, btn_y, reset_w, btn_h);

        let rem_w = (reset_btn.x - s(16) - fpad).min(s(290)).max(s(120));
        let remember_check = Rect::new(fpad, btn_y, rem_w, btn_h);

        Self {
            width,
            height,
            dpi,
            left_pane,
            right_pane,
            footer,
            heading,
            subtitle,
            format_label,
            format_box,
            container_label,
            container_box,
            mipmaps_label,
            mipmaps_box,
            quality_label,
            quality_box,
            summary_card,
            preview_bar,
            prev_mip_btn,
            mip_label,
            next_mip_btn,
            checkerboard_btn,
            zoom_btn,
            preview_canvas,
            preview_status,
            remember_check,
            reset_btn,
            save_btn,
            cancel_btn,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32, container_enabled: bool) -> Option<ControlId> {
        let candidates = [
            (ControlId::FormatDropdown, self.format_box, true),
            (
                ControlId::ContainerDropdown,
                self.container_box,
                container_enabled,
            ),
            (ControlId::MipmapsDropdown, self.mipmaps_box, true),
            (ControlId::QualityDropdown, self.quality_box, true),
            (ControlId::PrevMipBtn, self.prev_mip_btn, true),
            (ControlId::NextMipBtn, self.next_mip_btn, true),
            (ControlId::CheckerboardBtn, self.checkerboard_btn, true),
            (ControlId::ZoomToggleBtn, self.zoom_btn, true),
            (ControlId::RememberSkipCheck, self.remember_check, true),
            (ControlId::ResetAutoBtn, self.reset_btn, true),
            (ControlId::SaveBtn, self.save_btn, true),
            (ControlId::CancelBtn, self.cancel_btn, true),
        ];

        for (id, rect, enabled) in candidates {
            if enabled && rect.contains(x, y) {
                return Some(id);
            }
        }
        None
    }

    pub fn rect_for(&self, id: ControlId) -> Rect {
        match id {
            ControlId::FormatDropdown => self.format_box,
            ControlId::ContainerDropdown => self.container_box,
            ControlId::MipmapsDropdown => self.mipmaps_box,
            ControlId::QualityDropdown => self.quality_box,
            ControlId::PrevMipBtn => self.prev_mip_btn,
            ControlId::NextMipBtn => self.next_mip_btn,
            ControlId::CheckerboardBtn => self.checkerboard_btn,
            ControlId::ZoomToggleBtn => self.zoom_btn,
            ControlId::RememberSkipCheck => self.remember_check,
            ControlId::ResetAutoBtn => self.reset_btn,
            ControlId::SaveBtn => self.save_btn,
            ControlId::CancelBtn => self.cancel_btn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewZoom {
    Fit,
    Actual,
}

#[derive(Debug, Clone)]
pub struct DialogSettingsState {
    pub format: FormatSetting,
    pub container: ContainerSetting,
    pub mipmaps: MipmapSetting,
    pub quality: QualitySetting,
    pub remember_and_skip: bool,
    pub selected_mip: u32,
    pub show_checkerboard: bool,
    pub zoom: PreviewZoom,
}

impl DialogSettingsState {
    pub fn from_resolved(plan: EncodePlan, config: EncoderConfig, default_checkerboard: bool) -> Self {
        let format = match plan.format {
            TargetFormat::Dxt1 => FormatSetting::Dxt1,
            TargetFormat::Dxt3 => FormatSetting::Dxt3,
            TargetFormat::Dxt5 => FormatSetting::Dxt5,
            TargetFormat::Bc7 => FormatSetting::Bc7,
            TargetFormat::Bgra8 => FormatSetting::Bgra8,
            TargetFormat::Rgba8 => FormatSetting::Rgba8,
        };
        let container = match plan.container {
            ContainerKind::D3d9 => ContainerSetting::D3d9,
            ContainerKind::Dx10 => ContainerSetting::Dx10,
        };
        let mipmaps = if plan.mipmap_levels <= 1 {
            MipmapSetting::None
        } else {
            MipmapSetting::Full
        };
        let quality = match plan.quality {
            EncodeQuality::Fast => QualitySetting::Fast,
            _ => QualitySetting::Quality,
        };

        Self {
            format,
            container,
            mipmaps,
            quality,
            remember_and_skip: !config.show_dialog,
            selected_mip: 0,
            show_checkerboard: default_checkerboard,
            zoom: PreviewZoom::Fit,
        }
    }

    pub fn is_container_enabled(&self) -> bool {
        self.format != FormatSetting::Bc7
    }

    pub fn effective_container(&self) -> ContainerSetting {
        if self.format == FormatSetting::Bc7 {
            ContainerSetting::Dx10
        } else {
            self.container
        }
    }

    pub fn to_encoder_config(&self, show_dialog: bool) -> EncoderConfig {
        EncoderConfig {
            format: self.format,
            container: self.effective_container(),
            mipmaps: self.mipmaps,
            quality: self.quality,
            show_dialog,
        }
    }
}

pub fn format_options() -> &'static [(FormatSetting, &'static str)] {
    &[
        (FormatSetting::Dxt1, "DXT1 (BC1) — Opaque / smallest"),
        (FormatSetting::Dxt3, "DXT3 (BC2) — Explicit 4-bit alpha"),
        (FormatSetting::Dxt5, "DXT5 (BC3) — Smooth alpha"),
        (FormatSetting::Bc7, "BC7 (DX10) — Highest quality"),
        (FormatSetting::Bgra8, "BGRA8 — Uncompressed 32-bit"),
        (FormatSetting::Rgba8, "RGBA8 — Uncompressed 32-bit"),
    ]
}

pub fn container_options() -> &'static [(ContainerSetting, &'static str)] {
    &[
        (ContainerSetting::D3d9, "D3D9 (Legacy FourCC)"),
        (ContainerSetting::Dx10, "DX10 (Modern DXGI)"),
    ]
}

pub fn mipmap_options() -> &'static [(MipmapSetting, &'static str)] {
    &[
        (MipmapSetting::Full, "Full chain (auto downsamples)"),
        (MipmapSetting::None, "None (1 level only)"),
    ]
}

pub fn quality_options() -> &'static [(QualitySetting, &'static str)] {
    &[
        (QualitySetting::Quality, "Quality (Best PSNR)"),
        (QualitySetting::Fast, "Fast (Quicker encode)"),
    ]
}

pub fn option_label<T: PartialEq + Copy>(options: &[(T, &'static str)], value: T) -> &'static str {
    options
        .iter()
        .find(|(opt, _)| *opt == value)
        .map(|(_, label)| *label)
        .unwrap_or("")
}

#[allow(clippy::too_many_arguments)]
pub fn blend_preview_canvas(
    dst_bgra: &mut [u32],
    canvas_w: usize,
    canvas_h: usize,
    canvas_rect: Rect,
    mip_rgba: Option<(&[u8], u32, u32)>,
    palette: &ThemePalette,
    show_checkerboard: bool,
    zoom: PreviewZoom,
) {
    let mut target = CanvasTarget {
        pixels: dst_bgra,
        width: canvas_w,
        height: canvas_h,
    };
    target.fill_rect(canvas_rect, palette.preview_bg);

    let Some((src_rgba, src_w, src_h)) = mip_rgba else {
        return;
    };
    if src_w == 0 || src_h == 0 || canvas_rect.w <= 0 || canvas_rect.h <= 0 {
        return;
    }
    let expected_len = (src_w as usize).saturating_mul(src_h as usize).saturating_mul(4);
    if src_rgba.len() < expected_len {
        return;
    }

    let cw = canvas_rect.w as f64;
    let ch = canvas_rect.h as f64;
    let sw = src_w as f64;
    let sh = src_h as f64;

    let (draw_x, draw_y, draw_w, draw_h, crop_src_x, crop_src_y, crop_src_w, crop_src_h) =
        match zoom {
            PreviewZoom::Fit => {
                let scale = (cw / sw).min(ch / sh);
                let dw = (sw * scale).round().clamp(1.0, cw) as i32;
                let dh = (sh * scale).round().clamp(1.0, ch) as i32;
                let dx = canvas_rect.x + (canvas_rect.w - dw) / 2;
                let dy = canvas_rect.y + (canvas_rect.h - dh) / 2;
                (dx, dy, dw, dh, 0u32, 0u32, src_w, src_h)
            }
            PreviewZoom::Actual => {
                let vis_w = (src_w as i32).min(canvas_rect.w);
                let vis_h = (src_h as i32).min(canvas_rect.h);
                let dx = canvas_rect.x + (canvas_rect.w - vis_w) / 2;
                let dy = canvas_rect.y + (canvas_rect.h - vis_h) / 2;
                let sx = ((src_w as i32 - vis_w) / 2).max(0) as u32;
                let sy = ((src_h as i32 - vis_h) / 2).max(0) as u32;
                (dx, dy, vis_w, vis_h, sx, sy, vis_w as u32, vis_h as u32)
            }
        };

    let cell_size = palette.checkerboard_size.max(2) as i32;
    let c1 = palette.checker1;
    let c2 = palette.checker2;
    let bg_solid = palette.preview_bg;
    let downsample = crop_src_w > draw_w as u32 || crop_src_h > draw_h as u32;

    for row in 0..draw_h {
        let py = draw_y + row;
        if py < 0 || py >= canvas_h as i32 {
            continue;
        }
        let sy0 = crop_src_y + ((row as u64 * crop_src_h as u64) / draw_h as u64) as u32;
        let sy1 = if downsample {
            (crop_src_y + (((row + 1) as u64 * crop_src_h as u64) / draw_h as u64) as u32)
                .clamp(sy0 + 1, src_h)
        } else {
            (sy0 + 1).min(src_h)
        };

        let dst_row = py as usize * canvas_w;
        let checker_y = row / cell_size;

        for col in 0..draw_w {
            let px = draw_x + col;
            if px < 0 || px >= canvas_w as i32 {
                continue;
            }

            let sx0 = crop_src_x + ((col as u64 * crop_src_w as u64) / draw_w as u64) as u32;
            let (fg_r, fg_g, fg_b, fg_a) = if !downsample {
                let idx = ((sy0 as usize * src_w as usize) + sx0 as usize) * 4;
                (
                    src_rgba[idx],
                    src_rgba[idx + 1],
                    src_rgba[idx + 2],
                    src_rgba[idx + 3],
                )
            } else {
                let sx1 = (crop_src_x
                    + (((col + 1) as u64 * crop_src_w as u64) / draw_w as u64) as u32)
                    .clamp(sx0 + 1, src_w);
                sample_box_rgba(src_rgba, src_w, sx0, sy0, sx1, sy1)
            };

            let bg = if show_checkerboard {
                let checker_x = col / cell_size;
                if (checker_x + checker_y) % 2 == 0 {
                    c1
                } else {
                    c2
                }
            } else {
                bg_solid
            };

            let out = if fg_a == 255 {
                RgbColor::new(fg_r, fg_g, fg_b)
            } else if fg_a == 0 {
                bg
            } else {
                let a = fg_a as u16;
                let inv = 255 - a;
                RgbColor::new(
                    ((fg_r as u16 * a + bg.r as u16 * inv + 127) / 255) as u8,
                    ((fg_g as u16 * a + bg.g as u16 * inv + 127) / 255) as u8,
                    ((fg_b as u16 * a + bg.b as u16 * inv + 127) / 255) as u8,
                )
            };

            target.pixels[dst_row + px as usize] = out.to_bgra_u32();
        }
    }
}

fn sample_box_rgba(
    src_rgba: &[u8],
    src_w: u32,
    sx0: u32,
    sy0: u32,
    sx1: u32,
    sy1: u32,
) -> (u8, u8, u8, u8) {
    let span_x = (sx1 - sx0).max(1);
    let span_y = (sy1 - sy0).max(1);
    let step_x = (span_x / 4).max(1);
    let step_y = (span_y / 4).max(1);

    let (mut sr, mut sg, mut sb, mut sa, mut count) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let mut y = sy0;
    while y < sy1 {
        let row_off = y as usize * src_w as usize;
        let mut x = sx0;
        while x < sx1 {
            let idx = (row_off + x as usize) * 4;
            sr += src_rgba[idx] as u32;
            sg += src_rgba[idx + 1] as u32;
            sb += src_rgba[idx + 2] as u32;
            sa += src_rgba[idx + 3] as u32;
            count += 1;
            x += step_x;
        }
        y += step_y;
    }

    let c = count.max(1);
    (
        (sr / c) as u8,
        (sg / c) as u8,
        (sb / c) as u8,
        (sa / c) as u8,
    )
}

pub fn format_byte_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn format_summary_lines(
    src_w: u32,
    src_h: u32,
    has_alpha: bool,
    plan: EncodePlan,
    output_bytes: Option<usize>,
    elapsed_ms: Option<u64>,
) -> Vec<String> {
    let fmt = match plan.format {
        TargetFormat::Dxt1 => "DXT1 (BC1)",
        TargetFormat::Dxt3 => "DXT3 (BC2)",
        TargetFormat::Dxt5 => "DXT5 (BC3)",
        TargetFormat::Bc7 => "BC7",
        TargetFormat::Bgra8 => "BGRA8",
        TargetFormat::Rgba8 => "RGBA8",
    };
    let cont = match plan.container {
        ContainerKind::D3d9 => "D3D9 FourCC",
        ContainerKind::Dx10 => "DX10 DXGI",
    };
    let qual = match plan.quality {
        EncodeQuality::Fast => "Fast",
        _ => "Quality",
    };
    let alpha_label = if has_alpha && plan.format != TargetFormat::Dxt1 {
        "Preserved"
    } else if has_alpha {
        "Cutout / dropped"
    } else {
        "Opaque"
    };

    let mips_line = if plan.mipmap_levels <= 1 {
        "Mipmaps: 1 level (no chain)".to_string()
    } else {
        format!("Mipmaps: {} levels ({src_w}×{src_h} → 1×1)", plan.mipmap_levels)
    };

    let out_line = match output_bytes {
        Some(bytes) => {
            let sz = format_byte_size(bytes);
            match elapsed_ms {
                Some(ms) => format!("Output: {sz}  ({ms} ms)"),
                None => format!("Output: {sz}"),
            }
        }
        None => "Output: Encoding preview...".to_string(),
    };

    vec![
        format!("Encoding: {fmt}  ·  {cont}"),
        mips_line,
        format!("Quality: {qual}  ·  Alpha: {alpha_label}"),
        out_line,
    ]
}

// ============================================================================
// Pure-Rust 2D pixel-buffer Fluent UI primitives for Win32 DIB rendering
// ============================================================================

pub struct CanvasTarget<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

impl<'a> CanvasTarget<'a> {
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: RgbColor, alpha: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let idx = y as usize * self.width + x as usize;
        if a >= 0.999 {
            self.pixels[idx] = color.to_bgra_u32();
            return;
        }
        let dst = self.pixels[idx];
        let dr = ((dst >> 16) & 0xFF) as f32;
        let dg = ((dst >> 8) & 0xFF) as f32;
        let db = (dst & 0xFF) as f32;
        let inv = 1.0 - a;
        let r = (color.r as f32 * a + dr * inv).round().clamp(0.0, 255.0) as u8;
        let g = (color.g as f32 * a + dg * inv).round().clamp(0.0, 255.0) as u8;
        let b = (color.b as f32 * a + db * inv).round().clamp(0.0, 255.0) as u8;
        self.pixels[idx] = RgbColor::new(r, g, b).to_bgra_u32();
    }

    pub fn fill_rect(&mut self, rect: Rect, color: RgbColor) {
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        let x0 = rect.x.max(0) as usize;
        let y0 = rect.y.max(0) as usize;
        let x1 = (rect.x + rect.w).min(self.width as i32).max(0) as usize;
        let y1 = (rect.y + rect.h).min(self.height as i32).max(0) as usize;
        let val = color.to_bgra_u32();
        for y in y0..y1 {
            let row = y * self.width;
            self.pixels[row + x0..row + x1].fill(val);
        }
    }

    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: RgbColor) {
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        let rad = radius.min(rect.w as f32 * 0.5).min(rect.h as f32 * 0.5).max(0.0);
        let x0 = rect.x.max(0);
        let y0 = rect.y.max(0);
        let x1 = (rect.x + rect.w).min(self.width as i32);
        let y1 = (rect.y + rect.h).min(self.height as i32);
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        let hw = rect.w as f32 * 0.5 - rad;
        let hh = rect.h as f32 * 0.5 - rad;

        for py in y0..y1 {
            let dy = ((py as f32 + 0.5) - cy).abs() - hh;
            for px in x0..x1 {
                let dx = ((px as f32 + 0.5) - cx).abs() - hw;
                let dist = sd_rounded_box(dx, dy, rad);
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(
        &mut self,
        rect: Rect,
        radius: f32,
        thickness: f32,
        color: RgbColor,
    ) {
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        let rad = radius.min(rect.w as f32 * 0.5).min(rect.h as f32 * 0.5).max(0.0);
        let x0 = rect.x.max(0);
        let y0 = rect.y.max(0);
        let x1 = (rect.x + rect.w).min(self.width as i32);
        let y1 = (rect.y + rect.h).min(self.height as i32);
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        let hw = rect.w as f32 * 0.5 - rad;
        let hh = rect.h as f32 * 0.5 - rad;
        let thick = thickness.max(1.0);

        for py in y0..y1 {
            let dy = ((py as f32 + 0.5) - cy).abs() - hh;
            for px in x0..x1 {
                let dx = ((px as f32 + 0.5) - cx).abs() - hw;
                let dist = sd_rounded_box(dx, dy, rad);
                // Inner 1px ring: dist in [-thick, 0]
                let outer_cov = (0.5 - dist).clamp(0.0, 1.0);
                let inner_cov = (0.5 - (dist + thick)).clamp(0.0, 1.0);
                let ring = (outer_cov - inner_cov).clamp(0.0, 1.0);
                if ring > 0.0 {
                    self.blend_pixel(px, py, color, ring);
                }
            }
        }
    }

    pub fn draw_fluent_control(
        &mut self,
        rect: Rect,
        radius: f32,
        fill: RgbColor,
        border: RgbColor,
        bottom_accent: Option<RgbColor>,
    ) {
        self.fill_rounded_rect(rect, radius, fill);
        self.stroke_rounded_rect(rect, radius, 1.0, border);
        if let Some(bot) = bottom_accent {
            let pad = (radius as i32).max(2).min(rect.w / 3);
            let line = Rect::new(rect.x + pad, rect.y + rect.h - 1, (rect.w - 2 * pad).max(0), 1);
            self.fill_rect(line, bot);
        }
    }

    pub fn draw_aa_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, half_w: f32, color: RgbColor) {
        let min_x = (x0.min(x1) - half_w - 1.0).floor().max(0.0) as i32;
        let max_x = (x0.max(x1) + half_w + 1.0).ceil().min(self.width as f32 - 1.0) as i32;
        let min_y = (y0.min(y1) - half_w - 1.0).floor().max(0.0) as i32;
        let max_y = (y0.max(y1) + half_w + 1.0).ceil().min(self.height as f32 - 1.0) as i32;

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = vx * vx + vy * vy;
        if len_sq <= f32::EPSILON {
            return;
        }

        for py in min_y..=max_y {
            let cy = py as f32 + 0.5;
            for px in min_x..=max_x {
                let cx = px as f32 + 0.5;
                let t = (((cx - x0) * vx + (cy - y0) * vy) / len_sq).clamp(0.0, 1.0);
                let proj_x = x0 + t * vx;
                let proj_y = y0 + t * vy;
                let dist = ((cx - proj_x).powi(2) + (cy - proj_y).powi(2)).sqrt();
                let cov = (half_w + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    pub fn draw_chevron_down(&mut self, rect: Rect, color: RgbColor, dpi: u32) {
        let s = |v: f32| v * (dpi.max(96) as f32) / 96.0;
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        let dx = s(4.2);
        let dy = s(2.4);
        let stroke = s(0.8);
        self.draw_aa_line(cx - dx, cy - dy, cx, cy + dy, stroke, color);
        self.draw_aa_line(cx, cy + dy, cx + dx, cy - dy, stroke, color);
    }

    pub fn draw_chevron_lr(&mut self, rect: Rect, left: bool, color: RgbColor, dpi: u32) {
        let s = |v: f32| v * (dpi.max(96) as f32) / 96.0;
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        let dx = s(2.5);
        let dy = s(4.5);
        let stroke = s(0.85);
        if left {
            self.draw_aa_line(cx + dx, cy - dy, cx - dx, cy, stroke, color);
            self.draw_aa_line(cx - dx, cy, cx + dx, cy + dy, stroke, color);
        } else {
            self.draw_aa_line(cx - dx, cy - dy, cx + dx, cy, stroke, color);
            self.draw_aa_line(cx + dx, cy, cx - dx, cy + dy, stroke, color);
        }
    }

    pub fn draw_checkmark(&mut self, rect: Rect, color: RgbColor, dpi: u32) {
        let s = |v: f32| v * (dpi.max(96) as f32) / 96.0;
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        let stroke = s(0.9);
        self.draw_aa_line(cx - s(4.0), cy + s(0.2), cx - s(1.0), cy + s(3.4), stroke, color);
        self.draw_aa_line(cx - s(1.0), cy + s(3.4), cx + s(4.5), cy - s(3.2), stroke, color);
    }
}

#[inline]
fn sd_rounded_box(dx: f32, dy: f32, r: f32) -> f32 {
    let qx = dx.max(0.0);
    let qy = dy.max(0.0);
    dx.max(dy).min(0.0) + (qx * qx + qy * qy).sqrt() - r
}
