//! Win32 native ImageGlass-matched DDS Export & Mipmap Preview window.

use std::path::Path;

use crate::abi::IGStatus;
use crate::config::EncoderConfig;
use crate::dds_encode::SourceDdsMetadata;

pub struct DialogInput<'a> {
    pub rgba: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub preserve_alpha: bool,
    pub has_real_alpha: bool,
    pub host_quality: i32,
    pub source_meta: Option<SourceDdsMetadata>,
    pub dest_path: &'a Path,
    pub host_config_dir: Option<&'a Path>,
    pub initial_config: EncoderConfig,
    pub is_canceled: &'a dyn Fn() -> bool,
}

#[derive(Debug)]
pub enum DialogOutcome {
    Save {
        dds_bytes: Vec<u8>,
        updated_config: Option<EncoderConfig>,
    },
    Canceled,
    Error(IGStatus),
}

pub fn show_export_dialog(input: &DialogInput<'_>) -> DialogOutcome {
    #[cfg(windows)]
    {
        win32_ui::show_export_dialog_win32(input)
    }
    #[cfg(not(windows))]
    {
        let _ = input;
        DialogOutcome::Error(crate::abi::status::UNSUPPORTED)
    }
}

#[cfg(windows)]
mod win32_ui {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Instant;

    use rusty_dds::Dds;
    use windows_sys::core::{BOOL, PCWSTR};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        DeleteDC, DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW, InvalidateRect,
        MonitorFromWindow, ScreenToClient, SelectObject, SetBkMode, SetTextColor, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
        DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT,
        HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_TT_PRECIS, PAINTSTRUCT, SRCCOPY,
        TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::HiDpi::{
        AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, SetThreadDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN,
        VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
        GetClientRect, GetCursorPos, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, LoadCursorW,
        PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetTimer, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage, UnregisterClassW,
        CREATESTRUCTW, CS_DBLCLKS, CW_USEDEFAULT, GWLP_USERDATA, GW_OWNER, HTCLIENT, HWND_TOP,
        IDC_ARROW, IDC_HAND, MINMAXINFO, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SW_HIDE, SW_SHOW, SYSTEM_PARAMETERS_INFO_ACTION, WA_INACTIVE, WM_ACTIVATE,
        WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO,
        WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW,
        WS_CAPTION, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };

    use super::{DialogInput, DialogOutcome};
    use crate::abi::{status, IGStatus};
    use crate::config::{ContainerSetting, EncoderConfig, FormatSetting};
    use crate::dds_encode::{
        decode_mip_rgba8, encode_rgba_with_plan, resolve_encode_plan, EncodePlan,
    };
    use crate::theme::{load_theme, RgbColor, ThemePalette};
    use crate::ui_layout::{
        blend_preview_canvas, container_options, format_options, format_summary_lines,
        mipmap_options, option_label, quality_options, scale_dip, CanvasTarget, ControlId,
        DialogLayout, DialogSettingsState, PreviewZoom, Rect,
    };

    const WM_MOUSELEAVE_CONST: u32 = 0x02A3;
    const WM_APP_ENCODE_DONE: u32 = 0x8001;
    const TIMER_CANCEL_POLL: usize = 1;

