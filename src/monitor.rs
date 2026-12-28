use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::Display::{
    DestroyPhysicalMonitors, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, QueryDisplayConfig, SetMonitorBrightness,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, PHYSICAL_MONITOR,
    QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::{BOOL, ERROR_SUCCESS, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};

#[derive(Clone)]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub hmonitor: isize,
    pub rect: RECT,
    pub is_hardware: bool,
    pub is_primary: bool,
    pub min_raw: u32,
    pub max_raw: u32,
    pub brightness: u32,
}

/// Chuyển giá trị phần cứng (min..=max) sang phần trăm 0..=100.
pub fn raw_to_percent(raw: u32, min_raw: u32, max_raw: u32) -> u32 {
    if max_raw <= min_raw {
        return raw.min(100);
    }
    let clamped = raw.clamp(min_raw, max_raw);
    (((clamped - min_raw) as u64 * 100) / (max_raw - min_raw) as u64) as u32
}

/// Chuyển phần trăm 0..=100 sang giá trị phần cứng (min..=max).
pub fn percent_to_raw(percent: u32, min_raw: u32, max_raw: u32) -> u32 {
    let clamped = percent.min(100);
    if max_raw <= min_raw {
        return clamped;
    }
    min_raw + (((max_raw - min_raw) as u64 * clamped as u64 + 50) / 100) as u32
}

fn wide_to_string(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..len]).trim().to_string()
}

/// Đọc bản đồ tên màn hình thân thiện (vd: VX2758-2K-PRO) theo thiết bị GDI (\\.\DISPLAY1).
fn query_friendly_names() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut path_count: u32 = 0;
    let mut mode_count: u32 = 0;

    let status = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    };
    if status != ERROR_SUCCESS || path_count == 0 {
        return map;
    }

    let mut paths = vec![unsafe { std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>() }; path_count as usize];
    let mut modes = vec![unsafe { std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>() }; mode_count as usize];

    let q_status = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    if q_status != ERROR_SUCCESS {
        return map;
    }

    for path in paths.iter().take(path_count as usize) {
        if let (Some(src), Some(tgt)) = (read_source_name(path), read_target_name(path)) {
            if !tgt.is_empty() {
                map.insert(src, tgt);
            }
        }
    }
    map
}

fn read_source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut info: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { std::mem::zeroed() };
    info.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
        adapterId: path.sourceInfo.adapterId,
        id: path.sourceInfo.id,
    };
    let ok = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) == ERROR_SUCCESS as i32 };
    ok.then(|| wide_to_string(&info.viewGdiDeviceName))
}

fn read_target_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut info: DISPLAYCONFIG_TARGET_DEVICE_NAME = unsafe { std::mem::zeroed() };
    info.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    };
    let ok = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) == ERROR_SUCCESS as i32 };
    ok.then(|| wide_to_string(&info.monitorFriendlyDeviceName))
}

struct EnumContext {
    friendly_names: HashMap<String, String>,
    monitors: Vec<MonitorInfo>,
}

fn probe_ddc_brightness(hmonitor: HMONITOR) -> Option<(u32, u32, u32)> {
    let mut count: u32 = 0;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) } == 0 || count == 0 {
        return None;
    }
    let mut physical = vec![unsafe { std::mem::zeroed::<PHYSICAL_MONITOR>() }; count as usize];
    if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, count, physical.as_mut_ptr()) } == 0 {
        return None;
    }

    let mut min_b = 0;
    let mut cur_b = 0;
    let mut max_b = 0;
    let ok = unsafe {
        GetMonitorBrightness(
            physical[0].hPhysicalMonitor,
            &mut min_b,
            &mut cur_b,
            &mut max_b,
        ) != 0
    };
    unsafe { DestroyPhysicalMonitors(count, physical.as_ptr()) };

    if ok {
        Some((min_b, cur_b, max_b))
    } else {
        None
    }
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumContext);
    let mut mi: MONITORINFOEXW = std::mem::zeroed();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut mi.monitorInfo) == 0 {
        return 1;
    }

    let device_id = wide_to_string(&mi.szDevice);
    let is_primary = (mi.monitorInfo.dwFlags & 1) != 0;
    let index = ctx.monitors.len() + 1;
    let name = ctx
        .friendly_names
        .get(&device_id)
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("Man hinh {}", index));

    let (is_hardware, min_raw, max_raw, brightness) = match probe_ddc_brightness(hmonitor) {
        Some((min_b, cur_b, max_b)) => (true, min_b, max_b, raw_to_percent(cur_b, min_b, max_b)),
        None => (false, 0, 100, 100),
    };

    ctx.monitors.push(MonitorInfo {
        id: device_id,
        name,
        hmonitor: hmonitor as isize,
        rect: mi.monitorInfo.rcMonitor,
        is_hardware,
        is_primary,
        min_raw,
        max_raw,
        brightness,
    });
    1
}

/// Quét toàn bộ màn hình đang kết nối; màn hình chính xếp lên đầu.
pub fn enumerate_monitors(previous_software: &HashMap<String, u32>) -> Vec<MonitorInfo> {
    let mut ctx = EnumContext {
        friendly_names: query_friendly_names(),
        monitors: Vec::new(),
    };
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor_proc),
            &mut ctx as *mut EnumContext as LPARAM,
        );
    }

    for mon in &mut ctx.monitors {
        if !mon.is_hardware {
            if let Some(&saved) = previous_software.get(&mon.id) {
                mon.brightness = saved.min(100);
            }
        }
    }

    sort_monitors_primary_first(&mut ctx.monitors);
    ctx.monitors
}

