use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const OVERLAY_CLASS: &str = "BrightTrayDimOverlayClass";
// Các mốc hiệu chỉnh độ mờ lớp phủ (alpha 0..=255) khớp với màn hình chính VX2758-2K-PRO:
// 0% -> 175 (tối an toàn), 5% -> 164 (bằng 35% cũ), 50% -> 76 (bằng 70% cũ), 100% -> 0 (tắt phủ)
const ALPHA_AT_0: i32 = 175;
const ALPHA_AT_5: i32 = 164;
const ALPHA_AT_50: i32 = 76;
const ALPHA_AT_100: i32 = 0;

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn lerp_alpha(x: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> u8 {
    let num = (y1 - y0) * (x - x0);
    let den = x1 - x0;
    let rounded = if num >= 0 {
        y0 + (num + den / 2) / den
    } else {
        y0 + (num - den / 2) / den
    };
    rounded.clamp(0, 215) as u8
}

/// Chuyển mức sáng đồng bộ (0..=100) sang độ mờ lớp phủ đen đã hiệu chỉnh.
pub fn brightness_to_overlay_alpha(brightness: u32) -> u8 {
    let b = brightness.min(100) as i32;
    if b >= 100 {
        return ALPHA_AT_100 as u8;
    }
    if b <= 5 {
        return lerp_alpha(b, 0, ALPHA_AT_0, 5, ALPHA_AT_5);
    }
    if b <= 50 {
        return lerp_alpha(b, 5, ALPHA_AT_5, 50, ALPHA_AT_50);
    }
    lerp_alpha(b, 50, ALPHA_AT_50, 100, ALPHA_AT_100)
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub struct OverlayManager {
    registered: bool,
    windows: HashMap<String, HWND>,
}

impl OverlayManager {
    pub fn new() -> Self {
        Self {
            registered: false,
            windows: HashMap::new(),
        }
    }

    fn ensure_class_registered(&mut self) {
        if self.registered {
            return;
        }
        let class_name = to_wide(OVERLAY_CLASS);
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: unsafe { GetStockObject(BLACK_BRUSH) },
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        unsafe { RegisterClassW(&wc) };
        self.registered = true;
    }

    fn get_or_create_window(&mut self, id: &str, rect: RECT) -> HWND {
        if let Some(&hwnd) = self.windows.get(id) {
            return hwnd;
        }
        self.ensure_class_registered();
        let class_name = to_wide(OVERLAY_CLASS);
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if !hwnd.is_null() {
            self.windows.insert(id.to_string(), hwnd);
        }
        hwnd
    }

    /// Cập nhật lớp phủ làm tối đúng tọa độ của màn hình phụ (alpha = 0 thì hủy hẳn cửa sổ phủ để không làm đục màu tấm nền).
    pub fn apply_brightness(&mut self, id: &str, rect: RECT, brightness: u32) {
        let alpha = brightness_to_overlay_alpha(brightness);
        if alpha == 0 {
            self.remove_monitor(id);
            return;
        }

        let hwnd = self.get_or_create_window(id, rect);
        if hwnd.is_null() {
            return;
        }
        unsafe {
            SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Gỡ bỏ hoàn toàn cửa sổ phủ trên 1 màn hình cụ thể (dùng khi màn hình bật lại DDC/CI phần cứng).
    pub fn remove_monitor(&mut self, id: &str) {
        if let Some(hwnd) = self.windows.remove(id) {
            if !hwnd.is_null() {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                    DestroyWindow(hwnd);
                }
            }
        }
    }

    pub fn destroy_all(&mut self) {
        for (_, hwnd) in self.windows.drain() {
            if !hwnd.is_null() {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                    DestroyWindow(hwnd);
                }
            }
        }
    }
}

impl Drop for OverlayManager {
    fn drop(&mut self) {
        self.destroy_all();
    }
}

#[cfg(test)]
mod tests {
    use super::brightness_to_overlay_alpha;

    #[test]
    fn calibrated_key_points_match_main_monitor() {
        assert_eq!(brightness_to_overlay_alpha(0), 175);
        assert_eq!(brightness_to_overlay_alpha(5), 164);
        assert_eq!(brightness_to_overlay_alpha(50), 76);
        assert_eq!(brightness_to_overlay_alpha(100), 0);
        assert_eq!(brightness_to_overlay_alpha(120), 0);
    }

    #[test]
    fn curve_decreases_monotonically_from_0_to_100() {
        let mut prev = brightness_to_overlay_alpha(0);
        for level in 1..=100 {
            let cur = brightness_to_overlay_alpha(level);
            assert!(cur <= prev, "Level {} had alpha {} > {}", level, cur, prev);
            prev = cur;
        }
    }
}
