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

pub use win32_ui::ModalOwnerGuard;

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
        EnableWindow, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, TrackMouseEvent,
        TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT,
        VK_SPACE, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
        GetClientRect, GetCursorPos, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed,
        LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetForegroundWindow,
        SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
        TranslateMessage, UnregisterClassW, CREATESTRUCTW, CS_DBLCLKS, CW_USEDEFAULT,
        GWLP_USERDATA, GW_OWNER, HTCLIENT, HWND_TOP, IDC_ARROW, IDC_HAND, IDC_SIZEALL, MINMAXINFO,
        MSG, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW,
        SYSTEM_PARAMETERS_INFO_ACTION, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE,
        WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KILLFOCUS,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
        WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION,
        WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };

    use super::{DialogInput, DialogOutcome};
    use crate::abi::{status, IGStatus};
    use crate::config::{
        AlphaModeSetting, ColorSpaceSetting, ContainerSetting, DialogBounds, EncoderConfig,
        FormatSetting,
    };
    use crate::dds_encode::{
        compute_mip0_psnr_db, decode_mip_rgba8, encode_rgba_with_plan, resolve_encode_plan,
        EncodePlan,
    };
    use crate::theme::{load_theme, RgbColor, ThemePalette};
    use crate::ui_layout::{
        alpha_options, blend_preview_canvas, clamp_preview_pan, container_options, format_options,
        format_summary_lines, mipmap_label, mipmap_options, option_label, quality_options,
        scale_dip, CanvasTarget, ControlId, DialogLayout, DialogSettingsState,
        PreviewChannelView, PreviewZoom, Rect,
    };

    pub struct ModalOwnerGuard {
        owner: HWND,
        was_enabled: bool,
    }

    impl ModalOwnerGuard {
        /// # Safety
        /// Caller must ensure `owner` is either null or a valid window handle.
        pub unsafe fn acquire(owner: HWND) -> Self {
            if owner.is_null() {
                return Self {
                    owner,
                    was_enabled: false,
                };
            }
            let was_enabled = IsWindowEnabled(owner) != 0;
            if was_enabled {
                EnableWindow(owner, 0);
            }
            Self { owner, was_enabled }
        }
    }

    impl Drop for ModalOwnerGuard {
        fn drop(&mut self) {
            if !self.owner.is_null() && self.was_enabled {
                unsafe {
                    EnableWindow(self.owner, 1);
                }
            }
        }
    }

    const WM_MOVE_CONST: u32 = 0x0003;
    const WM_MOUSEACTIVATE_CONST: u32 = 0x0021;
    const WM_MOUSELEAVE_CONST: u32 = 0x02A3;
    const WM_APP_ENCODE_DONE: u32 = 0x8001;
    const MA_NOACTIVATE_CONST: LRESULT = 3;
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
        Alpha,
    }

    impl PopupKind {
        fn from_control(id: ControlId) -> Option<Self> {
            match id {
                ControlId::FormatDropdown => Some(Self::Format),
                ControlId::ContainerDropdown => Some(Self::Container),
                ControlId::MipmapsDropdown => Some(Self::Mipmaps),
                ControlId::QualityDropdown => Some(Self::Quality),
                ControlId::AlphaDropdown => Some(Self::Alpha),
                _ => None,
            }
        }

        fn to_control(self) -> ControlId {
            match self {
                Self::Format => ControlId::FormatDropdown,
                Self::Container => ControlId::ContainerDropdown,
                Self::Mipmaps => ControlId::MipmapsDropdown,
                Self::Quality => ControlId::QualityDropdown,
                Self::Alpha => ControlId::AlphaDropdown,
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
        focused: Option<ControlId>,
        dragging_pan: bool,
        drag_last: (i32, i32),
        tracking_main_leave: bool,
        tracking_popup_leave: bool,
        active_gen: u64,
        job_gen: Arc<AtomicU64>,
        cancel_worker: Arc<AtomicBool>,
        job_tx: Option<mpsc::Sender<EncodeJob>>,
        latest_outcome: Arc<Mutex<Option<WorkerOutcome>>>,
        ready_preview: Option<EncodedPreview>,
        mip_cache: HashMap<u32, (Vec<u8>, u32, u32)>,
        latest_psnr_db: Option<f64>,
        last_error: Option<String>,
        captured_bounds: Option<DialogBounds>,
        pending_save: bool,
        hwnd_destroyed: bool,
        outcome: Option<DialogOutcome>,
        subtitle_text: String,
    }

    impl<'a> DialogController<'a> {
        fn save_enabled(&self) -> bool {
            self.last_error.is_none()
        }

        fn is_control_enabled(&self, id: ControlId) -> bool {
            match id {
                ControlId::ContainerDropdown => self.state.is_container_enabled(),
                ControlId::AlphaDropdown => self.state.is_alpha_enabled(),
                ControlId::SrgbCheck => self.state.is_srgb_enabled(),
                ControlId::SaveBtn => self.save_enabled(),
                _ => true,
            }
        }

        fn hit_test_ctrl(&self, x: i32, y: i32) -> Option<ControlId> {
            self.layout.hit_test_state(
                x,
                y,
                self.state.is_container_enabled(),
                self.state.is_alpha_enabled(),
                self.state.is_srgb_enabled(),
                self.save_enabled(),
            )
        }

        fn clamp_current_pan(&mut self) {
            let (mw, mh) = mip_dims(self.input.width, self.input.height, self.state.selected_mip);
            let inner = self.layout.preview_canvas.inset(1, 1);
            self.state.pan = clamp_preview_pan(
                inner.w,
                inner.h,
                mw,
                mh,
                self.state.zoom,
                self.state.pan.0,
                self.state.pan.1,
            );
        }

        fn cycle_focus(&mut self, reverse: bool) {
            let order = DialogLayout::tab_order(
                self.state.is_container_enabled(),
                self.state.is_alpha_enabled(),
                self.state.is_srgb_enabled(),
                self.save_enabled(),
            );
            if order.is_empty() {
                self.focused = None;
                return;
            }
            let next_idx = match self.focused.and_then(|f| order.iter().position(|c| *c == f)) {
                Some(idx) if reverse => (idx + order.len() - 1) % order.len(),
                Some(idx) => (idx + 1) % order.len(),
                None if reverse => order.len() - 1,
                None => 0,
            };
            self.focused = Some(order[next_idx]);
        }

        fn capture_window_bounds(&mut self) {
            if self.main_hwnd.is_null() {
                return;
            }
            if unsafe { IsIconic(self.main_hwnd) } != 0 || unsafe { IsZoomed(self.main_hwnd) } != 0
            {
                return;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(self.main_hwnd, &mut rc) } != 0 {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w >= 540 && h >= 420 {
                    self.captured_bounds = Some(DialogBounds {
                        x: rc.left,
                        y: rc.top,
                        w,
                        h,
                    });
                }
            }
        }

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
            self.clamp_current_pan();
            self.mip_cache.clear();
            self.last_error = None;
            self.latest_psnr_db = None;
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
            self.capture_window_bounds();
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
            if !self.save_enabled() {
                return;
            }
            self.capture_window_bounds();
            if let Some(preview) = &self.ready_preview {
                if preview.generation == self.active_gen {
                    let bytes = preview.bytes.clone();
                    let updated_config = if self.state.remember_and_skip {
                        let mut cfg = self.state.to_encoder_config(false);
                        cfg.dialog_bounds = self.captured_bounds;
                        Some(cfg)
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
                PopupKind::Alpha => {
                    let opts = alpha_options();
                    let sel = opts
                        .iter()
                        .position(|(v, _)| *v == self.state.alpha_mode)
                        .unwrap_or(0);
                    let list = opts
                        .iter()
                        .map(|(v, lbl)| (*lbl, *v == self.state.alpha_mode))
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
            if !self.is_control_enabled(kind.to_control()) {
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
                            let prev_alpha = self.state.is_alpha_enabled();
                            self.state.format = *val;
                            if matches!(
                                *val,
                                FormatSetting::Bc4 | FormatSetting::Bc5 | FormatSetting::Bc7
                            ) {
                                self.state.container = ContainerSetting::Dx10;
                            } else if self.state.container == ContainerSetting::Dx10
                                && matches!(
                                    self.input.source_meta,
                                    Some(meta) if meta.container == crate::dds_encode::ContainerKind::D3d9
                                )
                            {
                                self.state.container = ContainerSetting::D3d9;
                            }
                            if !prev_alpha
                                && self.state.is_alpha_enabled()
                                && self.state.alpha_mode == AlphaModeSetting::Opaque
                                && self.input.has_real_alpha
                                && self.input.preserve_alpha
                            {
                                self.state.alpha_mode = AlphaModeSetting::Straight;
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
                PopupKind::Alpha => {
                    if let Some((val, _)) = alpha_options().get(index) {
                        if self.state.alpha_mode != *val {
                            self.state.alpha_mode = *val;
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
            self.state = DialogSettingsState::from_resolved(
                auto_plan,
                EncoderConfig::default(),
                keep_checker,
            );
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
                self.clamp_current_pan();
                self.invalidate_main();
            }
        }

        fn handle_control_click(&mut self, id: ControlId) {
            match id {
                ControlId::FormatDropdown
                | ControlId::ContainerDropdown
                | ControlId::MipmapsDropdown
                | ControlId::QualityDropdown
                | ControlId::AlphaDropdown => {
                    if let Some(kind) = PopupKind::from_control(id) {
                        self.toggle_dropdown(kind);
                    }
                }
                ControlId::SrgbCheck => {
                    self.close_popup();
                    if self.state.is_srgb_enabled() {
                        self.state.color_space = if self.state.color_space == ColorSpaceSetting::Srgb
                        {
                            ColorSpaceSetting::Linear
                        } else {
                            ColorSpaceSetting::Srgb
                        };
                        self.pending_save = false;
                        self.trigger_encode();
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
                ControlId::AlphaViewBtn => {
                    self.close_popup();
                    self.state.channel_view = match self.state.channel_view {
                        PreviewChannelView::Rgba => PreviewChannelView::Alpha,
                        PreviewChannelView::Alpha => PreviewChannelView::Rgba,
                    };
                    self.invalidate_main();
                }
                ControlId::CompareOrigBtn => {
                    self.close_popup();
                    self.state.show_original = !self.state.show_original;
                    self.invalidate_main();
                }
                ControlId::CheckerboardBtn => {
                    self.close_popup();
                    self.state.show_checkerboard = !self.state.show_checkerboard;
                    self.invalidate_main();
                }
                ControlId::ZoomToggleBtn => {
                    self.close_popup();
                    self.state.zoom = self.state.zoom.next_cycle();
                    self.clamp_current_pan();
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
            let alpha_enabled = self.state.is_alpha_enabled();
            let srgb_enabled = self.state.is_srgb_enabled();
            let save_enabled = self.save_enabled();

            let fmt_btn = self.button_colors(ControlId::FormatDropdown, true);
            let cont_btn = self.button_colors(ControlId::ContainerDropdown, cont_enabled);
            let mip_btn = self.button_colors(ControlId::MipmapsDropdown, true);
            let qual_btn = self.button_colors(ControlId::QualityDropdown, true);
            let alpha_btn = self.button_colors(ControlId::AlphaDropdown, alpha_enabled);
            let srgb_btn = self.button_colors(ControlId::SrgbCheck, srgb_enabled);
            let prev_btn = self.button_colors(
                ControlId::PrevMipBtn,
                self.state.selected_mip > 0,
            );
            let next_btn = self.button_colors(
                ControlId::NextMipBtn,
                self.state.selected_mip + 1 < self.plan.mipmap_levels,
            );
            let alpha_view_btn = self.button_colors(ControlId::AlphaViewBtn, true);
            let compare_btn = self.button_colors(ControlId::CompareOrigBtn, true);
            let chk_btn = self.button_colors(ControlId::CheckerboardBtn, true);
            let zoom_btn = self.button_colors(ControlId::ZoomToggleBtn, true);
            let reset_btn = self.button_colors(ControlId::ResetAutoBtn, true);
            let cancel_btn = self.button_colors(ControlId::CancelBtn, true);

            let save_colors = if !save_enabled {
                (self.palette.control_disabled, self.palette.border, None)
            } else if self.pressed == Some(ControlId::SaveBtn) {
                (
                    self.palette.accent_pressed,
                    self.palette.accent_pressed,
                    None,
                )
            } else if self.hovered == Some(ControlId::SaveBtn) {
                (self.palette.accent_hover, self.palette.accent_hover, None)
            } else {
                (self.palette.accent, self.palette.accent, None)
            };

            let lay = self.layout;
            let pal = self.palette;
            let dpi = self.dpi;
            let toggle_style = |active: bool, base: (RgbColor, RgbColor, Option<RgbColor>)| {
                if active {
                    (pal.accent.lerp(pal.control_bg, 0.72), pal.accent, base.2)
                } else {
                    base
                }
            };
            let focused_ctrl = self.focused.filter(|id| self.is_control_enabled(*id));
            let srgb_checked = self.state.effective_srgb();
            let alpha_view_active = self.state.channel_view == PreviewChannelView::Alpha;
            let compare_active = self.state.show_original;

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
                    (lay.alpha_box, alpha_btn),
                ] {
                    canvas.draw_fluent_control(rect, rad_ctrl, colors.0, colors.1, colors.2);
                    let chev = Rect::new(rect.x + rect.w - scale_dip(28, dpi), rect.y, scale_dip(22, dpi), rect.h);
                    canvas.draw_chevron_down(
                        chev,
                        if colors.2.is_some() { pal.text_secondary } else { pal.text_disabled },
                        dpi,
                    );
                }

                // Compact sRGB toggle control
                canvas.draw_fluent_control(lay.srgb_check, rad_ctrl, srgb_btn.0, srgb_btn.1, srgb_btn.2);
                let srgb_box_sz = scale_dip(15, dpi);
                let srgb_box_rect = Rect::new(
                    lay.srgb_check.x + scale_dip(9, dpi),
                    lay.srgb_check.y + (lay.srgb_check.h - srgb_box_sz) / 2,
                    srgb_box_sz,
                    srgb_box_sz,
                );
                if srgb_checked {
                    canvas.fill_rounded_rect(srgb_box_rect, scale_dip(3, dpi) as f32, pal.accent);
                    canvas.draw_checkmark(srgb_box_rect, pal.accent_text, dpi);
                } else {
                    let sb_border = if srgb_enabled { pal.text_secondary } else { pal.text_disabled };
                    canvas.stroke_rounded_rect(srgb_box_rect, scale_dip(3, dpi) as f32, 1.0, sb_border);
                }

                // Summary card
                let card_border = if self.last_error.is_some() {
                    if pal.is_dark {
                        RgbColor::new(220, 96, 92)
                    } else {
                        RgbColor::new(196, 43, 28)
                    }
                } else {
                    pal.border
                };
                canvas.draw_fluent_control(
                    lay.summary_card,
                    rad_card,
                    pal.card_bg,
                    card_border,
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

                for (rect, active, base) in [
                    (lay.alpha_view_btn, alpha_view_active, alpha_view_btn),
                    (lay.compare_btn, compare_active, compare_btn),
                    (lay.checkerboard_btn, self.state.show_checkerboard, chk_btn),
                ] {
                    let st = toggle_style(active, base);
                    canvas.draw_fluent_control(rect, rad_ctrl, st.0, st.1, st.2);
                }
                canvas.draw_fluent_control(lay.zoom_btn, rad_ctrl, zoom_btn.0, zoom_btn.1, zoom_btn.2);

                // Preview canvas
                let inner_canvas = lay.preview_canvas.inset(1, 1);
                let (mip_arg, is_premult_preview, showing_orig) = if self.state.show_original {
                    (
                        Some((self.input.rgba, self.input.width, self.input.height)),
                        false,
                        true,
                    )
                } else if let Some((buf, w, h)) = mip_slice_owned {
                    (
                        Some((buf.as_slice(), *w, *h)),
                        self.plan.alpha_mode == rusty_dds::AlphaMode::PreMultiplied,
                        false,
                    )
                } else if !encoded_ready && self.state.selected_mip == 0 {
                    (
                        Some((self.input.rgba, self.input.width, self.input.height)),
                        false,
                        false,
                    )
                } else {
                    (None, false, false)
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
                    self.state.pan,
                    self.state.channel_view,
                    is_premult_preview,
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
                canvas.draw_fluent_control(lay.save_btn, rad_ctrl, save_colors.0, save_colors.1, save_colors.2);
                canvas.draw_fluent_control(lay.cancel_btn, rad_ctrl, cancel_btn.0, cancel_btn.1, cancel_btn.2);

                // Keyboard focus indicator
                if let Some(foc) = focused_ctrl {
                    canvas.draw_focus_ring(lay.rect_for(foc), rad_ctrl, pal.accent);
                }
                let _ = showing_orig;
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
            let mip_text = mipmap_label(self.state.mipmaps);
            let qual_text = option_label(quality_options(), self.state.quality);
            let eff_alpha = if alpha_enabled {
                self.state.alpha_mode
            } else {
                AlphaModeSetting::Opaque
            };
            let alpha_text = option_label(alpha_options(), eff_alpha);

            for (lbl_rect, lbl, val_rect, val, enabled) in [
                (lay.format_label, "Texture Format", lay.format_box, fmt_text, true),
                (
                    lay.container_label,
                    "Header Container",
                    lay.container_box,
                    cont_text,
                    cont_enabled,
                ),
                (lay.mipmaps_label, "Mipmaps", lay.mipmaps_box, mip_text.as_str(), true),
                (lay.quality_label, "Encoder Quality", lay.quality_box, qual_text, true),
                (lay.alpha_label, "Alpha Mode", lay.alpha_box, alpha_text, alpha_enabled),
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

            draw_text_w(
                hdc,
                self.fonts.label,
                lay.srgb_label,
                "Color",
                pal.text_primary,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let srgb_text_rect = Rect::new(
                lay.srgb_check.x + scale_dip(29, dpi),
                lay.srgb_check.y,
                (lay.srgb_check.w - scale_dip(34, dpi)).max(10),
                lay.srgb_check.h,
            );
            draw_text_w(
                hdc,
                self.fonts.body,
                srgb_text_rect,
                "sRGB",
                if srgb_enabled { pal.text_primary } else { pal.text_disabled },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Summary card text lines
            let lines = format_summary_lines(
                self.input.width,
                self.input.height,
                self.input.has_real_alpha && self.input.preserve_alpha,
                self.plan,
                output_stats.map(|(b, _)| b),
                output_stats.map(|(_, ms)| ms),
                self.latest_psnr_db,
            );
            let card_in = lay.summary_card.inset(scale_dip(14, dpi), scale_dip(10, dpi));
            let line_h = ((card_in.h - scale_dip(4, dpi)) / 4).max(scale_dip(17, dpi));
            let err_col = if pal.is_dark {
                RgbColor::new(255, 138, 128)
            } else {
                RgbColor::new(196, 43, 28)
            };
            for (idx, line) in lines.iter().enumerate() {
                let row_rect = Rect::new(
                    card_in.x,
                    card_in.y + (idx as i32) * line_h,
                    card_in.w,
                    line_h,
                );
                let (txt, col) = if idx == 3 {
                    if let Some(err) = &self.last_error {
                        (err.as_str(), err_col)
                    } else {
                        (line.as_str(), pal.text_secondary)
                    }
                } else if idx == 0 {
                    (line.as_str(), pal.text_primary)
                } else {
                    (line.as_str(), pal.text_secondary)
                };
                draw_text_w(
                    hdc,
                    self.fonts.small,
                    row_rect,
                    txt,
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
            for (rect, label, active) in [
                (lay.alpha_view_btn, "Alpha", alpha_view_active),
                (lay.compare_btn, "Orig", compare_active),
                (lay.checkerboard_btn, "Checker", self.state.show_checkerboard),
            ] {
                draw_text_w(
                    hdc,
                    self.fonts.small,
                    rect,
                    label,
                    if active { pal.text_primary } else { pal.text_secondary },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.zoom_btn,
                self.state.zoom.label(),
                pal.text_primary,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            // Preview status strip
            let (status_msg, status_col) = if let Some(err) = &self.last_error {
                (err.clone(), err_col)
            } else if compare_active {
                (
                    format!(
                        "Comparing Original source ({}×{}) · Press O or click Orig for DDS preview",
                        self.input.width, self.input.height
                    ),
                    pal.text_primary,
                )
            } else if encoded_ready {
                let (bytes, ms) = output_stats.unwrap_or((0, 0));
                let pan_hint = if self.state.zoom != PreviewZoom::Fit {
                    " · Drag to pan"
                } else {
                    ""
                };
                (
                    format!(
                        "Live compressed preview · Mip {} of {} ({mw}×{mh}) · {} · {ms} ms{pan_hint}",
                        self.state.selected_mip + 1,
                        self.plan.mipmap_levels,
                        crate::ui_layout::format_byte_size(bytes)
                    ),
                    pal.text_secondary,
                )
            } else {
                (
                    "Encoding compressed preview on background thread...".to_string(),
                    pal.text_secondary,
                )
            };
            draw_text_w(
                hdc,
                self.fonts.small,
                lay.preview_status,
                &status_msg,
                status_col,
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
                if save_enabled { pal.accent_text } else { pal.text_disabled },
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
            let rw = rc.right - rc.left;
            let rh = rc.bottom - rc.top;
            if rw >= 120 && rh >= 120 {
                let area = rw as i64 * rh as i64;
                if area > data.best_area {
                    data.best_area = area;
                    data.best_hwnd = hwnd;
                }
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
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogController<'static>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ctrl = &mut *ptr;

        match msg {
            0x0021 => {
                eprintln!("[popup] WM_MOUSEACTIVATE -> DefWindowProc");
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_ERASEBKGND => 1,
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = scale_dip(740, ctrl.dpi);
                mmi.ptMinTrackSize.y = scale_dip(540, ctrl.dpi);
                0
            }
            WM_MOVE_CONST => {
                ctrl.close_popup();
                0
            }
            WM_SIZE => {
                let w = (lparam & 0xFFFF) as i32;
                let h = ((lparam >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    ctrl.close_popup();
                    ctrl.layout = DialogLayout::compute(w, h, ctrl.dpi);
                    ctrl.clamp_current_pan();
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 96 {
                    ctrl.dpi = new_dpi;
                    ctrl.fonts.ensure_dpi(new_dpi);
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
                    ctrl.clamp_current_pan();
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
                        let hit = ctrl.hit_test_ctrl(pt.x, pt.y);
                        let cursor = if hit.is_some() {
                            IDC_HAND
                        } else if ctrl.layout.preview_canvas.contains(pt.x, pt.y)
                            && ctrl.state.zoom != PreviewZoom::Fit
                        {
                            IDC_SIZEALL
                        } else {
                            IDC_ARROW
                        };
                        SetCursor(LoadCursorW(null_mut(), cursor));
                        return 1;
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd, &mut ctrl.tracking_main_leave);
                let (x, y) = signed_xy(lparam);
                if ctrl.dragging_pan {
                    let dx = x - ctrl.drag_last.0;
                    let dy = y - ctrl.drag_last.1;
                    ctrl.drag_last = (x, y);
                    ctrl.state.pan.0 = ctrl.state.pan.0.saturating_add(dx);
                    ctrl.state.pan.1 = ctrl.state.pan.1.saturating_add(dy);
                    ctrl.clamp_current_pan();
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                let next_hover = ctrl.hit_test_ctrl(x, y);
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
                let hit = ctrl.hit_test_ctrl(x, y);
                if let Some(id) = hit {
                    ctrl.focused = Some(id);
                    ctrl.pressed = Some(id);
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    ctrl.close_popup();
                    if ctrl.layout.preview_canvas.contains(x, y)
                        && ctrl.state.zoom != PreviewZoom::Fit
                    {
                        ctrl.dragging_pan = true;
                        ctrl.drag_last = (x, y);
                        SetCapture(hwnd);
                    }
                }
                0
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = signed_xy(lparam);
                if ctrl.layout.preview_canvas.contains(x, y) {
                    ctrl.close_popup();
                    ctrl.state.zoom = if ctrl.state.zoom == PreviewZoom::Fit {
                        PreviewZoom::Zoom1x
                    } else {
                        PreviewZoom::Fit
                    };
                    ctrl.state.pan = (0, 0);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let was_dragging = ctrl.dragging_pan;
                ctrl.dragging_pan = false;
                let was_pressed = ctrl.pressed.take();
                ReleaseCapture();
                let (x, y) = signed_xy(lparam);
                if !was_dragging {
                    let hit = ctrl.hit_test_ctrl(x, y);
                    if let (Some(p_id), Some(h_id)) = (was_pressed, hit) {
                        if p_id == h_id {
                            ctrl.handle_control_click(p_id);
                        }
                    }
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_CAPTURECHANGED => {
                let had_state = ctrl.pressed.take().is_some() || ctrl.dragging_pan;
                ctrl.dragging_pan = false;
                if had_state {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as i16;
                let ctrl_down = (wparam & 0x0008) != 0;
                let mut pt = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut pt) != 0
                    && ScreenToClient(hwnd, &mut pt) != 0
                    && ctrl.layout.preview_canvas.contains(pt.x, pt.y)
                {
                    if ctrl_down {
                        ctrl.state.zoom = ctrl.state.zoom.step(i32::from(delta));
                        ctrl.clamp_current_pan();
                        InvalidateRect(hwnd, null(), 0);
                    } else if delta < 0 {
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
                    VK_TAB => {
                        let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                        ctrl.cycle_focus(shift);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    VK_SPACE => {
                        if let Some(foc) = ctrl.focused {
                            if ctrl.is_control_enabled(foc) {
                                ctrl.handle_control_click(foc);
                            }
                        }
                    }
                    VK_RETURN => match ctrl.focused {
                        Some(ControlId::ResetAutoBtn | ControlId::CancelBtn) => {
                            if let Some(foc) = ctrl.focused {
                                ctrl.handle_control_click(foc);
                            }
                        }
                        _ => ctrl.try_complete_save(),
                    },
                    VK_LEFT => ctrl.step_mip(-1),
                    VK_RIGHT => ctrl.step_mip(1),
                    x if x == b'A' as u16 => ctrl.handle_control_click(ControlId::AlphaViewBtn),
                    x if x == b'O' as u16 => ctrl.handle_control_click(ControlId::CompareOrigBtn),
                    x if x == b'Z' as u16 => ctrl.handle_control_click(ControlId::ZoomToggleBtn),
                    _ => {}
                }
                0
            }
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE
                    && lparam != ctrl.popup.hwnd as isize
                {
                    ctrl.close_popup();
                }
                0
            }
            WM_KILLFOCUS => {
                if wparam != ctrl.popup.hwnd as usize {
                    ctrl.close_popup();
                }
                0
            }
            WM_APP_ENCODE_DONE => {
                let latest = ctrl.latest_outcome.lock().ok().and_then(|mut g| g.take());
                match latest {
                    Some(WorkerOutcome::Ready(preview)) if preview.generation == ctrl.active_gen => {
                        ctrl.last_error = None;
                        ctrl.latest_psnr_db = preview
                            .mip0
                            .as_ref()
                            .and_then(|(rgba, _, _)| compute_mip0_psnr_db(ctrl.input.rgba, rgba));
                        ctrl.mip_cache.clear();
                        ctrl.ready_preview = Some(*preview);
                        if ctrl.pending_save {
                            ctrl.try_complete_save();
                        } else {
                            ctrl.invalidate_main();
                        }
                    }
                    Some(WorkerOutcome::Failed(gen, st)) if gen == ctrl.active_gen => {
                        ctrl.pending_save = false;
                        ctrl.last_error = Some(format!(
                            "Encode failed (code {st}). Choose another format or Reset."
                        ));
                        ctrl.invalidate_main();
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
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogController<'static>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ctrl = &mut *ptr;

        let popup_row_at = |x: i32, y: i32, cr: &RECT, ctrl: &DialogController<'_>| -> Option<usize> {
            let pad = scale_dip(4, ctrl.dpi);
            let row_h = scale_dip(32, ctrl.dpi).max(1);
            if x < 0 || x >= cr.right || y < pad {
                return None;
            }
            let row = ((y - pad) / row_h) as usize;
            (row < ctrl.popup.items.len()).then_some(row)
        };

        match msg {
            WM_MOUSEACTIVATE_CONST => {
                // Keep main dialog active & focused when user clicks an item in the popup list.
                MA_NOACTIVATE_CONST
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_ERASEBKGND => 1,
            WM_SETCURSOR => {
                if (lparam & 0xFFFF) as u32 == HTCLIENT {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    return 1;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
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
                let (x, y) = signed_xy(lparam);
                let mut cr = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut cr);
                let idx = popup_row_at(x, y, &cr, ctrl);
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
            WM_LBUTTONDOWN => {
                let (x, y) = signed_xy(lparam);
                let mut cr = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut cr);
                ctrl.popup.hover_index = popup_row_at(x, y, &cr, ctrl);
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                let (x, y) = signed_xy(lparam);
                let mut cr = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut cr);
                if let Some(row) = popup_row_at(x, y, &cr, ctrl) {
                    ctrl.apply_popup_selection(row);
                } else {
                    ctrl.close_popup();
                }
                0
            }
            WM_CAPTURECHANGED => {
                ctrl.popup.hover_index = None;
                InvalidateRect(hwnd, null(), 0);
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

        let base_w = scale_dip(960, initial_dpi);
        let base_h = scale_dip(672, initial_dpi);
        let style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_THICKFRAME
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_CLIPCHILDREN;

        let work = work_area_for(owner_hwnd);
        let work_w = (work.right - work.left - 32).max(400);
        let work_h = (work.bottom - work.top - 32).max(320);

        let mut min_win_rect = RECT {
            left: 0,
            top: 0,
            right: scale_dip(740, initial_dpi),
            bottom: scale_dip(540, initial_dpi),
        };
        unsafe {
            AdjustWindowRectExForDpi(&mut min_win_rect, style, 0, 0, initial_dpi);
        }
        let min_outer_w = (min_win_rect.right - min_win_rect.left).min(work_w);
        let min_outer_h = (min_win_rect.bottom - min_win_rect.top).min(work_h);

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: base_w,
            bottom: base_h,
        };
        unsafe {
            AdjustWindowRectExForDpi(&mut win_rect, style, 0, 0, initial_dpi);
        }
        let default_outer_w = (win_rect.right - win_rect.left).min(work_w);
        let default_outer_h = (win_rect.bottom - win_rect.top).min(work_h);

        let (center_x, center_y, outer_w, outer_h) =
            if let Some(b) = input.initial_config.dialog_bounds {
                let ow = b.w.clamp(min_outer_w, work_w);
                let oh = b.h.clamp(min_outer_h, work_h);
                let ox = b.x.clamp(work.left, (work.right - ow).max(work.left));
                let oy = b.y.clamp(work.top, (work.bottom - oh).max(work.top));
                (ox, oy, ow, oh)
            } else {
                let mut ref_rect = work;
                if !owner_hwnd.is_null() {
                    unsafe {
                        GetWindowRect(owner_hwnd, &mut ref_rect);
                    }
                }
                let cx = ref_rect.left + ((ref_rect.right - ref_rect.left) - default_outer_w) / 2;
                let cy = ref_rect.top + ((ref_rect.bottom - ref_rect.top) - default_outer_h) / 2;
                (
                    cx.clamp(work.left, (work.right - default_outer_w).max(work.left)),
                    cy.clamp(work.top, (work.bottom - default_outer_h).max(work.top)),
                    default_outer_w,
                    default_outer_h,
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
            focused: None,
            dragging_pan: false,
            drag_last: (0, 0),
            tracking_main_leave: false,
            tracking_popup_leave: false,
            active_gen: 1,
            job_gen: Arc::clone(&job_gen),
            cancel_worker: Arc::clone(&cancel_worker),
            job_tx: Some(job_tx),
            latest_outcome: Arc::clone(&latest_outcome),
            ready_preview: None,
            mip_cache: HashMap::new(),
            latest_psnr_db: None,
            last_error: None,
            captured_bounds: None,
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

        let owner_guard = unsafe { ModalOwnerGuard::acquire(owner_hwnd) };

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

        // Scope has joined the worker thread safely; restore owner enablement before destroying owned HWNDs.
        drop(owner_guard);
        if !owner_hwnd.is_null() {
            unsafe {
                SetForegroundWindow(owner_hwnd);
            }
        }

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

        if let Some(bounds) = controller.captured_bounds {
            let needs_bounds_update = !matches!(
                &controller.outcome,
                Some(DialogOutcome::Save {
                    updated_config: Some(_),
                    ..
                })
            );
            if needs_bounds_update {
                let _ = EncoderConfig::update_bounds_only_in_host_config_dir(
                    input.host_config_dir,
                    bounds,
                );
            }
        }

        controller.outcome.take().unwrap_or(DialogOutcome::Canceled)
    }
}
