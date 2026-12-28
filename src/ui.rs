use crate::autostart;
use crate::canvas::{theme, Canvas};
use crate::config::{self, AppConfig, Language};
use crate::monitor::{enumerate_monitors, percent_to_raw, DdcWorker, MonitorInfo};
use crate::overlay::OverlayManager;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, GetDC, InvalidateRect, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FW_BOLD, FW_SEMIBOLD, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetActiveWindow, SetCapture, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BringWindowToTop, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TrackPopupMenu, TranslateMessage, GWLP_USERDATA, HICON, HWND_TOPMOST,
    ICONINFO, IDC_ARROW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    SPI_GETWORKAREA,
    SWP_SHOWWINDOW, SW_HIDE, TPM_BOTTOMALIGN, TPM_RIGHTALIGN, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const POPUP_CLASS: &str = "BrightTrayPopupWindowClass";
const WM_TRAY_ICON: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1001;
const STARTUP_SYNC_TIMER_ID: usize = 1002;
const OUTSIDE_CLICK_TIMER_ID: usize = 1003;
const STARTUP_RETRY_TIMER_ID: usize = 1004;
const STARTUP_SYNC_DELAY_MS: u32 = 3000; // Đợi 3 giây sau khi mở máy để driver DDC/CI sẵn sàng rồi khôi phục độ sáng đã lưu
const STARTUP_RETRY_DELAY_MS: u32 = 7500; // Lần kiểm tra dự phòng thứ 2 phòng trường hợp màn hình rời lên chậm sau khi khởi động
const OUTSIDE_POLL_MS: u32 = 60; // Kiểm tra click ra ngoài chỉ khi popup đang mở
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

const IDM_OPEN: usize = 2001;
const IDM_REFRESH: usize = 2002;
const IDM_RESTORE_ON_STARTUP: usize = 2005;
const IDM_AUTOSTART: usize = 2003;
const IDM_LANG_VI: usize = 2006;
const IDM_LANG_EN: usize = 2007;
const IDM_EXIT: usize = 2004;

// Thông số kích thước cơ sở (ở 96 DPI - tự động scale theo DPI màn hình)
const BASE_WIDTH: i32 = 384; // Chiều rộng cửa sổ popup Fluent
const BASE_PADDING_X: i32 = 16; // Lề trái phải bên trong popup
const BASE_HEADER_H: i32 = 48; // Chiều cao tiêu đề trên cùng
const BASE_ROW_H: i32 = 84; // Chiều cao mỗi thẻ màn hình khi thu gọn
const BASE_EXTRA_FILTER_H: i32 = 46; // Chiều cao mở rộng thêm cho thanh trượt Filter riêng khi bấm sổ xuống
const BASE_BOTTOM_PAD: i32 = 12; // Khoảng trống đáy popup
const BASE_VALUE_W: i32 = 46; // Độ rộng cột số phần trăm bên phải
const BASE_GAP_MARGIN: i32 = 12; // Khoảng cách tới mép thanh Taskbar

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn scale(value: i32, dpi: i32) -> i32 {
    (value * dpi + 48) / 96
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    None,
    FilterButton,
    SyncButton,
    RowFilter(usize),
    RowExpand(usize),
    RowFilterSlider(usize),
    Row(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragTarget {
    Main(usize),
    Filter(usize),
}

/// Tính phần trăm độ sáng (min_val..=100) từ tọa độ X của chuột trên thanh trượt.
pub fn slider_x_to_brightness(x: i32, left: i32, right: i32, min_val: u32) -> u32 {
    if right <= left {
        return 100;
    }
    let ratio = ((x - left) as f32 / (right - left) as f32).clamp(0.0, 1.0);
    let raw = (ratio * 100.0).round() as u32;
    raw.clamp(min_val, 100)
}

/// Quyết định mức Filter mục tiêu cho màn hình phụ không có DDC/CI (Overlay/VGA):
/// Khi bật Đồng bộ chỉ bám theo mức Filter của màn hình chính (nếu màn chính đang bật Filter), không dính độ sáng DDC/CI.
pub fn resolve_software_target(
    sync_enabled: bool,
    primary_filter_level: Option<u32>,
    saved: Option<u32>,
    current: u32,
) -> u32 {
    let fallback = saved.unwrap_or(current).min(100);
    if sync_enabled {
        primary_filter_level.map(|v| v.min(100)).unwrap_or(fallback)
    } else {
        fallback
    }
}

/// Xác định màn hình cụ thể có bật lớp phủ Filter hay không:
/// - Nếu người dùng đã bấm riêng cho màn hình đó -> dùng đúng lựa chọn riêng.
/// - Mặc định: màn hình DDC/CI phần cứng TẮT filter (giữ độ trong tấm nền), màn hình Overlay BẬT filter theo nút tổng.
pub fn resolve_monitor_filter(
    global_filter: bool,
    explicit: Option<bool>,
    is_hardware: bool,
) -> bool {
    if !global_filter {
        return false;
    }
    explicit.unwrap_or(!is_hardware)
}

/// Quyết định mức sáng mục tiêu khi khôi phục lúc mở máy / thức dậy từ Sleep:
/// - Nếu bật Đồng bộ và màn hình chính đã có mức lưu -> mọi màn hình đều dùng mức đã lưu đó.
/// - Ngược lại, màn hình nào có mức lưu riêng trong config.ini thì áp dụng đúng mức đã lưu.
pub fn resolve_restore_target(
    restore_on_startup: bool,
    sync_enabled: bool,
    primary_saved: Option<u32>,
    own_saved: Option<u32>,
    current_hw_or_default: u32,
) -> u32 {
    if !restore_on_startup {
        return current_hw_or_default.min(100);
    }
    if sync_enabled {
        if let Some(p) = primary_saved {
            return p.min(100);
        }
    }
    own_saved.unwrap_or(current_hw_or_default).min(100)
}

/// Bỏ qua cú click khay hệ thống nếu popup vừa ẩn (chống tự bật lại khi bấm icon).
pub fn should_ignore_tray_reopen(elapsed_since_hide_ms: u128) -> bool {
    elapsed_since_hide_ms < 300
}

fn is_shell_taskbar_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return true;
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..len as usize]);
    matches!(
        name.as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow"
    )
}