    static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);

    fn utf16_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct DpiContextGuard(DPI_AWARENESS_CONTEXT);

    impl DpiContextGuard {
        fn enter_per_monitor_v2() -> Self {
            let prev =
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            Self(prev)
        }
    }

    impl Drop for DpiContextGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    struct DibSurface {
        mem_dc: HDC,
        bitmap: HBITMAP,
        old_obj: HGDIOBJ,
        pixels: *mut u32,
        width: usize,
        height: usize,
    }

    impl DibSurface {
        fn new() -> Self {
            let mem_dc = unsafe { CreateCompatibleDC(null_mut()) };
            Self {
                mem_dc,
                bitmap: null_mut(),
                old_obj: null_mut(),
                pixels: null_mut(),
                width: 0,
                height: 0,
            }
        }

        fn ensure_size(&mut self, w: usize, h: usize) -> bool {
            let w = w.max(1);
            let h = h.max(1);
            if w == self.width && h == self.height && !self.bitmap.is_null() {
                return true;
            }
            self.release_bitmap();

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [unsafe { std::mem::zeroed() }; 1],
            };

            let mut bits: *mut c_void = null_mut();
            let bmp = unsafe {
                CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
            };
            if bmp.is_null() || bits.is_null() || self.mem_dc.is_null() {
                return false;
            }
            let old = unsafe { SelectObject(self.mem_dc, bmp) };
            self.bitmap = bmp;
            self.old_obj = old;
            self.pixels = bits.cast::<u32>();
            self.width = w;
            self.height = h;
            true
        }

        fn as_canvas(&mut self) -> Option<CanvasTarget<'_>> {
            if self.pixels.is_null() || self.width == 0 || self.height == 0 {
                return None;
            }
            let slice =
                unsafe { std::slice::from_raw_parts_mut(self.pixels, self.width * self.height) };
            Some(CanvasTarget {
                pixels: slice,
                width: self.width,
                height: self.height,
            })
        }

        fn release_bitmap(&mut self) {
            if !self.bitmap.is_null() {
                if !self.mem_dc.is_null() && !self.old_obj.is_null() {
                    unsafe {
                        SelectObject(self.mem_dc, self.old_obj);
                    }
                }
                unsafe {
                    DeleteObject(self.bitmap);
                }
                self.bitmap = null_mut();
                self.old_obj = null_mut();
                self.pixels = null_mut();
                self.width = 0;
                self.height = 0;
            }
        }
    }

    impl Drop for DibSurface {
        fn drop(&mut self) {
            self.release_bitmap();
            if !self.mem_dc.is_null() {
                unsafe {
                    DeleteDC(self.mem_dc);
                }
                self.mem_dc = null_mut();
            }
        }
    }

    struct UiFonts {
        dpi: u32,
        heading: HFONT,
        label: HFONT,
        body: HFONT,
        small: HFONT,
    }

    impl UiFonts {
        fn for_dpi(dpi: u32) -> Self {
            let make = |pt_px: i32, weight: u32| -> HFONT {
                let height = -scale_dip(pt_px, dpi);
                let face = utf16_null("Segoe UI Variable Text");
                let font = unsafe {
                    CreateFontW(
                        height,
                        0,
                        0,
                        0,
                        weight as i32,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET as u32,
                        OUT_TT_PRECIS as u32,
                        CLIP_DEFAULT_PRECIS as u32,
                        CLEARTYPE_QUALITY as u32,
                        (DEFAULT_PITCH | FF_SWISS) as u32,
                        face.as_ptr(),
                    )
                };
                if font.is_null() {
                    let fallback = utf16_null("Segoe UI");
                    unsafe {
                        CreateFontW(
                            height,
                            0,
                            0,
                            0,
                            weight as i32,
                            0,
                            0,
                            0,
                            DEFAULT_CHARSET as u32,
                            OUT_TT_PRECIS as u32,
                            CLIP_DEFAULT_PRECIS as u32,
                            CLEARTYPE_QUALITY as u32,
                            (DEFAULT_PITCH | FF_SWISS) as u32,
                            fallback.as_ptr(),
                        )
                    }
                } else {
                    font
                }
            };

            Self {
                dpi,
                heading: make(18, FW_SEMIBOLD),
                label: make(13, FW_SEMIBOLD),
                body: make(13, FW_NORMAL),
                small: make(12, FW_NORMAL),
            }
        }

        fn ensure_dpi(&mut self, dpi: u32) {
            if self.dpi != dpi {
                *self = Self::for_dpi(dpi);
            }
        }
    }

    impl Drop for UiFonts {
        fn drop(&mut self) {
            for f in [self.heading, self.label, self.body, self.small] {
                if !f.is_null() {
                    unsafe {
                        DeleteObject(f);
                    }
                }
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PopupKind {
        Format,
        Container,
        Mipmaps,
        Quality,
    }

    impl PopupKind {
        fn from_control(id: ControlId) -> Option<Self> {
            match id {
                ControlId::FormatDropdown => Some(Self::Format),
                ControlId::ContainerDropdown => Some(Self::Container),
                ControlId::MipmapsDropdown => Some(Self::Mipmaps),
                ControlId::QualityDropdown => Some(Self::Quality),
                _ => None,
            }
        }

        fn to_control(self) -> ControlId {
            match self {
                Self::Format => ControlId::FormatDropdown,
                Self::Container => ControlId::ContainerDropdown,
                Self::Mipmaps => ControlId::MipmapsDropdown,
                Self::Quality => ControlId::QualityDropdown,
            }
        }
    }

    struct PopupMenuState {
        hwnd: HWND,
        dib: DibSurface,
        open_kind: Option<PopupKind>,
        hover_index: Option<usize>,
        items: Vec<(&'static str, bool)>, // (label, selected)
    }

    struct EncodedPreview {
        generation: u64,
        dds: Dds,
        bytes: Vec<u8>,
        mip0: Option<(Vec<u8>, u32, u32)>,
        elapsed_ms: u64,
    }

    enum WorkerOutcome {
        Ready(Box<EncodedPreview>),
        Failed(u64, IGStatus),
    }

    struct EncodeJob {
        generation: u64,
        plan: EncodePlan,
    }

    struct DialogController<'a> {
        input: &'a DialogInput<'a>,
        palette: ThemePalette,
        state: DialogSettingsState,
        plan: EncodePlan,
        layout: DialogLayout,
        dpi: u32,
        fonts: UiFonts,
        main_dib: DibSurface,
        popup: PopupMenuState,
        main_hwnd: HWND,
        hovered: Option<ControlId>,
        pressed: Option<ControlId>,
        tracking_main_leave: bool,
        tracking_popup_leave: bool,
        active_gen: u64,
        job_gen: Arc<AtomicU64>,
        cancel_worker: Arc<AtomicBool>,
        job_tx: Option<mpsc::Sender<EncodeJob>>,
        latest_outcome: Arc<Mutex<Option<WorkerOutcome>>>,
        ready_preview: Option<EncodedPreview>,
        mip_cache: HashMap<u32, (Vec<u8>, u32, u32)>,
        pending_save: bool,
        hwnd_destroyed: bool,
        outcome: Option<DialogOutcome>,
        subtitle_text: String,
    }

    impl<'a> DialogController<'a> {
        fn current_plan_for(&self) -> EncodePlan {
            resolve_encode_plan(
                self.input.width,
                self.input.height,
                self.input.preserve_alpha,
                self.input.host_quality,
                self.input.has_real_alpha,
                self.input.source_meta,
                self.state.to_encoder_config(true),
            )
        }

        fn trigger_encode(&mut self) {
            self.plan = self.current_plan_for();
            self.state.selected_mip = self
                .state
                .selected_mip
                .min(self.plan.mipmap_levels.saturating_sub(1));
            self.mip_cache.clear();
            self.active_gen += 1;
            self.job_gen.store(self.active_gen, Ordering::SeqCst);

            if let Some(tx) = &self.job_tx {
                let _ = tx.send(EncodeJob {
                    generation: self.active_gen,
                    plan: self.plan,
                });
            }
            self.invalidate_main();
        }

        fn invalidate_main(&self) {
            if !self.main_hwnd.is_null() {
                unsafe {
                    InvalidateRect(self.main_hwnd, null(), 0);
                }
            }
        }

        fn invalidate_popup(&self) {
            if !self.popup.hwnd.is_null() && self.popup.open_kind.is_some() {
                unsafe {
                    InvalidateRect(self.popup.hwnd, null(), 0);
                }
            }
        }

        fn finish(&mut self, outcome: DialogOutcome) {
            if self.outcome.is_none() {
                self.outcome = Some(outcome);
            }
            self.cancel_worker.store(true, Ordering::SeqCst);
            self.close_popup();
            unsafe {
                PostQuitMessage(0);
            }
        }

        fn try_complete_save(&mut self) {
            if let Some(preview) = &self.ready_preview {
                if preview.generation == self.active_gen {
                    let bytes = preview.bytes.clone();
                    let updated_config = if self.state.remember_and_skip {
                        Some(self.state.to_encoder_config(false))
                    } else {
                        None
                    };
                    self.finish(DialogOutcome::Save {
                        dds_bytes: bytes,
                        updated_config,
                    });
                    return;
                }
            }
            self.pending_save = true;
            self.invalidate_main();
        }

        fn close_popup(&mut self) {
            if self.popup.open_kind.is_some() {
                self.popup.open_kind = None;
                self.popup.hover_index = None;
                if !self.popup.hwnd.is_null() {
                    unsafe {
                        ShowWindow(self.popup.hwnd, SW_HIDE);
                    }
                }
                self.invalidate_main();
            }
        }

        fn build_popup_items(&self, kind: PopupKind) -> (Vec<(&'static str, bool)>, usize) {
            match kind {
                PopupKind::Format => {
                    let opts = format_options();
                    let sel = opts
                        .iter()
                        .position(|(v, _)| *v == self.state.format)
                        .unwrap_or(0);
                    let list = opts
                        .iter()
                        .map(|(v, lbl)| (*lbl, *v == self.state.format))
                        .collect();
                    (list, sel)
                }
                PopupKind::Container => {
                    let opts = container_options();
                    let cur = self.state.effective_container();
                    let sel = opts.iter().position(|(v, _)| *v == cur).unwrap_or(0);
                    let list = opts.iter().map(|(v, lbl)| (*lbl, *v == cur)).collect();
                    (list, sel)
                }
                PopupKind::Mipmaps => {
                    let opts = mipmap_options();
                    let sel = opts
                        .iter()
                        .position(|(v, _)| *v == self.state.mipmaps)
                        .unwrap_or(0);
                    let list = opts
                        .iter()
                        .map(|(v, lbl)| (*lbl, *v == self.state.mipmaps))
                        .collect();
                    (list, sel)
                }
                PopupKind::Quality => {
                    let opts = quality_options();
                    let sel = opts
                        .iter()
                        .position(|(v, _)| *v == self.state.quality)
                        .unwrap_or(0);
                    let list = opts
                        .iter()
                        .map(|(v, lbl)| (*lbl, *v == self.state.quality))
                        .collect();
                    (list, sel)
                }
            }
        }

        fn toggle_dropdown(&mut self, kind: PopupKind) {
            if self.popup.open_kind == Some(kind) {
                self.close_popup();
                return;
            }
            if kind == PopupKind::Container && !self.state.is_container_enabled() {
                return;
            }
            if self.popup.hwnd.is_null() {
                return;
            }

            let anchor = self.layout.rect_for(kind.to_control());
            let (items, sel_idx) = self.build_popup_items(kind);
            let row_h = scale_dip(32, self.dpi);
            let pad = scale_dip(4, self.dpi);
            let popup_w = anchor.w.max(scale_dip(220, self.dpi));
            let popup_h = (items.len() as i32) * row_h + 2 * pad;

            let mut top_left = POINT {
                x: anchor.x,
                y: anchor.y,
            };
            let mut bot_left = POINT {
                x: anchor.x,
                y: anchor.y + anchor.h,
            };
            unsafe {
                ClientToScreen(self.main_hwnd, &mut top_left);
                ClientToScreen(self.main_hwnd, &mut bot_left);
            }

            let work = work_area_for(self.main_hwnd);
            let gap = scale_dip(4, self.dpi);
            let px = top_left
                .x
                .clamp(work.left + 4, (work.right - popup_w - 4).max(work.left));
            let py = if bot_left.y + gap + popup_h <= work.bottom - 4 {
                bot_left.y + gap
            } else {
                (top_left.y - gap - popup_h).max(work.top + 4)
            };

            self.popup.items = items;
            self.popup.open_kind = Some(kind);
            self.popup.hover_index = Some(sel_idx);

            unsafe {
                SetWindowPos(
                    self.popup.hwnd,
                    HWND_TOP,
                    px,
                    py,
                    popup_w,
                    popup_h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            self.invalidate_popup();
            self.invalidate_main();
        }

        fn apply_popup_selection(&mut self, index: usize) {
            let Some(kind) = self.popup.open_kind else {
                return;
            };
            let mut changed = false;
            match kind {
                PopupKind::Format => {
                    if let Some((val, _)) = format_options().get(index) {
                        if self.state.format != *val {
                            self.state.format = *val;
                            if *val == FormatSetting::Bc7 {
                                self.state.container = ContainerSetting::Dx10;
                            } else if self.state.container == ContainerSetting::Dx10
                                && matches!(
                                    self.input.source_meta,
                                    Some(meta) if meta.container == crate::dds_encode::ContainerKind::D3d9
                                )
                            {
                                self.state.container = ContainerSetting::D3d9;
                            }
                            changed = true;
                        }
                    }
                }
                PopupKind::Container => {
                    if let Some((val, _)) = container_options().get(index) {
                        if self.state.container != *val {
                            self.state.container = *val;
                            changed = true;
                        }
                    }
                }
                PopupKind::Mipmaps => {
                    if let Some((val, _)) = mipmap_options().get(index) {
                        if self.state.mipmaps != *val {
                            self.state.mipmaps = *val;
                            changed = true;
                        }
                    }
                }
                PopupKind::Quality => {
                    if let Some((val, _)) = quality_options().get(index) {
                        if self.state.quality != *val {
                            self.state.quality = *val;
                            changed = true;
                        }
                    }
                }
            }
            self.close_popup();
            if changed {
                self.pending_save = false;
                self.trigger_encode();
            }
        }

        fn reset_to_auto(&mut self) {
            let auto_plan = resolve_encode_plan(
                self.input.width,
                self.input.height,
                self.input.preserve_alpha,
                self.input.host_quality,
                self.input.has_real_alpha,
                self.input.source_meta,
                EncoderConfig::default(),
            );
            let keep_checker = self.state.show_checkerboard;
            let keep_zoom = self.state.zoom;
            let keep_rem = self.state.remember_and_skip;
            self.state =
                DialogSettingsState::from_resolved(auto_plan, self.input.initial_config, keep_checker);
            self.state.zoom = keep_zoom;
            self.state.remember_and_skip = keep_rem;
            self.pending_save = false;
            self.trigger_encode();
        }

        fn step_mip(&mut self, delta: i32) {
            let max_mip = self.plan.mipmap_levels.saturating_sub(1) as i32;
            let next = (self.state.selected_mip as i32 + delta).clamp(0, max_mip) as u32;
            if next != self.state.selected_mip {
                self.state.selected_mip = next;
                self.invalidate_main();
            }
        }

        fn handle_control_click(&mut self, id: ControlId) {
            match id {
                ControlId::FormatDropdown
                | ControlId::ContainerDropdown
                | ControlId::MipmapsDropdown
                | ControlId::QualityDropdown => {
                    if let Some(kind) = PopupKind::from_control(id) {
                        self.toggle_dropdown(kind);
                    }
                }
                ControlId::PrevMipBtn => {
                    self.close_popup();
                    self.step_mip(-1);
                }
                ControlId::NextMipBtn => {
                    self.close_popup();
                    self.step_mip(1);
                }
                ControlId::CheckerboardBtn => {
                    self.close_popup();
                    self.state.show_checkerboard = !self.state.show_checkerboard;
                    self.invalidate_main();
                }
                ControlId::ZoomToggleBtn => {
                    self.close_popup();
                    self.state.zoom = match self.state.zoom {
                        PreviewZoom::Fit => PreviewZoom::Actual,
                        PreviewZoom::Actual => PreviewZoom::Fit,
                    };
                    self.invalidate_main();
                }
                ControlId::RememberSkipCheck => {
                    self.close_popup();
                    self.state.remember_and_skip = !self.state.remember_and_skip;
                    self.invalidate_main();
                }
                ControlId::ResetAutoBtn => {
                    self.close_popup();
                    self.reset_to_auto();
                }
                ControlId::SaveBtn => {
                    self.close_popup();
                    self.try_complete_save();
                }
                ControlId::CancelBtn => {
                    self.finish(DialogOutcome::Canceled);
                }
            }
        }

        fn ensure_selected_mip_cached(&mut self) {
            let mip_idx = self.state.selected_mip;
            let encoded_ready = self
                .ready_preview
                .as_ref()
                .is_some_and(|p| p.generation == self.active_gen);

            if encoded_ready && !self.mip_cache.contains_key(&mip_idx) {
                if let Some(preview) = &self.ready_preview {
                    if mip_idx == 0 {
                        if let Some(m0) = &preview.mip0 {
                            self.mip_cache.insert(0, m0.clone());
                        }
                    } else if let Some(decoded) = decode_mip_rgba8(&preview.dds, mip_idx) {
                        self.mip_cache.insert(mip_idx, decoded);
                    }
                }
            }
        }

        fn button_colors(&self, id: ControlId, enabled: bool) -> (RgbColor, RgbColor, Option<RgbColor>) {
            if !enabled {
                return (self.palette.control_disabled, self.palette.border, None);
            }
            let is_pressed = self.pressed == Some(id);
            let is_hover = self.hovered == Some(id);
            let is_dropdown_open = PopupKind::from_control(id)
                .is_some_and(|k| self.popup.open_kind == Some(k));

            let bg = if is_pressed {
                self.palette.control_pressed
            } else if is_hover || is_dropdown_open {
                self.palette.control_hover
            } else {
                self.palette.control_bg
            };
            (bg, self.palette.border, Some(self.palette.border_bottom))
        }

        fn render_main(&mut self) {
            let cw = self.layout.width.max(1) as usize;
            let ch = self.layout.height.max(1) as usize;
            if !self.main_dib.ensure_size(cw, ch) {
                return;
            }
            self.fonts.ensure_dpi(self.dpi);

            let rad_ctrl = scale_dip(7, self.dpi) as f32;
            let rad_card = scale_dip(10, self.dpi) as f32;

            // Ensure current mip is decoded before borrowing dib pixels mutably
            let encoded_ready = self
                .ready_preview
                .as_ref()
                .is_some_and(|p| p.generation == self.active_gen);
            let output_stats = self
                .ready_preview
                .as_ref()
                .filter(|p| p.generation == self.active_gen)
                .map(|p| (p.bytes.len(), p.elapsed_ms));

            // Populate mip_cache before borrowing palette/surface
            self.ensure_selected_mip_cached();
            let mip_slice_owned = self.mip_cache.get(&self.state.selected_mip);

            let cont_enabled = self.state.is_container_enabled();
            let fmt_btn = self.button_colors(ControlId::FormatDropdown, true);
            let cont_btn = self.button_colors(ControlId::ContainerDropdown, cont_enabled);
            let mip_btn = self.button_colors(ControlId::MipmapsDropdown, true);
            let qual_btn = self.button_colors(ControlId::QualityDropdown, true);
            let prev_btn = self.button_colors(
                ControlId::PrevMipBtn,
                self.state.selected_mip > 0,
            );
            let next_btn = self.button_colors(
                ControlId::NextMipBtn,
                self.state.selected_mip + 1 < self.plan.mipmap_levels,
            );
            let chk_btn = self.button_colors(ControlId::CheckerboardBtn, true);
            let zoom_btn = self.button_colors(ControlId::ZoomToggleBtn, true);
            let reset_btn = self.button_colors(ControlId::ResetAutoBtn, true);
            let cancel_btn = self.button_colors(ControlId::CancelBtn, true);

            let save_bg = if self.pressed == Some(ControlId::SaveBtn) {
                self.palette.accent_pressed
            } else if self.hovered == Some(ControlId::SaveBtn) {
                self.palette.accent_hover
            } else {
                self.palette.accent
            };

            let lay = self.layout;
            let pal = self.palette;
            let dpi = self.dpi;

            {
                let Some(mut canvas) = self.main_dib.as_canvas() else {
                    return;
                };

                // Base window & footer surfaces
                canvas.fill_rect(Rect::new(0, 0, lay.width, lay.footer.y), pal.window_bg);
                canvas.fill_rect(
                    Rect::new(lay.left_pane.w, 0, 1, lay.footer.y),
                    pal.border,
                );
                canvas.fill_rect(lay.footer, pal.footer_bg);
                canvas.fill_rect(Rect::new(0, lay.footer.y, lay.width, 1), pal.footer_border);

                // Dropdown controls & card
                for (rect, colors) in [
                    (lay.format_box, fmt_btn),
                    (lay.container_box, cont_btn),
                    (lay.mipmaps_box, mip_btn),
                    (lay.quality_box, qual_btn),
                ] {
                    canvas.draw_fluent_control(rect, rad_ctrl, colors.0, colors.1, colors.2);
                    let chev = Rect::new(rect.x + rect.w - scale_dip(28, dpi), rect.y, scale_dip(22, dpi), rect.h);
                    canvas.draw_chevron_down(
                        chev,
                        if colors.2.is_some() { pal.text_secondary } else { pal.text_disabled },
                        dpi,
                    );
                }

                // Summary card
                canvas.draw_fluent_control(
                    lay.summary_card,
                    rad_card,
                    pal.card_bg,
                    pal.border,
                    None,
                );

                // Preview bar controls
                canvas.draw_fluent_control(lay.prev_mip_btn, rad_ctrl, prev_btn.0, prev_btn.1, prev_btn.2);
                canvas.draw_chevron_lr(
                    lay.prev_mip_btn,
                    true,
                    if self.state.selected_mip > 0 { pal.text_primary } else { pal.text_disabled },
                    dpi,
                );
                canvas.draw_fluent_control(lay.mip_label, rad_ctrl, pal.card_bg, pal.border, None);
                canvas.draw_fluent_control(lay.next_mip_btn, rad_ctrl, next_btn.0, next_btn.1, next_btn.2);
                canvas.draw_chevron_lr(
                    lay.next_mip_btn,
                    false,
                    if self.state.selected_mip + 1 < self.plan.mipmap_levels {
                        pal.text_primary
                    } else {
                        pal.text_disabled
                    },
                    dpi,
                );

                let chk_fill = if self.state.show_checkerboard {
                    pal.accent.lerp(pal.control_bg, 0.72)
                } else {
                    chk_btn.0
                };
                let chk_border = if self.state.show_checkerboard {
                    pal.accent
                } else {
                    chk_btn.1
                };
                canvas.draw_fluent_control(lay.checkerboard_btn, rad_ctrl, chk_fill, chk_border, chk_btn.2);
                canvas.draw_fluent_control(lay.zoom_btn, rad_ctrl, zoom_btn.0, zoom_btn.1, zoom_btn.2);

                // Preview canvas
                let inner_canvas = lay.preview_canvas.inset(1, 1);
                let mip_arg = if let Some((buf, w, h)) = mip_slice_owned {
                    Some((buf.as_slice(), *w, *h))
                } else if !encoded_ready && self.state.selected_mip == 0 {
                    Some((self.input.rgba, self.input.width, self.input.height))
                } else {
                    None
                };
                blend_preview_canvas(
                    canvas.pixels,
                    canvas.width,
                    canvas.height,
                    inner_canvas,
                    mip_arg,
                    &pal,
                    self.state.show_checkerboard,
                    self.state.zoom,
                );
                canvas.stroke_rounded_rect(lay.preview_canvas, 4.0, 1.0, pal.border);

                // Remember checkbox box
                let cb_size = scale_dip(18, dpi);
                let cb_rect = Rect::new(
                    lay.remember_check.x,
                    lay.remember_check.y + (lay.remember_check.h - cb_size) / 2,
                    cb_size,
                    cb_size,
                );
                if self.state.remember_and_skip {
                    canvas.fill_rounded_rect(cb_rect, scale_dip(4, dpi) as f32, pal.accent);
                    canvas.draw_checkmark(cb_rect, pal.accent_text, dpi);
                } else {
                    let cb_bg = if self.hovered == Some(ControlId::RememberSkipCheck) {
                        pal.control_hover
                    } else {
                        pal.control_bg
                    };
                    canvas.draw_fluent_control(
                        cb_rect,
                        scale_dip(4, dpi) as f32,
                        cb_bg,
                        pal.text_secondary,
                        None,
                    );
                }

                // Footer buttons
                canvas.draw_fluent_control(lay.reset_btn, rad_ctrl, reset_btn.0, reset_btn.1, reset_btn.2);
                canvas.draw_fluent_control(lay.save_btn, rad_ctrl, save_bg, save_bg, None);
                canvas.draw_fluent_control(lay.cancel_btn, rad_ctrl, cancel_btn.0, cancel_btn.1, cancel_btn.2);
            }

            // GDI ClearType text pass directly over DIB DC
            let hdc = self.main_dib.mem_dc;
            let text_pad = scale_dip(11, dpi);
            let right_text_pad = scale_dip(28, dpi);

            draw_text_w(
                hdc,
                self.fonts.heading,
                lay.heading,
                "Export DDS Texture",
                pal.text_primary,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.subtitle,
                &self.subtitle_text,
                pal.text_secondary,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            let fmt_text = option_label(format_options(), self.state.format);
            let cont_text = option_label(container_options(), self.state.effective_container());
            let mip_text = option_label(mipmap_options(), self.state.mipmaps);
            let qual_text = option_label(quality_options(), self.state.quality);

            for (lbl_rect, lbl, val_rect, val, enabled) in [
                (lay.format_label, "Texture Format", lay.format_box, fmt_text, true),
                (
                    lay.container_label,
                    "Header Container",
                    lay.container_box,
                    cont_text,
                    cont_enabled,
                ),
                (lay.mipmaps_label, "Mipmaps", lay.mipmaps_box, mip_text, true),
                (lay.quality_label, "Encoder Quality", lay.quality_box, qual_text, true),
            ] {
                draw_text_w(
                    hdc,
                    self.fonts.label,
                    lbl_rect,
                    lbl,
                    pal.text_primary,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                let val_rect_in = Rect::new(
                    val_rect.x + text_pad,
                    val_rect.y,
                    (val_rect.w - text_pad - right_text_pad).max(10),
                    val_rect.h,
                );
                draw_text_w(
                    hdc,
                    self.fonts.body,
                    val_rect_in,
                    val,
                    if enabled { pal.text_primary } else { pal.text_disabled },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }

            // Summary card text lines
            let lines = format_summary_lines(
                self.input.width,
                self.input.height,
                self.input.has_real_alpha && self.input.preserve_alpha,
                self.plan,
                output_stats.map(|(b, _)| b),
                output_stats.map(|(_, ms)| ms),
            );
            let card_in = lay.summary_card.inset(scale_dip(14, dpi), scale_dip(10, dpi));
            let line_h = ((card_in.h - scale_dip(4, dpi)) / 4).max(scale_dip(17, dpi));
            for (idx, line) in lines.iter().enumerate() {
                let row_rect = Rect::new(
                    card_in.x,
                    card_in.y + (idx as i32) * line_h,
                    card_in.w,
                    line_h,
                );
                let col = if idx == 0 { pal.text_primary } else { pal.text_secondary };
                draw_text_w(
                    hdc,
                    self.fonts.small,
                    row_rect,
                    line,
                    col,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }

            // Preview bar labels
            let (mw, mh) = mip_dims(self.input.width, self.input.height, self.state.selected_mip);
            let mip_str = format!("Mip {} ({mw}×{mh})", self.state.selected_mip);
            draw_text_w(
                hdc,
                self.fonts.body,
                lay.mip_label.inset(scale_dip(6, dpi), 0),
                &mip_str,
                pal.text_primary,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.checkerboard_btn,
                "Checkerboard",
                if self.state.show_checkerboard { pal.text_primary } else { pal.text_secondary },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let zoom_lbl = match self.state.zoom {
                PreviewZoom::Fit => "Zoom: Fit",
                PreviewZoom::Actual => "Zoom: 1:1",
            };
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.zoom_btn,
                zoom_lbl,
                pal.text_primary,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            // Preview status strip
            let status_msg = if encoded_ready {
                let (bytes, ms) = output_stats.unwrap_or((0, 0));
                format!(
                    "Live compressed preview · Showing Mip {} of {} ({mw}×{mh}) · {} · {ms} ms",
                    self.state.selected_mip + 1,
                    self.plan.mipmap_levels,
                    crate::ui_layout::format_byte_size(bytes)
                )
            } else {
                "Encoding compressed preview on background thread...".to_string()
            };
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.preview_status,
                &status_msg,
                pal.text_secondary,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Footer text
            let cb_text_rect = Rect::new(
                lay.remember_check.x + scale_dip(26, dpi),
                lay.remember_check.y,
                (lay.remember_check.w - scale_dip(26, dpi)).max(20),
                lay.remember_check.h,
            );
            draw_text_w(
                hdc,
                self.fonts.small,
                cb_text_rect,
                "Remember settings & skip dialog next time",
                pal.text_secondary,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            draw_text_w(
                hdc,
                self.fonts.body,
                lay.reset_btn,
                "Reset to Auto",
                pal.text_primary,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let save_lbl = if self.pending_save { "Encoding..." } else { "Save" };
            draw_text_w(
                hdc,
                self.fonts.label,
                lay.save_btn,
                save_lbl,
                pal.accent_text,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            draw_text_w(
                hdc,
                self.fonts.body,
                lay.cancel_btn,
                "Cancel",
                pal.text_primary,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }

        fn render_popup(&mut self, pw: i32, ph: i32) {
            if pw <= 0 || ph <= 0 {
                return;
            }
            if !self.popup.dib.ensure_size(pw as usize, ph as usize) {
                return;
            }
            let dpi = self.dpi;
            let row_h = scale_dip(32, dpi);
            let pad = scale_dip(4, dpi);
            let rad_item = scale_dip(5, dpi) as f32;
            let pal = self.palette;

            {
                let Some(mut canvas) = self.popup.dib.as_canvas() else {
                    return;
                };
                let full = Rect::new(0, 0, pw, ph);
                canvas.fill_rect(full, pal.card_bg);
                canvas.stroke_rounded_rect(full, scale_dip(8, dpi) as f32, 1.0, pal.border);

                for (i, (_, is_sel)) in self.popup.items.iter().enumerate() {
                    let item_rect = Rect::new(
                        pad,
                        pad + (i as i32) * row_h,
                        (pw - 2 * pad).max(10),
                        row_h,
                    );
                    let is_hover = self.popup.hover_index == Some(i);
                    if is_hover {
                        canvas.fill_rounded_rect(item_rect, rad_item, pal.control_hover);
                    } else if *is_sel {
                        canvas.fill_rounded_rect(
                            item_rect,
                            rad_item,
                            pal.card_bg.lerp(pal.control_hover, 0.45),
                        );
                    }

                    if *is_sel {
                        let pill_h = scale_dip(16, dpi);
                        let pill_w = scale_dip(3, dpi).max(2);
                        let pill = Rect::new(
                            item_rect.x + scale_dip(3, dpi),
                            item_rect.y + (item_rect.h - pill_h) / 2,
                            pill_w,
                            pill_h,
                        );
                        canvas.fill_rounded_rect(pill, 1.5, pal.accent);
                    }
                }
            }

            let hdc = self.popup.dib.mem_dc;
            let text_left = pad + scale_dip(12, dpi);
            for (i, (label, _)) in self.popup.items.iter().enumerate() {
                let text_rect = Rect::new(
                    text_left,
                    pad + (i as i32) * row_h,
                    (pw - text_left - pad).max(10),
                    row_h,
                );
                draw_text_w(
                    hdc,
                    self.fonts.body,
                    text_rect,
                    label,
                    pal.text_primary,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
    }

    fn mip_dims(w: u32, h: u32, mip: u32) -> (u32, u32) {
        let mw = (w >> mip.min(31)).max(1);
        let mh = (h >> mip.min(31)).max(1);
        (mw, mh)
    }

    fn draw_text_w(hdc: HDC, font: HFONT, rect: Rect, text: &str, color: RgbColor, flags: u32) {
        if hdc.is_null() || rect.w <= 0 || rect.h <= 0 || text.is_empty() {
            return;
        }
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT {
            left: rect.x,
            top: rect.y,
            right: rect.x + rect.w,
            bottom: rect.y + rect.h,
        };
        unsafe {
            let prev = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, color.to_colorref());
            DrawTextW(hdc, utf16.as_ptr(), utf16.len() as i32, &mut r, flags);
            SelectObject(hdc, prev);
        }
    }

    fn apply_dwm_chrome(hwnd: HWND, palette: &ThemePalette) {
        let dark_val: BOOL = i32::from(palette.is_dark);
        let corner_val = DWMWCP_ROUND;
        let caption_col = palette.window_bg.to_colorref();
        let text_col = palette.text_primary.to_colorref();

        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&dark_val as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR as u32,
                (&caption_col as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR as u32,
                (&text_col as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    fn work_area_for(hwnd: HWND) -> RECT {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            dwFlags: 0,
        };
        if !hwnd.is_null() {
            let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            if !hmon.is_null() && unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
                return mi.rcWork;
            }
        }
        let mut work = mi.rcWork;
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA as SYSTEM_PARAMETERS_INFO_ACTION,
                0,
                (&mut work as *mut RECT).cast(),
                0,
            );
        }
        work
    }

    struct EnumOwnerData {
        pid: u32,
        best_hwnd: HWND,
        best_area: i64,
    }

    unsafe extern "system" fn enum_owner_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let data = &mut *(lparam as *mut EnumOwnerData);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid != data.pid || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        if !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0 {
            return 1;
        }
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rc) != 0 {
            let area = (rc.right - rc.left) as i64 * (rc.bottom - rc.top) as i64;
            if area > data.best_area {
                data.best_area = area;
                data.best_hwnd = hwnd;
            }
        }
        1
    }

    fn find_host_owner_hwnd() -> HWND {
        let mut state = EnumOwnerData {
            pid: unsafe { GetCurrentProcessId() },
            best_hwnd: null_mut(),
            best_area: 0,
        };
        unsafe {
            EnumWindows(Some(enum_owner_proc), (&mut state as *mut EnumOwnerData) as LPARAM);
        }
        state.best_hwnd
    }

    fn signed_xy(lparam: LPARAM) -> (i32, i32) {
        let x = (lparam & 0xFFFF) as i16 as i32;
        let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
        (x, y)
    }

    unsafe fn track_leave(hwnd: HWND, tracking: &mut bool) {
        if !*tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if TrackMouseEvent(&mut tme) != 0 {
                *tracking = true;
            }
        }
    }

    unsafe extern "system" fn main_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return 1;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogController<'static>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ctrl = &mut *ptr;

        match msg {
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_ERASEBKGND => 1,
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = scale_dip(700, ctrl.dpi);
                mmi.ptMinTrackSize.y = scale_dip(500, ctrl.dpi);
                0
            }
            WM_SIZE => {
                let w = (lparam & 0xFFFF) as i32;
                let h = ((lparam >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    ctrl.close_popup();
                    ctrl.layout = DialogLayout::compute(w, h, ctrl.dpi);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 96 {
                    ctrl.dpi = new_dpi;
                    let suggested = &*(lparam as *const RECT);
                    ctrl.close_popup();
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOACTIVATE,
                    );
                    let mut cr = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    GetClientRect(hwnd, &mut cr);
                    ctrl.layout = DialogLayout::compute(cr.right, cr.bottom, ctrl.dpi);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_PAINT => {
                ctrl.render_main();
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_null() && !ctrl.main_dib.mem_dc.is_null() {
                    BitBlt(
                        hdc,
                        0,
                        0,
                        ctrl.layout.width,
                        ctrl.layout.height,
                        ctrl.main_dib.mem_dc,
                        0,
                        0,
                        SRCCOPY,
                    );
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_SETCURSOR => {
                if (lparam & 0xFFFF) as u32 == HTCLIENT {
                    let mut pt = POINT { x: 0, y: 0 };
                    if GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 {
                        let hit = ctrl
                            .layout
                            .hit_test(pt.x, pt.y, ctrl.state.is_container_enabled());
                        let cursor = if hit.is_some() { IDC_HAND } else { IDC_ARROW };
                        SetCursor(LoadCursorW(null_mut(), cursor));
                        return 1;
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd, &mut ctrl.tracking_main_leave);
                let (x, y) = signed_xy(lparam);
                let next_hover = ctrl
                    .layout
                    .hit_test(x, y, ctrl.state.is_container_enabled());
                if next_hover != ctrl.hovered {
                    ctrl.hovered = next_hover;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSELEAVE_CONST => {
                ctrl.tracking_main_leave = false;
                if ctrl.hovered.is_some() {
                    ctrl.hovered = None;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = signed_xy(lparam);
                let hit = ctrl
                    .layout
                    .hit_test(x, y, ctrl.state.is_container_enabled());
                if let Some(id) = hit {
                    ctrl.pressed = Some(id);
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    ctrl.close_popup();
                }
                0
            }
            WM_LBUTTONUP => {
                let was_pressed = ctrl.pressed.take();
                ReleaseCapture();
                let (x, y) = signed_xy(lparam);
                let hit = ctrl
                    .layout
                    .hit_test(x, y, ctrl.state.is_container_enabled());
                if let (Some(p_id), Some(h_id)) = (was_pressed, hit) {
                    if p_id == h_id {
                        ctrl.handle_control_click(p_id);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_CAPTURECHANGED => {
                if ctrl.pressed.is_some() {
                    ctrl.pressed = None;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as i16;
                let mut pt = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut pt) != 0
                    && ScreenToClient(hwnd, &mut pt) != 0
                    && ctrl.layout.preview_canvas.contains(pt.x, pt.y)
                {
                    if delta < 0 {
                        ctrl.step_mip(1);
                    } else if delta > 0 {
                        ctrl.step_mip(-1);
                    }
                }
                0
            }
            WM_KEYDOWN => {
                let vk = (wparam & 0xFFFF) as u16;
                if ctrl.popup.open_kind.is_some() {
                    let count = ctrl.popup.items.len();
                    match vk {
                        VK_ESCAPE => ctrl.close_popup(),
                        VK_UP if count > 0 => {
                            let next = match ctrl.popup.hover_index {
                                Some(i) if i > 0 => i - 1,
                                _ => count - 1,
                            };
                            ctrl.popup.hover_index = Some(next);
                            ctrl.invalidate_popup();
                        }
                        VK_DOWN if count > 0 => {
                            let next = match ctrl.popup.hover_index {
                                Some(i) => (i + 1) % count,
                                None => 0,
                            };
                            ctrl.popup.hover_index = Some(next);
                            ctrl.invalidate_popup();
                        }
                        VK_RETURN | VK_SPACE => {
                            if let Some(i) = ctrl.popup.hover_index {
                                ctrl.apply_popup_selection(i);
                            }
                        }
                        _ => {}
                    }
                    return 0;
                }

                match vk {
                    VK_ESCAPE => ctrl.finish(DialogOutcome::Canceled),
                    VK_RETURN => ctrl.try_complete_save(),
                    VK_LEFT => ctrl.step_mip(-1),
                    VK_RIGHT => ctrl.step_mip(1),
                    _ => {}
                }
                0
            }
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                    ctrl.close_popup();
                }
                0
            }
            WM_KILLFOCUS => {
                ctrl.close_popup();
                0
            }
            WM_APP_ENCODE_DONE => {
                let latest = ctrl.latest_outcome.lock().ok().and_then(|mut g| g.take());
                match latest {
                    Some(WorkerOutcome::Ready(preview)) if preview.generation == ctrl.active_gen => {
                        ctrl.mip_cache.clear();
                        ctrl.ready_preview = Some(*preview);
                        if ctrl.pending_save {
                            ctrl.try_complete_save();
                        } else {
                            ctrl.invalidate_main();
                        }
                    }
                    Some(WorkerOutcome::Failed(gen, st)) if gen == ctrl.active_gen => {
                        ctrl.finish(DialogOutcome::Error(st));
                    }
                    _ => {}
                }
                0
            }
            WM_TIMER => {
                if wparam == TIMER_CANCEL_POLL && (ctrl.input.is_canceled)() {
                    ctrl.finish(DialogOutcome::Canceled);
                }
                0
            }
            WM_DESTROY => {
                ctrl.hwnd_destroyed = true;
                ctrl.finish(DialogOutcome::Canceled);
                0
            }
            WM_CLOSE => {
                ctrl.finish(DialogOutcome::Canceled);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe extern "system" fn popup_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return 1;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogController<'static>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ctrl = &mut *ptr;

        match msg {
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut cr = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut cr);
                ctrl.render_popup(cr.right, cr.bottom);
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_null() && !ctrl.popup.dib.mem_dc.is_null() {
                    BitBlt(hdc, 0, 0, cr.right, cr.bottom, ctrl.popup.dib.mem_dc, 0, 0, SRCCOPY);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd, &mut ctrl.tracking_popup_leave);
                let (_x, y) = signed_xy(lparam);
                let pad = scale_dip(4, ctrl.dpi);
                let row_h = scale_dip(32, ctrl.dpi).max(1);
                let idx = if y >= pad {
                    let row = ((y - pad) / row_h) as usize;
                    if row < ctrl.popup.items.len() {
                        Some(row)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if idx != ctrl.popup.hover_index {
                    ctrl.popup.hover_index = idx;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSELEAVE_CONST => {
                ctrl.tracking_popup_leave = false;
                if ctrl.popup.hover_index.is_some() {
                    ctrl.popup.hover_index = None;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let (_x, y) = signed_xy(lparam);
                let pad = scale_dip(4, ctrl.dpi);
                let row_h = scale_dip(32, ctrl.dpi).max(1);
                if y >= pad {
                    let row = ((y - pad) / row_h) as usize;
                    if row < ctrl.popup.items.len() {
                        ctrl.apply_popup_selection(row);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn current_module_instance() -> *mut c_void {
        let mut hmod = null_mut();
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                main_wnd_proc as *const c_void as PCWSTR,
                &mut hmod,
            );
        }
        hmod
    }

    pub fn show_export_dialog_win32(input: &DialogInput<'_>) -> DialogOutcome {
        if (input.is_canceled)() {
            return DialogOutcome::Canceled;
        }
        let expected_bytes = (input.width as usize)
            .saturating_mul(input.height as usize)
            .saturating_mul(4);
        if input.width == 0 || input.height == 0 || input.rgba.len() < expected_bytes {
            return DialogOutcome::Error(status::INVALID_ARG);
        }

        let _dpi_guard = DpiContextGuard::enter_per_monitor_v2();
        let owner_hwnd = find_host_owner_hwnd();
        let initial_dpi = {
            let d = if !owner_hwnd.is_null() {
                unsafe { GetDpiForWindow(owner_hwnd) }
            } else {
                unsafe { GetDpiForSystem() }
            };
            if d >= 96 { d } else { 96 }
        };

        let palette = load_theme(input.host_config_dir);
        let initial_plan = resolve_encode_plan(
            input.width,
            input.height,
            input.preserve_alpha,
            input.host_quality,
            input.has_real_alpha,
            input.source_meta,
            input.initial_config,
        );
        let default_checker = input.has_real_alpha && input.preserve_alpha;
        let state = DialogSettingsState::from_resolved(
            initial_plan,
            input.initial_config,
            default_checker,
        );

        let file_name = input
            .dest_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("output.dds");
        let subtitle_text = format!(
            "{}×{} px · {} · Rusty DDS",
            input.width,
            input.height,
            if input.has_real_alpha && input.preserve_alpha {
                "Alpha channel"
            } else {
                "Opaque RGB"
            }
        );

        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let main_cls_w = utf16_null(&format!("IgRustyDdsDialog_{seq}"));
        let popup_cls_w = utf16_null(&format!("IgRustyDdsPopup_{seq}"));
        let hinst = current_module_instance();

        let main_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(main_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: main_cls_w.as_ptr(),
            hIconSm: null_mut(),
        };
        if unsafe { RegisterClassExW(&main_wc) } == 0 {
            return DialogOutcome::Error(status::INTERNAL);
        }

        let popup_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(popup_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: popup_cls_w.as_ptr(),
            hIconSm: null_mut(),
        };
        let popup_registered = unsafe { RegisterClassExW(&popup_wc) } != 0;

        let base_w = scale_dip(940, initial_dpi);
        let base_h = scale_dip(632, initial_dpi);
        let style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_THICKFRAME
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_CLIPCHILDREN;

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: base_w,
            bottom: base_h,
        };
        unsafe {
            AdjustWindowRectExForDpi(&mut win_rect, style, 0, 0, initial_dpi);
        }
        let work = work_area_for(owner_hwnd);
        let work_w = (work.right - work.left - 32).max(400);
        let work_h = (work.bottom - work.top - 32).max(320);
        let outer_w = (win_rect.right - win_rect.left).min(work_w);
        let outer_h = (win_rect.bottom - win_rect.top).min(work_h);

        let (center_x, center_y) = {
            let mut ref_rect = work;
            if !owner_hwnd.is_null() {
                unsafe {
                    GetWindowRect(owner_hwnd, &mut ref_rect);
                }
            }
            let cx = ref_rect.left + ((ref_rect.right - ref_rect.left) - outer_w) / 2;
            let cy = ref_rect.top + ((ref_rect.bottom - ref_rect.top) - outer_h) / 2;
            (
                cx.clamp(work.left, (work.right - outer_w).max(work.left)),
                cy.clamp(work.top, (work.bottom - outer_h).max(work.top)),
            )
        };

        let (job_tx, job_rx) = mpsc::channel::<EncodeJob>();
        let job_gen = Arc::new(AtomicU64::new(1));
        let cancel_worker = Arc::new(AtomicBool::new(false));
        let latest_outcome: Arc<Mutex<Option<WorkerOutcome>>> = Arc::new(Mutex::new(None));

        let mut controller = DialogController {
            input,
            palette,
            state,
            plan: initial_plan,
            layout: DialogLayout::compute(base_w, base_h, initial_dpi),
            dpi: initial_dpi,
            fonts: UiFonts::for_dpi(initial_dpi),
            main_dib: DibSurface::new(),
            popup: PopupMenuState {
                hwnd: null_mut(),
                dib: DibSurface::new(),
                open_kind: None,
                hover_index: None,
                items: Vec::new(),
            },
            main_hwnd: null_mut(),
            hovered: None,
            pressed: None,
            tracking_main_leave: false,
            tracking_popup_leave: false,
            active_gen: 1,
            job_gen: Arc::clone(&job_gen),
            cancel_worker: Arc::clone(&cancel_worker),
            job_tx: Some(job_tx),
            latest_outcome: Arc::clone(&latest_outcome),
            ready_preview: None,
            mip_cache: HashMap::new(),
            pending_save: false,
            hwnd_destroyed: false,
            outcome: None,
            subtitle_text,
        };

        let title_w = utf16_null(&format!("Save DDS — {file_name}"));
        let ctrl_ptr = (&mut controller as *mut DialogController<'_>).cast::<c_void>();
        let main_hwnd = unsafe {
            CreateWindowExW(
                0,
                main_cls_w.as_ptr(),
                title_w.as_ptr(),
                style,
                center_x,
                center_y,
                outer_w,
                outer_h,
                owner_hwnd,
                null_mut(),
                hinst,
                ctrl_ptr,
            )
        };
        if main_hwnd.is_null() {
            unsafe {
                if popup_registered {
                    UnregisterClassW(popup_cls_w.as_ptr(), hinst);
                }
                UnregisterClassW(main_cls_w.as_ptr(), hinst);
            }
            return DialogOutcome::Error(status::INTERNAL);
        }
        controller.main_hwnd = main_hwnd;

        let mut client_rc = RECT {
            left: 0,
            top: 0,
            right: base_w,
            bottom: base_h,
        };
        unsafe {
            GetClientRect(main_hwnd, &mut client_rc);
        }
        let actual_dpi = unsafe { GetDpiForWindow(main_hwnd) };
        if actual_dpi >= 96 {
            controller.dpi = actual_dpi;
        }
        controller.layout = DialogLayout::compute(client_rc.right, client_rc.bottom, controller.dpi);
        apply_dwm_chrome(main_hwnd, &controller.palette);

        if popup_registered {
            let popup_hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    popup_cls_w.as_ptr(),
                    null(),
                    WS_POPUP | WS_CLIPSIBLINGS,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    200,
                    120,
                    main_hwnd,
                    null_mut(),
                    hinst,
                    (&mut controller as *mut DialogController<'_>).cast::<c_void>(),
                )
            };
            if !popup_hwnd.is_null() {
                apply_dwm_chrome(popup_hwnd, &controller.palette);
                controller.popup.hwnd = popup_hwnd;
            }
        }

        // Enqueue initial encode job before spawning worker thread inside scope
        if let Some(tx) = &controller.job_tx {
            let _ = tx.send(EncodeJob {
                generation: 1,
                plan: initial_plan,
            });
        }

        let hwnd_raw = main_hwnd as isize;
        let rgba_slice = input.rgba;
        let img_w = input.width;
        let img_h = input.height;
        let worker_gen = Arc::clone(&job_gen);
        let worker_stop = Arc::clone(&cancel_worker);
        let worker_out = Arc::clone(&latest_outcome);

        std::thread::scope(|scope| {
            scope.spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // Drain any newer queued jobs immediately so rapid dropdown switches don't backlog
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    if worker_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let my_gen = job.generation;
                    if worker_gen.load(Ordering::Relaxed) != my_gen {
                        continue;
                    }

                    let start = Instant::now();
                    let is_aborted = || {
                        worker_stop.load(Ordering::Relaxed)
                            || worker_gen.load(Ordering::Relaxed) != my_gen
                    };

                    match encode_rgba_with_plan(rgba_slice, img_w, img_h, job.plan, &is_aborted) {
                        Ok((dds, bytes)) => {
                            if is_aborted() {
                                continue;
                            }
                            let mip0 = decode_mip_rgba8(&dds, 0);
                            let elapsed_ms = start.elapsed().as_millis() as u64;
                            if let Ok(mut guard) = worker_out.lock() {
                                *guard = Some(WorkerOutcome::Ready(Box::new(EncodedPreview {
                                    generation: my_gen,
                                    dds,
                                    bytes,
                                    mip0,
                                    elapsed_ms,
                                })));
                            }
                            unsafe {
                                PostMessageW(hwnd_raw as HWND, WM_APP_ENCODE_DONE, 0, 0);
                            }
                        }
                        Err(st) if st == status::CANCELED => {}
                        Err(st) => {
                            if !worker_stop.load(Ordering::Relaxed)
                                && worker_gen.load(Ordering::Relaxed) == my_gen
                            {
                                if let Ok(mut guard) = worker_out.lock() {
                                    *guard = Some(WorkerOutcome::Failed(my_gen, st));
                                }
                                unsafe {
                                    PostMessageW(hwnd_raw as HWND, WM_APP_ENCODE_DONE, 0, 0);
                                }
                            }
                        }
                    }
                }
            });

            unsafe {
                SetTimer(main_hwnd, TIMER_CANCEL_POLL, 150, None);
                ShowWindow(main_hwnd, SW_SHOW);
            }

            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            controller.cancel_worker.store(true, Ordering::SeqCst);
            controller.job_tx.take();
        });

        // Scope has joined the worker thread safely; now tear down Win32 windows cleanly.
        if !controller.popup.hwnd.is_null() {
            unsafe {
                DestroyWindow(controller.popup.hwnd);
            }
            controller.popup.hwnd = null_mut();
        }
        unsafe {
            if !controller.hwnd_destroyed {
                DestroyWindow(main_hwnd);
            }
            if popup_registered {
                UnregisterClassW(popup_cls_w.as_ptr(), hinst);
            }
            UnregisterClassW(main_cls_w.as_ptr(), hinst);
        }

        controller.outcome.take().unwrap_or(DialogOutcome::Canceled)
    }
}