/// Sắp xếp danh sách màn hình sao cho màn hình chính luôn đứng đầu tiên (vị trí số 1).
pub fn sort_monitors_primary_first(monitors: &mut [MonitorInfo]) {
    monitors.sort_by(|a, b| {
        (!a.is_primary)
            .cmp(&(!b.is_primary))
            .then_with(|| a.rect.left.cmp(&b.rect.left))
            .then_with(|| a.rect.top.cmp(&b.rect.top))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[derive(Clone, Copy)]
struct PendingDdc {
    hmonitor: isize,
    raw_value: u32,
}

struct WorkerState {
    pending: HashMap<String, PendingDdc>,
    stop: bool,
}

/// Luồng nền chuyên gửi lệnh DDC/CI để kéo thanh trượt mượt và không khóa giao diện.
pub struct DdcWorker {
    shared: Arc<(Mutex<WorkerState>, Condvar)>,
    handle: Option<thread::JoinHandle<()>>,
}

impl DdcWorker {
    pub fn start() -> Self {
        let shared = Arc::new((
            Mutex::new(WorkerState {
                pending: HashMap::new(),
                stop: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let handle = thread::spawn(move || run_ddc_loop(worker_shared));
        Self {
            shared,
            handle: Some(handle),
        }
    }

    /// Đưa yêu cầu chỉnh độ sáng vào hàng đợi (tự ghi đè giá trị cũ nếu kéo liên tục).
    pub fn schedule(&self, id: &str, hmonitor: isize, raw_value: u32) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state
                .pending
                .insert(id.to_string(), PendingDdc { hmonitor, raw_value });
            cvar.notify_one();
        }
    }
}

impl Drop for DdcWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.stop = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_ddc_loop(shared: Arc<(Mutex<WorkerState>, Condvar)>) {
    let min_interval = Duration::from_millis(35);
    let mut last_sent = Instant::now() - min_interval;

    loop {
        let batch = {
            let (lock, cvar) = &*shared;
            let Ok(mut state) = lock.lock() else {
                break;
            };
            while state.pending.is_empty() && !state.stop {
                state = match cvar.wait(state) {
                    Ok(s) => s,
                    Err(_) => return,
                };
            }
            if state.stop {
                break;
            }
            std::mem::take(&mut state.pending)
        };

        let elapsed = last_sent.elapsed();
        if elapsed < min_interval {
            thread::sleep(min_interval - elapsed);
        }

        for (_, job) in batch {
            apply_ddc_brightness(job.hmonitor as HMONITOR, job.raw_value);
        }
        last_sent = Instant::now();
    }
}

fn apply_ddc_brightness(hmonitor: HMONITOR, raw_value: u32) {
    let mut count: u32 = 0;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) } == 0 || count == 0 {
        return;
    }
    let mut physical = vec![unsafe { std::mem::zeroed::<PHYSICAL_MONITOR>() }; count as usize];
    if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, count, physical.as_mut_ptr()) } == 0 {
        return;
    }
    unsafe {
        SetMonitorBrightness(physical[0].hPhysicalMonitor, raw_value);
        DestroyPhysicalMonitors(count, physical.as_ptr());
    }
}

#[cfg(test)]
mod tests {
    use super::{percent_to_raw, raw_to_percent, sort_monitors_primary_first, MonitorInfo};
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn percent_conversion_standard_range() {
        assert_eq!(raw_to_percent(0, 0, 100), 0);
        assert_eq!(raw_to_percent(50, 0, 100), 50);
        assert_eq!(raw_to_percent(100, 0, 100), 100);
        assert_eq!(percent_to_raw(75, 0, 100), 75);
    }

    #[test]
    fn percent_conversion_custom_range() {
        assert_eq!(raw_to_percent(50, 20, 80), 50);
        assert_eq!(percent_to_raw(50, 20, 80), 50);
        assert_eq!(percent_to_raw(0, 20, 80), 20);
        assert_eq!(percent_to_raw(100, 20, 80), 80);
    }

    #[test]
    fn handles_invalid_range_safely() {
        assert_eq!(raw_to_percent(150, 50, 50), 100);
        assert_eq!(percent_to_raw(120, 50, 50), 100);
    }

    #[test]
    fn primary_monitor_always_sorts_first() {
        let mut list = vec![
            MonitorInfo {
                id: "\\\\.\\DISPLAY2".to_string(),
                name: "Secondary Left".to_string(),
                hmonitor: 2,
                rect: RECT { left: -1920, top: 0, right: 0, bottom: 1080 },
                is_hardware: false,
                is_primary: false,
                min_raw: 0,
                max_raw: 100,
                brightness: 50,
            },
            MonitorInfo {
                id: "\\\\.\\DISPLAY1".to_string(),
                name: "Primary".to_string(),
                hmonitor: 1,
                rect: RECT { left: 0, top: 0, right: 2560, bottom: 1440 },
                is_hardware: true,
                is_primary: true,
                min_raw: 0,
                max_raw: 100,
                brightness: 80,
            },
        ];
        sort_monitors_primary_first(&mut list);
        assert!(list[0].is_primary);
        assert_eq!(list[0].id, "\\\\.\\DISPLAY1");
        assert_eq!(list[1].id, "\\\\.\\DISPLAY2");
    }
}
