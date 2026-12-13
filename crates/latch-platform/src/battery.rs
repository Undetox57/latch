use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
}

pub fn read_battery_info() -> Option<BatteryInfo> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let Ok(cap_raw) = fs::read_to_string(path.join("capacity")) else {
            continue;
        };
        let Ok(percent) = cap_raw.trim().parse::<u8>() else {
            continue;
        };
        let status_raw = fs::read_to_string(path.join("status")).unwrap_or_default();
        let charging = matches!(status_raw.trim(), "Charging" | "Full");
        return Some(BatteryInfo {
            percent: percent.min(100),
            charging,
        });
    }
    None
}