fn force_foreground_window(hwnd: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetActiveWindow(hwnd);
        if attached {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
}

fn is_mouse_clicked_outside(hwnd: HWND) -> bool {
    unsafe {
        let left_down = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
        let right_down = (GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0;
        if !left_down && !right_down {
            return false;
        }
        let mut pt = POINT { x: 0, y: 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
            return false;
        }
        !hit(&rect, pt.x, pt.y)
    }
}

struct AppState {
    hwnd: HWND,
    tray_icon: HICON,
    monitors: Vec<MonitorInfo>,
    saved_levels: HashMap<String, u32>,
    monitor_filters: HashMap<String, bool>,
    filter_levels: HashMap<String, u32>,
    expanded_rows: HashMap<String, bool>,
    sync_enabled: bool,
    filter_enabled: bool,
    restore_on_startup: bool,
    language: Language,
    config_dirty: bool,
    ddc_worker: DdcWorker,
    overlay: OverlayManager,
    dragging: Option<DragTarget>,
    hover: HoverTarget,
    tracking_mouse: bool,
    visible: bool,
    was_activated: bool,
    prev_hwnd: HWND,
    last_shown: Instant,
    last_hidden: Instant,
    dpi: i32,
}

impl AppState {
    fn persist_config(&mut self) {
        let cfg = AppConfig {
            sync_enabled: self.sync_enabled,
            filter_enabled: self.filter_enabled,
            restore_on_startup: self.restore_on_startup,
            language: self.language,
            saved_levels: self.saved_levels.clone(),
            monitor_filters: self.monitor_filters.clone(),
            filter_levels: self.filter_levels.clone(),
            expanded_rows: self.expanded_rows.clone(),
        };
        config::save(&cfg);
        self.config_dirty = false;
    }

    fn is_monitor_filter_on(&self, mon: &MonitorInfo) -> bool {
        let explicit = self.monitor_filters.get(&mon.id).copied();
        resolve_monitor_filter(self.filter_enabled, explicit, mon.is_hardware)
    }

    fn is_row_expanded(&self, idx: usize) -> bool {
        let Some(mon) = self.monitors.get(idx) else {
            return false;
        };
        // Mặc định luôn mở sẵn thanh chỉnh Filter trên các thẻ màn hình, không tự thu gọn
        self.expanded_rows.get(&mon.id).copied().unwrap_or(true)
    }

    fn monitor_filter_level(&self, mon: &MonitorInfo) -> u32 {
        if mon.is_hardware {
            self.filter_levels.get(&mon.id).copied().unwrap_or(100).min(100)
        } else {
            // Màn hình không có DDC/CI (như VGA): thanh chính và thanh Filter luôn đồng bộ 1 giá trị duy nhất
            mon.brightness.min(100)
        }
    }

    fn row_height_base(&self, idx: usize) -> i32 {
        if self.is_row_expanded(idx) {
            BASE_ROW_H + BASE_EXTRA_FILTER_H
        } else {
            BASE_ROW_H
        }
    }

    fn popup_dimensions(&self) -> (i32, i32) {
        let rows_h: i32 = if self.monitors.is_empty() {
            BASE_ROW_H
        } else {
            (0..self.monitors.len()).map(|i| self.row_height_base(i)).sum()
        };
        let width = scale(BASE_WIDTH, self.dpi);
        let height = scale(BASE_HEADER_H + rows_h + BASE_BOTTOM_PAD, self.dpi);
        (width, height)
    }

    fn sync_button_rect(&self) -> RECT {
        let (win_w, _) = self.popup_dimensions();
        let pad_x = scale(BASE_PADDING_X, self.dpi);
        let btn_w = scale(74, self.dpi); // Độ rộng nút Đồng bộ
        let btn_h = scale(26, self.dpi); // Chiều cao nút Đồng bộ
        let top = scale(11, self.dpi);
        RECT {
            left: win_w - pad_x - btn_w,
            top,
            right: win_w - pad_x,
            bottom: top + btn_h,
        }
    }

    fn filter_button_rect(&self) -> RECT {
        let sync = self.sync_button_rect();
        let gap = scale(6, self.dpi); // Khoảng cách giữa nút Filter và nút Đồng bộ
        let btn_w = scale(58, self.dpi); // Độ rộng nút bật/tắt Filter nằm ngay bên trái nút Đồng bộ
        let right = if self.monitors.len() > 1 {
            sync.left - gap
        } else {
            sync.right
        };
        RECT {
            left: right - btn_w,
            top: sync.top,
            right,
            bottom: sync.bottom,
        }
    }

    fn row_rect(&self, idx: usize) -> RECT {
        let (win_w, _) = self.popup_dimensions();
        let pad_x = scale(BASE_PADDING_X, self.dpi);
        let prev_h: i32 = (0..idx).map(|i| self.row_height_base(i)).sum();
        let top = scale(BASE_HEADER_H + prev_h, self.dpi);
        let h = scale(self.row_height_base(idx) - 10, self.dpi); // Khoảng hở 10px giữa các thẻ
        RECT {
            left: pad_x,
            top,
            right: win_w - pad_x,
            bottom: top + h,
        }
    }

    /// Nút sổ xuống (v / ^) bên góc phải mỗi thẻ màn hình để mở thanh trượt Filter riêng.
    fn row_expand_button_rect(&self, idx: usize) -> Option<RECT> {
        let _mon = self.monitors.get(idx)?;
        let card = self.row_rect(idx);
        let btn_w = scale(22, self.dpi);
        let btn_h = scale(20, self.dpi);
        let right = card.right - scale(10, self.dpi);
        let top = card.top + scale(11, self.dpi);
        Some(RECT {
            left: right - btn_w,
            top,
            right,
            bottom: top + btn_h,
        })
    }

    fn row_badge_rect(&self, idx: usize) -> RECT {
        let card = self.row_rect(idx);
        let badge_w = scale(54, self.dpi);
        let badge_h = scale(20, self.dpi);
        let right = match self.row_expand_button_rect(idx) {
            Some(exp) => exp.left - scale(5, self.dpi),
            None => card.right - scale(12, self.dpi),
        };
        let top = card.top + scale(11, self.dpi);
        RECT {
            left: right - badge_w,
            top,
            right,
            bottom: top + badge_h,
        }
    }

    fn row_filter_button_rect(&self, idx: usize) -> RECT {
        let badge = self.row_badge_rect(idx);
        let gap = scale(6, self.dpi); // Khoảng cách giữa nút Filter riêng và nhãn Overlay/DDC
        let btn_w = scale(46, self.dpi); // Độ rộng nút Filter riêng của từng màn hình
        RECT {
            left: badge.left - gap - btn_w,
            top: badge.top,
            right: badge.left - gap,
            bottom: badge.bottom,
        }
    }

    fn slider_bounds(&self, row_idx: usize) -> (i32, i32, i32) {
        let card = self.row_rect(row_idx);
        let val_w = scale(BASE_VALUE_W, self.dpi);
        let left = card.left + scale(14, self.dpi); // Lề trái thanh trượt chính trong thẻ
        let right = card.right - val_w - scale(14, self.dpi); // Lề phải thanh trượt
        let center_y = card.top + scale(50, self.dpi); // Vị trí dọc thanh trượt chính
        (left, right, center_y)
    }

    /// Tọa độ thanh trượt Filter riêng nằm ở phần sổ xuống bên dưới thanh trượt DDC/CI.
    fn filter_slider_bounds(&self, row_idx: usize) -> (i32, i32, i32) {
        let card = self.row_rect(row_idx);
        let val_w = scale(BASE_VALUE_W, self.dpi);
        let left = card.left + scale(54, self.dpi); // Chừa nhãn "Filter" bên trái thanh trượt phụ
        let right = card.right - val_w - scale(14, self.dpi);
        let center_y = card.top + scale(96, self.dpi); // Vị trí dọc thanh trượt Filter trong phần sổ xuống
        (left, right, center_y)
    }

    fn filter_subrow_rect(&self, row_idx: usize) -> RECT {
        let card = self.row_rect(row_idx);
        RECT {
            left: card.left,
            top: card.top + scale(72, self.dpi),
            right: card.right,
            bottom: card.bottom,
        }
    }

    fn hit_test_hover(&self, x: i32, y: i32) -> HoverTarget {
        if hit(&self.filter_button_rect(), x, y) {
            return HoverTarget::FilterButton;
        }
        if self.monitors.len() > 1 && hit(&self.sync_button_rect(), x, y) {
            return HoverTarget::SyncButton;
        }
        for i in 0..self.monitors.len() {
            if let Some(exp_r) = self.row_expand_button_rect(i) {
                if hit(&exp_r, x, y) {
                    return HoverTarget::RowExpand(i);
                }
            }
            if hit(&self.row_filter_button_rect(i), x, y) {
                return HoverTarget::RowFilter(i);
            }
            if self.is_row_expanded(i) && hit(&self.filter_subrow_rect(i), x, y) {
                return HoverTarget::RowFilterSlider(i);
            }
            if hit(&self.row_rect(i), x, y) {
                return HoverTarget::Row(i);
            }
        }
        HoverTarget::None
    }

    fn toggle_row_expand(&mut self, idx: usize) {
        let Some(mon) = self.monitors.get(idx) else {
            return;
        };
        let next = !self.expanded_rows.get(&mon.id).copied().unwrap_or(true);
        self.expanded_rows.insert(mon.id.clone(), next);
        self.resize_and_position();
        self.persist_config();
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn apply_overlay_for_monitor(&mut self, idx: usize) {
        let Some(mon) = self.monitors.get(idx).cloned() else {
            return;
        };
        if self.is_monitor_filter_on(&mon) {
            let level = self.monitor_filter_level(&mon);
            self.overlay.apply_brightness(&mon.id, mon.rect, level);
        } else {
            self.overlay.remove_monitor(&mon.id);
        }
    }

    fn apply_single_filter_level(&mut self, idx: usize, new_val: u32) {
        let Some(mon) = self.monitors.get(idx).cloned() else {
            return;
        };
        let clamped = new_val.min(100);
        if !mon.is_hardware {
            // Màn hình không có DDC/CI (VGA): chỉ có duy nhất lớp phủ Filter, không đụng phần cứng
            if let Some(m) = self.monitors.get_mut(idx) {
                m.brightness = clamped;
            }
            self.saved_levels.insert(mon.id.clone(), clamped);
            self.filter_levels.remove(&mon.id);
        } else {
            // Màn hình DDC/CI: chỉ cập nhật mức Filter riêng, tuyệt đối không đổi độ sáng phần cứng
            self.filter_levels.insert(mon.id.clone(), clamped);
        }
        if clamped < 100 {
            if !self.filter_enabled {
                self.filter_enabled = true;
                for other in &self.monitors {
                    if other.id != mon.id {
                        self.monitor_filters.entry(other.id.clone()).or_insert(false);
                    }
                }
            }
            self.monitor_filters.insert(mon.id.clone(), true);
        } else {
            // Kéo thanh Filter lên 100% tự tắt lớp phủ để trả lại độ trong nguyên bản
            self.monitor_filters.insert(mon.id.clone(), false);
        }
        self.config_dirty = true;
        self.apply_overlay_for_monitor(idx);
    }

    fn set_monitor_filter_level(&mut self, idx: usize, new_val: u32) {
        if self.sync_enabled {
            // Khi bật Đồng bộ: kéo Filter ở bất kỳ màn nào sẽ đồng bộ Filter cho tất cả màn (kể cả VGA)
            for i in 0..self.monitors.len() {
                self.apply_single_filter_level(i, new_val);
            }
        } else {
            self.apply_single_filter_level(idx, new_val);
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn toggle_filter(&mut self) {
        self.filter_enabled = !self.filter_enabled;
        if !self.filter_enabled {
            // Tắt Filter tổng: hủy sạch mọi cửa sổ phủ trên tất cả màn hình
            self.overlay.destroy_all();
        } else {
            for i in 0..self.monitors.len() {
                self.apply_overlay_for_monitor(i);
            }
        }
        self.persist_config();
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn toggle_monitor_filter(&mut self, idx: usize) {
        let Some(mon) = self.monitors.get(idx).cloned() else {
            return;
        };
        let currently_on = self.is_monitor_filter_on(&mon);
        let next_on = !currently_on;
        // Nếu bật filter riêng cho 1 màn khi nút tổng đang tắt -> tự bật công tắc tổng để có hiệu lực ngay
        if next_on && !self.filter_enabled {
            self.filter_enabled = true;
            for other in &self.monitors {
                if other.id != mon.id {
                    self.monitor_filters.entry(other.id.clone()).or_insert(false);
                }
            }
        }
        self.monitor_filters.insert(mon.id.clone(), next_on);
        // Nếu bật Filter cho màn hình DDC đang ở mức filter 100% (trong suốt) -> tự hạ về 75% và sổ thanh chỉnh để thấy tác dụng ngay
        if next_on && mon.is_hardware {
            let cur_flvl = self.filter_levels.get(&mon.id).copied().unwrap_or(100);
            if cur_flvl >= 100 {
                self.filter_levels.insert(mon.id.clone(), 75);
            }
            self.expanded_rows.insert(mon.id.clone(), true);
            self.resize_and_position();
        }
        self.apply_overlay_for_monitor(idx);
        self.persist_config();
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn toggle_sync(&mut self) {
        self.sync_enabled = !self.sync_enabled;
        if self.sync_enabled {
            let primary = self
                .monitors
                .iter()
                .find(|m| m.is_primary)
                .or_else(|| self.monitors.first())
                .cloned();
            if let Some(p) = primary {
                // Đồng bộ độ sáng DDC/CI riêng giữa các màn hình có phần cứng DDC/CI
                if p.is_hardware {
                    for i in 0..self.monitors.len() {
                        if self.monitors[i].is_hardware {
                            self.apply_single_brightness(i, p.brightness);
                        }
                    }
                }
                // Đồng bộ Filter của màn phụ VGA (và các màn khác) theo mức Filter của màn chính nếu Filter đang bật
                if self.is_monitor_filter_on(&p) {
                    let flvl = self.monitor_filter_level(&p);
                    for i in 0..self.monitors.len() {
                        self.apply_single_filter_level(i, flvl);
                    }
                }
            }
        }
        self.persist_config();
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    /// Quét màn hình và áp dụng độ sáng:
    /// - Khi `apply_saved = true` (lúc mở máy / thức dậy từ Sleep / bấm Áp dụng lại): khôi phục chính xác mức % đã lưu cho cả màn hình chính DDC/CI và màn hình phụ Overlay.
    /// - Khi `apply_saved = false` (khi người dùng mở popup xem): đọc đúng mức thực tế mà không ghi đè mất file đã lưu.
    fn refresh_monitors(&mut self, apply_saved: bool) {
        self.monitors = enumerate_monitors(&self.saved_levels);

        let primary_saved = self
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.monitors.first())
            .and_then(|m| self.saved_levels.get(&m.id).copied());

        let live_primary_level = self
            .monitors
            .iter()
            .find(|m| m.is_primary && m.is_hardware)
            .or_else(|| self.monitors.first())
            .map(|m| m.brightness)
            .unwrap_or(50);

        let effective_primary = if apply_saved && self.restore_on_startup {
            primary_saved.unwrap_or(live_primary_level)
        } else {
            live_primary_level
        };

        let primary_filter_target = self
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.monitors.first())
            .filter(|m| self.is_monitor_filter_on(m))
            .map(|m| self.monitor_filter_level(m));

        for i in 0..self.monitors.len() {
            let own_saved = self.saved_levels.get(&self.monitors[i].id).copied();
            if self.monitors[i].is_hardware {
                if apply_saved && self.restore_on_startup {
                    let target = resolve_restore_target(
                        true,
                        self.sync_enabled,
                        primary_saved,
                        own_saved,
                        self.monitors[i].brightness,
                    );
                    self.monitors[i].brightness = target;
                    let raw = percent_to_raw(
                        target,
                        self.monitors[i].min_raw,
                        self.monitors[i].max_raw,
                    );
                    self.ddc_worker
                        .schedule(&self.monitors[i].id, self.monitors[i].hmonitor, raw);
                } else if self.sync_enabled
                    && !self.monitors[i].is_primary
                    && self.monitors[i].brightness != effective_primary
                {
                    self.monitors[i].brightness = effective_primary;
                    let raw = percent_to_raw(
                        effective_primary,
                        self.monitors[i].min_raw,
                        self.monitors[i].max_raw,
                    );
                    self.ddc_worker
                        .schedule(&self.monitors[i].id, self.monitors[i].hmonitor, raw);
                }
            } else {
                // Màn hình không có DDC/CI (VGA): chỉ bám theo mức Filter của màn chính (nếu bật Đồng bộ & Filter), không bao giờ ghi đè bằng độ sáng DDC
                let target = resolve_software_target(
                    self.sync_enabled,
                    primary_filter_target,
                    own_saved,
                    self.monitors[i].brightness,
                );
                self.monitors[i].brightness = target;
            }
            self.apply_overlay_for_monitor(i);
        }
        if !self.filter_enabled {
            self.overlay.destroy_all();
        }
        self.resize_and_position();
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn resize_and_position(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) as i32 };
        if dpi > 0 {
            self.dpi = dpi;
        }
        let (w, h) = self.popup_dimensions();
        let mut work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as *mut _, 0);
        }
        let margin = scale(BASE_GAP_MARGIN, self.dpi);
        let x = (work.right - w - margin).max(work.left);
        let y = (work.bottom - h - margin).max(work.top);

        let flags = if self.visible { SWP_SHOWWINDOW } else { 0 };
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, flags) };
    }

    fn show_popup(&mut self) {
        let fg_before = unsafe { GetForegroundWindow() };
        self.prev_hwnd = if !fg_before.is_null()
            && fg_before != self.hwnd
            && !is_shell_taskbar_window(fg_before)
        {
            fg_before
        } else {
            std::ptr::null_mut()
        };
        self.refresh_monitors(false);
        self.hover = HoverTarget::None;
        self.visible = true;
        self.last_shown = Instant::now();
        self.resize_and_position();
        force_foreground_window(self.hwnd);
        self.was_activated = unsafe { GetForegroundWindow() == self.hwnd };
        unsafe {
            SetTimer(self.hwnd, OUTSIDE_CLICK_TIMER_ID, OUTSIDE_POLL_MS, None);
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
    }

    fn hide_popup(&mut self, restore_prev: bool) {
        self.visible = false;
        self.was_activated = false;
        self.last_hidden = Instant::now();
        self.dragging = None;
        self.hover = HoverTarget::None;
        self.tracking_mouse = false;
        let prev = self.prev_hwnd;
        self.prev_hwnd = std::ptr::null_mut();
        unsafe {
            KillTimer(self.hwnd, OUTSIDE_CLICK_TIMER_ID);
            ShowWindow(self.hwnd, SW_HIDE);
            if restore_prev && !prev.is_null() && IsWindow(prev) != 0 {
                SetForegroundWindow(prev);
            }
        }
    }

    fn toggle_popup(&mut self) {
        if self.visible {
            self.hide_popup(true);
        } else {
            if should_ignore_tray_reopen(self.last_hidden.elapsed().as_millis()) {
                return;
            }
            self.show_popup();
        }
    }

    fn apply_single_brightness(&mut self, idx: usize, new_val: u32) {
        let Some(mon_snapshot) = self.monitors.get(idx).cloned() else {
            return;
        };
        let clamped = new_val.min(100);
        // Luôn ghi nhận mức % người dùng vừa chỉnh cho cả màn hình DDC/CI lẫn Overlay để khôi phục khi mở lại máy
        self.saved_levels.insert(mon_snapshot.id.clone(), clamped);
        self.config_dirty = true;
        let changed = mon_snapshot.brightness != clamped;
        if let Some(mon) = self.monitors.get_mut(idx) {
            mon.brightness = clamped;
        }

        if mon_snapshot.is_hardware {
            if changed {
                let raw = percent_to_raw(clamped, mon_snapshot.min_raw, mon_snapshot.max_raw);
                self.ddc_worker
                    .schedule(&mon_snapshot.id, mon_snapshot.hmonitor, raw);
            }
        } else {
            // Màn hình không có DDC/CI (Overlay/VGA): luôn đồng bộ trực tiếp với lớp phủ Filter, không đụng phần cứng
            self.filter_levels.remove(&mon_snapshot.id);
            if clamped < 100 {
                if !self.filter_enabled {
                    // Tự bật công tắc Filter tổng để màn VGA ăn đồng bộ, nhưng vẫn giữ nguyên màn DDC ở trạng thái tắt Filter
                    self.filter_enabled = true;
                    for other in &self.monitors {
                        if other.id != mon_snapshot.id && other.is_hardware {
                            self.monitor_filters.entry(other.id.clone()).or_insert(false);
                        }
                    }
                }
                self.monitor_filters.insert(mon_snapshot.id.clone(), true);
            } else {
                self.monitor_filters.insert(mon_snapshot.id.clone(), false);
            }
        }
        self.apply_overlay_for_monitor(idx);
    }

    fn set_monitor_brightness(&mut self, idx: usize, new_val: u32) {
        let Some(is_hw) = self.monitors.get(idx).map(|m| m.is_hardware) else {
            return;
        };
        if !is_hw {
            // Màn hình không có DDC/CI (VGA): thanh chính chính là thanh Filter -> đi qua luồng đồng bộ Filter, không đụng độ sáng DDC màn chính
            self.set_monitor_filter_level(idx, new_val);
            return;
        }
        if self.sync_enabled {
            // Kéo độ sáng DDC màn chính: chỉ đồng bộ với các màn hình DDC khác, tuyệt đối không dính sang màn VGA
            for i in 0..self.monitors.len() {
                if self.monitors[i].is_hardware {
                    self.apply_single_brightness(i, new_val);
                }
            }
        } else {
            self.apply_single_brightness(idx, new_val);
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    fn update_drag(&mut self, x: i32) {
        let Some(target) = self.dragging else {
            return;
        };
        match target {
            DragTarget::Main(idx) => {
                if idx >= self.monitors.len() {
                    return;
                }
                let (left, right, _) = self.slider_bounds(idx);
                let value = slider_x_to_brightness(x, left, right, 0);
                self.set_monitor_brightness(idx, value);
            }
            DragTarget::Filter(idx) => {
                if idx >= self.monitors.len() {
                    return;
                }
                let (left, right, _) = self.filter_slider_bounds(idx);
                let value = slider_x_to_brightness(x, left, right, 0);
                self.set_monitor_filter_level(idx, value);
            }
        }
    }

    fn show_context_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let is_en = self.language == Language::En;
            let open_txt = to_wide(if is_en { "Open Brightness Panel" } else { "Mở bảng điều chỉnh" });
            let refresh_txt = to_wide(if is_en { "Re-apply Saved Brightness" } else { "Áp dụng lại độ sáng đã lưu" });
            let restore_txt = to_wide(if is_en { "Restore Brightness on Startup" } else { "Khôi phục độ sáng khi mở máy" });
            let auto_txt = to_wide(if is_en { "Run at Windows Startup" } else { "Khởi động cùng Windows" });
            let lang_txt = to_wide(if is_en { "Language" } else { "Ngôn ngữ" });
            let vi_txt = to_wide("Tiếng Việt");
            let en_txt = to_wide("English");
            let exit_txt = to_wide(if is_en { "Exit" } else { "Thoát" });

            AppendMenuW(menu, MF_STRING, IDM_OPEN, open_txt.as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_REFRESH, refresh_txt.as_ptr());
            let restore_flag = MF_STRING
                | if self.restore_on_startup {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            AppendMenuW(menu, restore_flag, IDM_RESTORE_ON_STARTUP, restore_txt.as_ptr());
            let auto_flag = MF_STRING
                | if autostart::is_enabled() {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            AppendMenuW(menu, auto_flag, IDM_AUTOSTART, auto_txt.as_ptr());

            let lang_menu = CreatePopupMenu();
            if !lang_menu.is_null() {
                let vi_flag = MF_STRING | if !is_en { MF_CHECKED } else { MF_UNCHECKED };
                let en_flag = MF_STRING | if is_en { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(lang_menu, vi_flag, IDM_LANG_VI, vi_txt.as_ptr());
                AppendMenuW(lang_menu, en_flag, IDM_LANG_EN, en_txt.as_ptr());
                AppendMenuW(menu, MF_POPUP, lang_menu as usize, lang_txt.as_ptr());
            }

            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_EXIT, exit_txt.as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            TrackPopupMenu(
                menu,
                TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            );
            DestroyMenu(menu);
        }
    }

    fn paint(&self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            if hdc.is_null() {
                return;
            }
            let (w, h) = self.popup_dimensions();
            let mut canvas = Canvas::new(w, h);
            self.render_shapes(&mut canvas);

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let mem_dc = CreateCompatibleDC(hdc);
            let dib = CreateDIBSection(
                hdc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                std::ptr::null_mut(),
                0,
            );
            if !dib.is_null() && !bits_ptr.is_null() {
                let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (w * h) as usize);
                dst.copy_from_slice(canvas.as_slice());
                let old_bmp = SelectObject(mem_dc, dib as HGDIOBJ);
                self.render_texts(mem_dc, w);
                BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
                SelectObject(mem_dc, old_bmp);
                DeleteObject(dib as HGDIOBJ);
            }
            DeleteDC(mem_dc);
            EndPaint(self.hwnd, &ps);
        }
    }

    fn render_shapes(&self, canvas: &mut Canvas) {
        canvas.fill_fluent_backdrop();
        let dpi_f = self.dpi as f32 / 96.0;

        // Biểu tượng mặt trời nhỏ góc trên trái
        let pad_x = scale(BASE_PADDING_X, self.dpi) as f32;
        canvas.draw_mini_sun(
            pad_x + 9.0 * dpi_f,
            24.0 * dpi_f,
            dpi_f,
            theme::ACCENT_END,
        );

        // Nút bật/tắt Filter nằm ngay bên trái nút Đồng bộ
        {
            let fbtn = self.filter_button_rect();
            let hovered = self.hover == HoverTarget::FilterButton;
            let (fill, border) = if self.filter_enabled {
                (
                    if hovered { theme::ACCENT_TINT_HOVER } else { theme::ACCENT_TINT },
                    theme::ACCENT_BORDER,
                )
            } else {
                (
                    if hovered { theme::CARD_HOVER } else { theme::CARD_BG },
                    if hovered { theme::CARD_BORDER_HOVER } else { theme::CARD_BORDER },
                )
            };
            canvas.fill_rounded_rect(
                fbtn.left as f32,
                fbtn.top as f32,
                (fbtn.right - fbtn.left) as f32,
                (fbtn.bottom - fbtn.top) as f32,
                13.0 * dpi_f,
                fill,
                Some(border),
            );
        }

        // Nút Đồng bộ góc trên phải
        if self.monitors.len() > 1 {
            let btn = self.sync_button_rect();
            let hovered = self.hover == HoverTarget::SyncButton;
            let (fill, border) = if self.sync_enabled {
                (
                    if hovered { theme::ACCENT_TINT_HOVER } else { theme::ACCENT_TINT },
                    theme::ACCENT_BORDER,
                )
            } else {
                (
                    if hovered { theme::CARD_HOVER } else { theme::CARD_BG },
                    if hovered { theme::CARD_BORDER_HOVER } else { theme::CARD_BORDER },
                )
            };
            canvas.fill_rounded_rect(
                btn.left as f32,
                btn.top as f32,
                (btn.right - btn.left) as f32,
                (btn.bottom - btn.top) as f32,
                13.0 * dpi_f,
                fill,
                Some(border),
            );
        }

        // Các thẻ màn hình
        for (idx, mon) in self.monitors.iter().enumerate() {
            let card = self.row_rect(idx);
            let active = matches!(
                self.hover,
                HoverTarget::Row(i)
                    | HoverTarget::RowFilter(i)
                    | HoverTarget::RowExpand(i)
                    | HoverTarget::RowFilterSlider(i)
                    if i == idx
            ) || matches!(
                self.dragging,
                Some(DragTarget::Main(i)) | Some(DragTarget::Filter(i)) if i == idx
            );
            let card_bg = if active { theme::CARD_HOVER } else { theme::CARD_BG };
            let card_border = if active { theme::CARD_BORDER_HOVER } else { theme::CARD_BORDER };
            canvas.fill_rounded_rect(
                card.left as f32,
                card.top as f32,
                (card.right - card.left) as f32,
                (card.bottom - card.top) as f32,
                12.0 * dpi_f,
                card_bg,
                Some(card_border),
            );

            // Nút Filter riêng của từng màn hình nằm ngay bên trái nhãn DDC/CI hoặc Overlay
            let rf = self.row_filter_button_rect(idx);
            let rf_on = self.is_monitor_filter_on(mon);
            let rf_hover = self.hover == HoverTarget::RowFilter(idx);
            let (rf_fill, rf_border) = if rf_on {
                (
                    if rf_hover { theme::ACCENT_TINT_HOVER } else { theme::ACCENT_TINT },
                    theme::ACCENT_BORDER,
                )
            } else {
                (
                    if rf_hover { theme::CARD_HOVER } else { theme::CARD_BG },
                    if rf_hover { theme::CARD_BORDER_HOVER } else { theme::CARD_BORDER },
                )
            };
            canvas.fill_rounded_rect(
                rf.left as f32,
                rf.top as f32,
                (rf.right - rf.left) as f32,
                (rf.bottom - rf.top) as f32,
                10.0 * dpi_f,
                rf_fill,
                Some(rf_border),
            );

            // Pill badge DDC/CI hoặc Overlay
            let badge = self.row_badge_rect(idx);
            let badge_bg = if mon.is_hardware { theme::BADGE_HW_BG } else { theme::BADGE_SW_BG };
            canvas.fill_rounded_rect(
                badge.left as f32,
                badge.top as f32,
                (badge.right - badge.left) as f32,
                (badge.bottom - badge.top) as f32,
                10.0 * dpi_f,
                badge_bg,
                None,
            );

            // Nút sổ xuống (v / ^) bên phải nhãn DDC/CI để mở thanh chỉnh Filter riêng
            if let Some(exp) = self.row_expand_button_rect(idx) {
                let exp_hover = self.hover == HoverTarget::RowExpand(idx);
                let expanded = self.is_row_expanded(idx);
                let (e_fill, e_border) = if expanded {
                    (
                        if exp_hover { theme::ACCENT_TINT_HOVER } else { theme::ACCENT_TINT },
                        theme::ACCENT_BORDER,
                    )
                } else {
                    (
                        if exp_hover { theme::CARD_HOVER } else { theme::CARD_BG },
                        if exp_hover { theme::CARD_BORDER_HOVER } else { theme::CARD_BORDER },
                    )
                };
                canvas.fill_rounded_rect(
                    exp.left as f32,
                    exp.top as f32,
                    (exp.right - exp.left) as f32,
                    (exp.bottom - exp.top) as f32,
                    10.0 * dpi_f,
                    e_fill,
                    Some(e_border),
                );
            }

            // Thanh trượt chính (DDC/CI hoặc Overlay)
            let (s_left, s_right, s_y) = self.slider_bounds(idx);
            let track_h = 4.5 * dpi_f;
            let track_w = (s_right - s_left).max(1) as f32;
            let fill_w = track_w * (mon.brightness.min(100) as f32 / 100.0);
            let track_y = s_y as f32 - track_h * 0.5;

            canvas.fill_rounded_rect(
                s_left as f32,
                track_y,
                track_w,
                track_h,
                track_h * 0.5,
                theme::TRACK_BG,
                None,
            );
            canvas.fill_rounded_gradient_h(
                s_left as f32,
                track_y,
                fill_w,
                track_h,
                track_h * 0.5,
                theme::ACCENT_START,
                theme::ACCENT_END,
            );

            let thumb_x = s_left as f32 + fill_w;
            let thumb_y = s_y as f32;
            let outer_r = 9.0 * dpi_f;
            let inner_r = if self.dragging == Some(DragTarget::Main(idx)) {
                4.2 * dpi_f
            } else if active {
                5.6 * dpi_f
            } else {
                4.8 * dpi_f
            };
            canvas.fill_circle(thumb_x, thumb_y + 1.0 * dpi_f, outer_r + 0.8 * dpi_f, theme::THUMB_RING);
            canvas.fill_circle(thumb_x, thumb_y, outer_r, theme::THUMB_OUTER);
            canvas.fill_circle(thumb_x, thumb_y, inner_r, theme::THUMB_INNER);

            // Phần sổ xuống: thanh trượt Filter riêng cho màn hình có DDC/CI
            if self.is_row_expanded(idx) {
                let div_y = (card.top + scale(74, self.dpi)) as f32;
                canvas.fill_rounded_rect(
                    (card.left + scale(14, self.dpi)) as f32,
                    div_y,
                    (card.right - card.left - scale(28, self.dpi)) as f32,
                    1.0 * dpi_f,
                    0.5,
                    theme::CARD_BORDER,
                    None,
                );

                let flvl = self.monitor_filter_level(mon);
                let (fl_left, fl_right, fl_y) = self.filter_slider_bounds(idx);
                let f_track_w = (fl_right - fl_left).max(1) as f32;
                let f_fill_w = f_track_w * (flvl as f32 / 100.0);
                let f_track_y = fl_y as f32 - track_h * 0.5;

                canvas.fill_rounded_rect(
                    fl_left as f32,
                    f_track_y,
                    f_track_w,
                    track_h,
                    track_h * 0.5,
                    theme::TRACK_BG,
                    None,
                );
                canvas.fill_rounded_gradient_h(
                    fl_left as f32,
                    f_track_y,
                    f_fill_w,
                    track_h,
                    track_h * 0.5,
                    theme::ACCENT_START,
                    theme::ACCENT_END,
                );

                let f_thumb_x = fl_left as f32 + f_fill_w;
                let f_thumb_y = fl_y as f32;
                let f_inner_r = if self.dragging == Some(DragTarget::Filter(idx)) {
                    4.2 * dpi_f
                } else if self.hover == HoverTarget::RowFilterSlider(idx) {
                    5.6 * dpi_f
                } else {
                    4.8 * dpi_f
                };
                canvas.fill_circle(f_thumb_x, f_thumb_y + 1.0 * dpi_f, outer_r + 0.8 * dpi_f, theme::THUMB_RING);
                canvas.fill_circle(f_thumb_x, f_thumb_y, outer_r, theme::THUMB_OUTER);
                canvas.fill_circle(f_thumb_x, f_thumb_y, f_inner_r, theme::THUMB_INNER);
            }
        }
    }

    unsafe fn render_texts(&self, dc: HDC, _w: i32) {
        SetBkMode(dc, TRANSPARENT as i32);
        let title_font = create_ui_font(scale(15, self.dpi), FW_SEMIBOLD as i32);
        let label_font = create_ui_font(scale(13, self.dpi), FW_SEMIBOLD as i32);
        let value_font = create_ui_font(scale(14, self.dpi), FW_BOLD as i32);
        let badge_font = create_ui_font(scale(11, self.dpi), FW_SEMIBOLD as i32);

        // Tiêu đề cửa sổ (co gọn lề phải để chừa chỗ cho nút Filter và nút Đồng bộ)
        let old = SelectObject(dc, title_font as HGDIOBJ);
        SetTextColor(dc, theme::TEXT_PRIMARY);
        let pad = scale(BASE_PADDING_X, self.dpi);
        let fbtn = self.filter_button_rect();
        let mut t_rect = RECT {
            left: pad + scale(24, self.dpi),
            top: scale(10, self.dpi),
            right: (fbtn.left - scale(8, self.dpi)).max(pad + scale(80, self.dpi)),
            bottom: scale(BASE_HEADER_H - 8, self.dpi),
        };
        let is_en = self.language == Language::En;
        let title = to_wide(if is_en { "Brightness" } else { "Độ sáng" });
        DrawTextW(dc, title.as_ptr(), -1, &mut t_rect, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Chữ nút Filter
        {
            SelectObject(dc, badge_font as HGDIOBJ);
            SetTextColor(
                dc,
                if self.filter_enabled { theme::TEXT_ACCENT } else { theme::TEXT_SECONDARY },
            );
            let mut fb = fbtn;
            let f_w = to_wide("Filter");
            DrawTextW(dc, f_w.as_ptr(), -1, &mut fb, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        // Chữ nút Đồng bộ
        if self.monitors.len() > 1 {
            SelectObject(dc, badge_font as HGDIOBJ);
            SetTextColor(
                dc,
                if self.sync_enabled { theme::TEXT_ACCENT } else { theme::TEXT_SECONDARY },
            );
            let mut btn = self.sync_button_rect();
            let sync_w = to_wide(if is_en { "Sync" } else { "Đồng bộ" });
            DrawTextW(dc, sync_w.as_ptr(), -1, &mut btn, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        // Chữ từng thẻ màn hình (kèm số thứ tự (1), (2)... với (1) luôn là màn hình chính)
        for (idx, mon) in self.monitors.iter().enumerate() {
            let card = self.row_rect(idx);
            let (_, s_right, s_y) = self.slider_bounds(idx);

            let rf = self.row_filter_button_rect(idx);
            SelectObject(dc, label_font as HGDIOBJ);
            SetTextColor(dc, theme::TEXT_PRIMARY);
            let mut name_r = RECT {
                left: card.left + scale(14, self.dpi),
                top: card.top + scale(11, self.dpi),
                right: (rf.left - scale(8, self.dpi)).max(card.left + scale(80, self.dpi)),
                bottom: card.top + scale(31, self.dpi),
            };
            let display_name = format_monitor_label(&mon.name, idx);
            let name_w = to_wide(&display_name);
            DrawTextW(
                dc,
                name_w.as_ptr(),
                -1,
                &mut name_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            // Chữ nút Filter riêng của từng màn hình
            SelectObject(dc, badge_font as HGDIOBJ);
            SetTextColor(
                dc,
                if self.is_monitor_filter_on(mon) {
                    theme::TEXT_ACCENT
                } else {
                    theme::TEXT_SECONDARY
                },
            );
            let mut rf_r = rf;
            let rf_w = to_wide("Filter");
            DrawTextW(dc, rf_w.as_ptr(), -1, &mut rf_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            // Chữ trong pill badge
            SelectObject(dc, badge_font as HGDIOBJ);
            SetTextColor(
                dc,
                if mon.is_hardware { theme::TEXT_ACCENT } else { theme::TEXT_WARM },
            );
            let mut badge_r = self.row_badge_rect(idx);
            let badge_w = to_wide(if mon.is_hardware { "DDC/CI" } else { "Overlay" });
            DrawTextW(dc, badge_w.as_ptr(), -1, &mut badge_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            // Ký hiệu mũi tên sổ xuống / thu gọn cho màn DDC/CI
            if let Some(mut exp_r) = self.row_expand_button_rect(idx) {
                SetTextColor(
                    dc,
                    if self.is_row_expanded(idx) {
                        theme::TEXT_ACCENT
                    } else {
                        theme::TEXT_SECONDARY
                    },
                );
                let arrow_w = to_wide(if self.is_row_expanded(idx) { "^" } else { "v" });
                DrawTextW(dc, arrow_w.as_ptr(), -1, &mut exp_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }

            // Số phần trăm bên phải thanh trượt chính
            SelectObject(dc, value_font as HGDIOBJ);
            SetTextColor(dc, theme::TEXT_PRIMARY);
            let mut pct_r = RECT {
                left: s_right + scale(8, self.dpi),
                top: s_y - scale(12, self.dpi),
                right: card.right - scale(12, self.dpi),
                bottom: s_y + scale(12, self.dpi),
            };
            let pct_w = to_wide(&format!("{}%", mon.brightness));
            DrawTextW(dc, pct_w.as_ptr(), -1, &mut pct_r, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

            // Nhãn & phần trăm thanh trượt Filter khi thẻ đang sổ xuống
            if self.is_row_expanded(idx) {
                let (_, fl_right, fl_y) = self.filter_slider_bounds(idx);
                SelectObject(dc, badge_font as HGDIOBJ);
                SetTextColor(dc, theme::TEXT_SECONDARY);
                let mut fl_lbl = RECT {
                    left: card.left + scale(14, self.dpi),
                    top: fl_y - scale(10, self.dpi),
                    right: card.left + scale(50, self.dpi),
                    bottom: fl_y + scale(10, self.dpi),
                };
                let fl_txt = to_wide("Filter");
                DrawTextW(dc, fl_txt.as_ptr(), -1, &mut fl_lbl, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                SelectObject(dc, value_font as HGDIOBJ);
                SetTextColor(
                    dc,
                    if self.is_monitor_filter_on(mon) {
                        theme::TEXT_ACCENT
                    } else {
                        theme::TEXT_SECONDARY
                    },
                );
                let mut fl_pct = RECT {
                    left: fl_right + scale(8, self.dpi),
                    top: fl_y - scale(12, self.dpi),
                    right: card.right - scale(12, self.dpi),
                    bottom: fl_y + scale(12, self.dpi),
                };
                let fl_val = to_wide(&format!("{}%", self.monitor_filter_level(mon)));
                DrawTextW(dc, fl_val.as_ptr(), -1, &mut fl_pct, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
            }
        }

        SelectObject(dc, old);
        DeleteObject(title_font as HGDIOBJ);
        DeleteObject(label_font as HGDIOBJ);
        DeleteObject(value_font as HGDIOBJ);
        DeleteObject(badge_font as HGDIOBJ);
    }
}

fn hit(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

unsafe fn create_ui_font(height: i32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI Variable Text");
    let font = CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        0,
        face.as_ptr(),
    );
    if !font.is_null() {
        return font;
    }
    let fallback = to_wide("Segoe UI");
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        0,
        fallback.as_ptr(),
    )
}

fn create_sun_icon() -> HICON {
    const SIZE: i32 = 32;
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = SIZE;
    bmi.bmiHeader.biHeight = -SIZE;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    let color_bmp: HBITMAP = unsafe {
        CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, std::ptr::null_mut(), 0)
    };
    let mask_bmp = unsafe { CreateCompatibleBitmap(screen_dc, SIZE, SIZE) };
    unsafe { ReleaseDC(std::ptr::null_mut(), screen_dc) };

    if color_bmp.is_null() || bits_ptr.is_null() {
        return std::ptr::null_mut();
    }

    let pixels =
        unsafe { std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (SIZE * SIZE) as usize) };
    draw_sun_pixels(pixels, SIZE);

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let icon = unsafe { CreateIconIndirect(&icon_info) };
    unsafe {
        DeleteObject(color_bmp as HGDIOBJ);
        DeleteObject(mask_bmp as HGDIOBJ);
    }
    icon
}

fn draw_sun_pixels(pixels: &mut [u32], size: i32) {
    let center = (size as f32 - 1.0) / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let mut alpha = 0.0f32;

            if dist <= 6.2 {
                alpha = (6.2 - dist).clamp(0.0, 1.0);
            }
            if (8.5..=13.5).contains(&dist) {
                let angle = dy.atan2(dx);
                let sector = (angle.rem_euclid(std::f32::consts::FRAC_PI_4)
                    - std::f32::consts::FRAC_PI_8)
                    .abs();
                let perp = dist * sector;
                if perp < 1.6 {
                    alpha = alpha.max((1.6 - perp).clamp(0.0, 1.0));
                }
            }

            let a = (alpha * 255.0) as u32;
            let c = (255 * a) / 255;
            pixels[(y * size + x) as usize] = (a << 24) | (c << 16) | (c << 8) | c;
        }
    }
}

fn tray_tooltip_text(lang: Language) -> &'static str {
    match lang {
        Language::En => "BrightTray - Monitor Brightness Control",
        Language::Vi => "BrightTray - Chỉnh độ sáng màn hình",
    }
}

pub fn format_monitor_label(name: &str, idx: usize) -> String {
    format!("{} ({})", name.trim(), idx + 1)
}

fn add_tray_icon(hwnd: HWND, icon: HICON, lang: Language) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_ICON;
    nid.hIcon = icon;

    let tip = to_wide(tray_tooltip_text(lang));
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
}

fn update_tray_tooltip(hwnd: HWND, lang: Language) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_TIP;

    let tip = to_wide(tray_tooltip_text(lang));
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

fn apply_win11_window_style(hwnd: HWND) {
    let dark_mode: i32 = 1;
    let corner_round: u32 = 2; // DWMWCP_ROUND
    let border_color: u32 = theme::DWM_BORDER;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_mode as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner_round as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &border_color as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

unsafe fn get_state<'a>(hwnd: HWND) -> Option<&'a mut AppState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    ptr.as_mut()
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_ICON => {
            if let Some(state) = get_state(hwnd) {
                match lparam as u32 {
                    WM_LBUTTONUP => state.toggle_popup(),
                    WM_RBUTTONUP => state.show_context_menu(),
                    _ => {}
                }
            }
            0
        }
        WM_COMMAND => {
            if let Some(state) = get_state(hwnd) {
                match wparam & 0xFFFF {
                    IDM_OPEN => state.show_popup(),
                    IDM_REFRESH => state.refresh_monitors(true),
                    IDM_RESTORE_ON_STARTUP => {
                        state.restore_on_startup = !state.restore_on_startup;
                        state.persist_config();
                    }
                    IDM_AUTOSTART => {
                        let currently = autostart::is_enabled();
                        autostart::set_enabled(!currently);
                    }
                    IDM_LANG_VI => {
                        state.language = Language::Vi;
                        state.persist_config();
                        update_tray_tooltip(hwnd, state.language);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    IDM_LANG_EN => {
                        state.language = Language::En;
                        state.persist_config();
                        update_tray_tooltip(hwnd, state.language);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    IDM_EXIT => {
                        state.overlay.destroy_all();
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_ACTIVATE => {
            if let Some(state) = get_state(hwnd) {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                    if state.visible {
                        state.hide_popup(false);
                    }
                } else {
                    state.was_activated = true;
                }
            }
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE as usize {
                if let Some(state) = get_state(hwnd) {
                    state.hide_popup(true);
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                match state.hit_test_hover(x, y) {
                    HoverTarget::FilterButton => state.toggle_filter(),
                    HoverTarget::SyncButton => state.toggle_sync(),
                    HoverTarget::RowFilter(idx) => state.toggle_monitor_filter(idx),
                    HoverTarget::RowExpand(idx) => state.toggle_row_expand(idx),
                    HoverTarget::RowFilterSlider(idx) => {
                        state.dragging = Some(DragTarget::Filter(idx));
                        SetCapture(hwnd);
                        state.update_drag(x);
                    }
                    HoverTarget::Row(idx) => {
                        state.dragging = Some(DragTarget::Main(idx));
                        SetCapture(hwnd);
                        state.update_drag(x);
                    }
                    HoverTarget::None => {}
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if !state.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    state.tracking_mouse = true;
                }
                if state.dragging.is_some() {
                    state.update_drag(x);
                } else {
                    let new_hover = state.hit_test_hover(x, y);
                    if new_hover != state.hover {
                        state.hover = new_hover;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            if let Some(state) = get_state(hwnd) {
                state.tracking_mouse = false;
                if state.hover != HoverTarget::None {
                    state.hover = HoverTarget::None;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                if state.dragging.is_some() {
                    state.dragging = None;
                    ReleaseCapture();
                    if state.config_dirty {
                        state.persist_config();
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state(hwnd) {
                let delta = ((wparam >> 16) & 0xFFFF) as i16;
                let step: i32 = if delta > 0 { 5 } else { -5 };
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let mut win_rect: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut win_rect);
                let rel_x = pt.x - win_rect.left;
                let rel_y = pt.y - win_rect.top;
                match state.hit_test_hover(rel_x, rel_y) {
                    HoverTarget::Row(idx) => {
                        let cur = state.monitors[idx].brightness as i32;
                        let next = (cur + step).clamp(0, 100) as u32;
                        state.set_monitor_brightness(idx, next);
                        if state.config_dirty {
                            state.persist_config();
                        }
                    }
                    HoverTarget::RowFilterSlider(idx) => {
                        let cur = state.monitor_filter_level(&state.monitors[idx]) as i32;
                        let next = (cur + step).clamp(0, 100) as u32;
                        state.set_monitor_filter_level(idx, next);
                        if state.config_dirty {
                            state.persist_config();
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_TIMER => {
            if wparam == STARTUP_SYNC_TIMER_ID {
                KillTimer(hwnd, STARTUP_SYNC_TIMER_ID);
                if let Some(state) = get_state(hwnd) {
                    state.refresh_monitors(true);
                }
            } else if wparam == STARTUP_RETRY_TIMER_ID {
                KillTimer(hwnd, STARTUP_RETRY_TIMER_ID);
                if let Some(state) = get_state(hwnd) {
                    state.refresh_monitors(true);
                }
            } else if wparam == OUTSIDE_CLICK_TIMER_ID {
                if let Some(state) = get_state(hwnd) {
                    if state.visible && state.dragging.is_none() {
                        let focused = GetForegroundWindow() == hwnd;
                        if focused {
                            state.was_activated = true;
                        } else if state.was_activated
                            || (state.last_shown.elapsed() > Duration::from_millis(250)
                                && is_mouse_clicked_outside(hwnd))
                        {
                            state.hide_popup(false);
                        }
                    }
                }
            }
            0
        }
        WM_DISPLAYCHANGE => {
            // Khi màn hình thức dậy từ Sleep hoặc đổi độ phân giải thì hẹn khôi phục lại độ sáng đã lưu sau 1.5 giây
            SetTimer(hwnd, STARTUP_SYNC_TIMER_ID, 1500, None);
            0
        }
        WM_POWERBROADCAST => {
            if wparam == PBT_APMRESUMEAUTOMATIC {
                SetTimer(hwnd, STARTUP_SYNC_TIMER_ID, 2000, None);
            }
            0
        }
        WM_PAINT => {
            if let Some(state) = get_state(hwnd) {
                state.paint();
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, STARTUP_SYNC_TIMER_ID);
            KillTimer(hwnd, STARTUP_RETRY_TIMER_ID);
            KillTimer(hwnd, OUTSIDE_CLICK_TIMER_ID);
            remove_tray_icon(hwnd);
            if let Some(state) = get_state(hwnd) {
                if state.config_dirty {
                    state.persist_config();
                }
                state.overlay.destroy_all();
                if !state.tray_icon.is_null() {
                    DestroyIcon(state.tray_icon);
                }
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_app() {
    let class_name = to_wide(POPUP_CLASS);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(popup_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe { RegisterClassW(&wc) };

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            to_wide("BrightTray").as_ptr(),
            WS_POPUP,
            0,
            0,
            BASE_WIDTH,
            220,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    apply_win11_window_style(hwnd);
    let tray_icon = create_sun_icon();
    let saved_cfg = config::load();
    let mut state = Box::new(AppState {
        hwnd,
        tray_icon,
        monitors: Vec::new(),
        saved_levels: saved_cfg.saved_levels,
        monitor_filters: saved_cfg.monitor_filters,
        filter_levels: saved_cfg.filter_levels,
        expanded_rows: saved_cfg.expanded_rows,
        sync_enabled: saved_cfg.sync_enabled,
        filter_enabled: saved_cfg.filter_enabled,
        restore_on_startup: saved_cfg.restore_on_startup,
        language: saved_cfg.language,
        config_dirty: false,
        ddc_worker: DdcWorker::start(),
        overlay: OverlayManager::new(),
        dragging: None,
        hover: HoverTarget::None,
        tracking_mouse: false,
        visible: false,
        was_activated: false,
        prev_hwnd: std::ptr::null_mut(),
        last_shown: Instant::now() - Duration::from_secs(10),
        last_hidden: Instant::now() - Duration::from_secs(10),
        dpi: 96,
    });

    // Áp dụng ngay độ sáng đã lưu (không ghi đè ngược config.ini khi khởi động!)
    state.refresh_monitors(true);
    let state_ptr = Box::into_raw(state);
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };
    add_tray_icon(hwnd, unsafe { (*state_ptr).tray_icon }, unsafe { (*state_ptr).language });
    unsafe {
        SetTimer(hwnd, STARTUP_SYNC_TIMER_ID, STARTUP_SYNC_DELAY_MS, None);
        SetTimer(hwnd, STARTUP_RETRY_TIMER_ID, STARTUP_RETRY_DELAY_MS, None);
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(state_ptr));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        format_monitor_label, hit, resolve_monitor_filter, resolve_restore_target,
        resolve_software_target, should_ignore_tray_reopen, slider_x_to_brightness,
    };
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn slider_maps_endpoints_and_midpoint() {
        assert_eq!(slider_x_to_brightness(100, 100, 300, 0), 0);
        assert_eq!(slider_x_to_brightness(200, 100, 300, 0), 50);
        assert_eq!(slider_x_to_brightness(300, 100, 300, 0), 100);
    }

    #[test]
    fn slider_clamps_software_minimum() {
        assert_eq!(slider_x_to_brightness(100, 100, 300, 15), 15);
        assert_eq!(slider_x_to_brightness(50, 100, 300, 15), 15);
        assert_eq!(slider_x_to_brightness(500, 100, 300, 15), 100);
    }

    #[test]
    fn sync_mode_only_links_software_monitor_to_primary_filter() {
        // Khi bật Đồng bộ và màn chính đang bật Filter -> màn VGA khớp theo Filter màn chính
        assert_eq!(resolve_software_target(true, Some(50), Some(76), 100), 50);
        // Khi bật Đồng bộ nhưng màn chính tắt Filter -> màn VGA giữ nguyên mức đã lưu, không bị ghi đè bởi DDC
        assert_eq!(resolve_software_target(true, None, Some(65), 100), 65);
        // Khi tắt Đồng bộ -> luôn giữ mức riêng của màn VGA
        assert_eq!(resolve_software_target(false, Some(20), Some(45), 100), 45);
        assert_eq!(resolve_software_target(false, Some(20), None, 80), 80);
    }

    #[test]
    fn startup_restore_applies_saved_levels_for_both_sync_and_independent_modes() {
        // Khi bật khôi phục + đồng bộ: mọi màn hình lấy mức đã lưu của màn hình chính
        assert_eq!(resolve_restore_target(true, true, Some(15), Some(80), 100), 15);
        // Khi bật khôi phục + không đồng bộ: mỗi màn hình lấy mức đã lưu riêng của nó
        assert_eq!(resolve_restore_target(true, false, Some(15), Some(35), 100), 35);
        // Khi chưa có mức lưu riêng: giữ mức phần cứng hiện tại
        assert_eq!(resolve_restore_target(true, false, None, None, 60), 60);
        // Khi tắt chế độ khôi phục: giữ nguyên mức phần cứng hiện tại
        assert_eq!(resolve_restore_target(false, true, Some(15), Some(35), 80), 80);
    }

    #[test]
    fn per_monitor_filter_defaults_clean_for_ddc_and_honors_explicit_toggle() {
        assert!(!resolve_monitor_filter(true, None, true));
        assert!(resolve_monitor_filter(true, None, false));
        assert!(resolve_monitor_filter(true, Some(true), true));
        assert!(!resolve_monitor_filter(true, Some(false), false));
        assert!(!resolve_monitor_filter(false, Some(true), false));
    }

    #[test]
    fn tray_debounce_and_hit_test_work_correctly() {
        assert!(should_ignore_tray_reopen(150));
        assert!(!should_ignore_tray_reopen(300));
        let r = RECT {
            left: 100,
            top: 200,
            right: 476,
            bottom: 420,
        };
        assert!(hit(&r, 200, 300));
        assert!(!hit(&r, 50, 300));
    }

    #[test]
    fn monitor_label_appends_one_based_index() {
        assert_eq!(format_monitor_label("VX2758-2K-PRO", 0), "VX2758-2K-PRO (1)");
        assert_eq!(format_monitor_label("VGA Monitor", 1), "VGA Monitor (2)");
    }
}
