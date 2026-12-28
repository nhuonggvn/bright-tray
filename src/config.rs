use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Vi,
    En,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppConfig {
    pub sync_enabled: bool,
    pub filter_enabled: bool,
    pub restore_on_startup: bool,
    pub language: Language,
    pub saved_levels: HashMap<String, u32>,
    pub monitor_filters: HashMap<String, bool>,
    pub filter_levels: HashMap<String, u32>,
    pub expanded_rows: HashMap<String, bool>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            sync_enabled: false,
            filter_enabled: true,
            restore_on_startup: true,
            language: Language::Vi,
            saved_levels: HashMap::new(),
            monitor_filters: HashMap::new(),
            filter_levels: HashMap::new(),
            expanded_rows: HashMap::new(),
        }
    }
}

fn config_file_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let mut path = PathBuf::from(appdata);
    path.push("BrightTray");
    path.push("config.ini");
    Some(path)
}

pub fn parse_config(content: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if key == "sync" {
            cfg.sync_enabled = val == "1" || val.eq_ignore_ascii_case("true");
        } else if key == "filter" {
            cfg.filter_enabled = val == "1" || val.eq_ignore_ascii_case("true");
        } else if key == "restore_on_startup" {
            cfg.restore_on_startup = val == "1" || val.eq_ignore_ascii_case("true");
        } else if key == "lang" {
            cfg.language = if val.eq_ignore_ascii_case("en") {
                Language::En
            } else {
                Language::Vi
            };
        } else if let Some(mon_id) = key.strip_prefix("exp:") {
            let expanded = val == "1" || val.eq_ignore_ascii_case("true");
            cfg.expanded_rows.insert(mon_id.to_string(), expanded);
        } else if let Some(mon_id) = key.strip_prefix("flvl:") {
            if let Ok(level) = val.parse::<u32>() {
                cfg.filter_levels.insert(mon_id.to_string(), level.min(100));
            }
        } else if let Some(mon_id) = key.strip_prefix("flt:") {
            let on = val == "1" || val.eq_ignore_ascii_case("true");
            cfg.monitor_filters.insert(mon_id.to_string(), on);
        } else if let Some(mon_id) = key.strip_prefix("lvl:") {
            if let Ok(level) = val.parse::<u32>() {
                cfg.saved_levels.insert(mon_id.to_string(), level.min(100));
            }
        } else if let Some(mon_id) = key.strip_prefix("sw:") {
            // Tương thích ngược với file cấu hình cũ (chỉ thêm nếu chưa có khóa lvl: mới hơn)
            if let Ok(level) = val.parse::<u32>() {
                cfg.saved_levels
                    .entry(mon_id.to_string())
                    .or_insert_with(|| level.min(100));
            }
        }
    }
    cfg
}

pub fn serialize_config(cfg: &AppConfig) -> String {
    let mut lines = Vec::new();
    lines.push(format!("sync={}", if cfg.sync_enabled { 1 } else { 0 }));
    lines.push(format!("filter={}", if cfg.filter_enabled { 1 } else { 0 }));
    lines.push(format!(
        "restore_on_startup={}",
        if cfg.restore_on_startup { 1 } else { 0 }
    ));
    lines.push(format!(
        "lang={}",
        match cfg.language {
            Language::En => "en",
            Language::Vi => "vi",
        }
    ));
    let mut entries: Vec<(&String, &u32)> = cfg.saved_levels.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (id, level) in entries {
        lines.push(format!("lvl:{}={}", id, (*level).min(100)));
    }
    let mut flt_entries: Vec<(&String, &bool)> = cfg.monitor_filters.iter().collect();
    flt_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (id, on) in flt_entries {
        lines.push(format!("flt:{}={}", id, if *on { 1 } else { 0 }));
    }
    let mut flvl_entries: Vec<(&String, &u32)> = cfg.filter_levels.iter().collect();
    flvl_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (id, level) in flvl_entries {
        lines.push(format!("flvl:{}={}", id, (*level).min(100)));
    }
    let mut exp_entries: Vec<(&String, &bool)> = cfg.expanded_rows.iter().collect();
    exp_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (id, expanded) in exp_entries {
        lines.push(format!("exp:{}={}", id, if *expanded { 1 } else { 0 }));
    }
    lines.join("\n")
}

/// Đọc cấu hình đã lưu từ %APPDATA%\BrightTray\config.ini (trả về mặc định nếu chưa có).
pub fn load() -> AppConfig {
    let Some(path) = config_file_path() else {
        return AppConfig::default();
    };
    match fs::read_to_string(path) {
        Ok(text) => parse_config(&text),
        Err(_) => AppConfig::default(),
    }
}

/// Lưu cấu hình xuống ổ đĩa (chỉ gọi sau khi người dùng chỉnh sáng hoặc đổi chế độ).
pub fn save(cfg: &AppConfig) {
    let Some(path) = config_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let data = serialize_config(cfg);
    let _ = fs::write(path, data);
}

#[cfg(test)]
mod tests {
    use super::{parse_config, serialize_config, AppConfig, Language};

    #[test]
    fn round_trip_config_serialization() {
        let mut cfg = AppConfig::default();
        cfg.sync_enabled = true;
        cfg.filter_enabled = false;
        cfg.restore_on_startup = true;
        cfg.language = Language::En;
        cfg.saved_levels.insert("\\\\.\\DISPLAY1".to_string(), 15);
        cfg.saved_levels.insert("\\\\.\\DISPLAY2".to_string(), 35);
        cfg.monitor_filters.insert("\\\\.\\DISPLAY1".to_string(), false);
        cfg.monitor_filters.insert("\\\\.\\DISPLAY2".to_string(), true);
        cfg.filter_levels.insert("\\\\.\\DISPLAY1".to_string(), 70);
        cfg.expanded_rows.insert("\\\\.\\DISPLAY1".to_string(), false);
        cfg.expanded_rows.insert("\\\\.\\DISPLAY2".to_string(), true);

        let text = serialize_config(&cfg);
        let parsed = parse_config(&text);
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn parse_clamps_ignores_corrupt_and_migrates_legacy_sw() {
        let input = "# comment\nsync=1\nrestore_on_startup=0\ninvalid_line\nlvl:\\\\.\\DISPLAY1=25\nsw:\\\\.\\DISPLAY1=99\nsw:\\\\.\\DISPLAY2=250\nsw:bad=abc\n";
        let parsed = parse_config(input);
        assert!(parsed.sync_enabled);
        assert!(!parsed.restore_on_startup);
        assert_eq!(parsed.saved_levels.get("\\\\.\\DISPLAY1"), Some(&25));
        assert_eq!(parsed.saved_levels.get("\\\\.\\DISPLAY2"), Some(&100));
        assert_eq!(parsed.saved_levels.len(), 2);
    }
}
