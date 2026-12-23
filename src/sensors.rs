// Fans and temperatures from /sys/class/hwmon. Files are opened once and reread.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use INTERVAL_SECS;

const WARMUP: u32 = (5 * 60 / INTERVAL_SECS) as u32;
const WINDOW: u32 = (60 * 60 / INTERVAL_SECS) as u32;
const DEFAULT_LIMIT: f32 = 95.0;
const LIMIT_MARGIN: f32 = 5.0;
const UNUSUAL_DEGREES: f32 = 10.0;
const UNUSUAL_FAN_RATIO: f32 = 0.3;

// In display order
const GROUPS: [&str; 5] = ["CPU", "GPU", "RAM", "SSD", "FAN"];
const FAN: usize = 4;

/// Reading at offset 0 makes the kernel produce a fresh value, no reopen needed.
pub fn reread(file: &File) -> io::Result<String> {
    let mut buf = [0; 128];
    let n = file.read_at(&mut buf, 0)?;
    Ok(String::from_utf8_lossy(&buf[..n]).trim().to_string())
}

#[derive(Debug, PartialEq)]
enum Level {
    Normal,
    Unusual,
    Critical,
}

pub struct Sensor {
    group: usize,
    device: PathBuf,
    index: u32,
    name: String,
    file: File,
    last: Option<f32>,
    limit: f32,
    avg: f32,
    count: u32,
}

impl Sensor {
    fn format(&self, value: f32) -> String {
        if self.group == FAN { format!("{:.0}", value) } else { format!("{:.0}°", value) }
    }

    /// Compares the value to the average so far, then adds it to the average.
    /// None means there is nothing to show: a fan header that has never spun.
    fn update(&mut self, value: f32) -> Option<Level> {
        let is_fan = self.group == FAN;
        if is_fan && value == 0.0 {
            // Not averaged, so the average stays the speed of the running fan
            return if self.count > 0 { Some(Level::Critical) } else { None };
        }

        let unusual = if is_fan {
            (value - self.avg).abs() > self.avg * UNUSUAL_FAN_RATIO
        } else {
            value > self.avg + UNUSUAL_DEGREES
        };
        let level = if !is_fan && value >= self.limit - LIMIT_MARGIN {
            Level::Critical
        } else if self.count >= WARMUP && unusual {
            Level::Unusual
        } else {
            Level::Normal
        };

        self.count = (self.count + 1).min(WINDOW);
        self.avg += (value - self.avg) / self.count as f32;
        Some(level)
    }
}

/// Hardware limit in degrees. Some drivers report 0 or 65261 for "not set".
fn read_limit(dir: &Path) -> f32 {
    ["temp1_max", "temp1_crit"]
        .iter()
        .filter_map(|name| fs::read_to_string(dir.join(name)).ok()?.trim().parse::<f32>().ok())
        .map(|millidegrees| millidegrees / 1000.0)
        .find(|limit| *limit > 0.0 && *limit < 120.0)
        .unwrap_or(DEFAULT_LIMIT)
}

/// Opens all known sensors, keeping the averages of those already in `old`.
pub fn discover(root: &Path, old: &[Sensor]) -> Vec<Sensor> {
    let mut sensors = Vec::new();
    let mut add = |group: usize, device: &Path, index: u32, name: String, path: PathBuf, limit: f32| {
        if let Ok(file) = File::open(path) {
            let (avg, count) = old
                .iter()
                .find(|s| s.group == group && s.device == device && s.index == index)
                .map_or((0.0, 0), |s| (s.avg, s.count));
            sensors.push(Sensor { group, device: device.to_path_buf(), index, name, file, last: None, limit, avg, count });
        }
    };

    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let name = match fs::read_to_string(dir.join("name")) {
            Ok(name) => name,
            Err(_) => continue,
        };
        // hwmon numbers change between boots, the device path does not
        let device = fs::canonicalize(dir.join("device")).unwrap_or_else(|_| dir.clone());

        // Disks have a model, for the rest the driver name has to do
        let model = fs::read_to_string(dir.join("device/model")).unwrap_or_default();
        let model = if model.trim().is_empty() { name.trim() } else { model.trim() };
        let address = device.file_name().unwrap_or_default().to_string_lossy();

        let group = match name.trim() {
            "k10temp" | "coretemp" => Some(0),
            "amdgpu" => Some(1),
            "spd5118" | "jc42" => Some(2),
            "nvme" | "drivetemp" => Some(3),
            _ => None,
        };
        if let Some(group) = group {
            add(group, &device, 1, format!("{} ({})", model, address), dir.join("temp1_input"), read_limit(&dir));
        }
        for n in 1..17 {
            add(FAN, &device, n, format!("fan{} ({})", n, address), dir.join(format!("fan{}_input", n)), 0.0);
        }
    }

    sensors.sort_by(|a, b| (a.group, &a.device, a.index).cmp(&(b.group, &b.device, b.index)));
    sensors
}

/// Name and Pango text of each group, and whether every sensor could be read.
pub fn blocks(sensors: &mut [Sensor]) -> (Vec<(&'static str, String)>, bool) {
    let mut texts = vec![String::new(); GROUPS.len()];
    let mut all_ok = true;
    for sensor in sensors {
        let value = match reread(&sensor.file).ok().and_then(|s| s.parse::<f32>().ok()) {
            Some(value) => value,
            None => {
                sensor.last = None;
                all_ok = false;
                continue;
            }
        };
        let is_fan = sensor.group == FAN;
        let value = if is_fan { value } else { value / 1000.0 };
        sensor.last = Some(value);
        let text = sensor.format(value);
        let text = match sensor.update(value) {
            None => continue,
            Some(Level::Normal) => text,
            Some(Level::Unusual) => format!("<span background='#ffd700' foreground='#000000'>{}</span>", text),
            Some(Level::Critical) => format!("<span background='#cc0000' foreground='#ffffff'>{}</span>", text),
        };
        texts[sensor.group] += &format!(" {}", text);
    }
    let blocks = GROUPS
        .iter()
        .zip(texts)
        .filter(|(_, text)| !text.is_empty())
        .map(|(name, text)| (*name, format!("{}{}", name, text)))
        .collect();
    (blocks, all_ok)
}

/// One line per sensor of the group, in the order shown in the bar.
pub fn details(sensors: &[Sensor], group: &str) -> String {
    let lines: Vec<String> = sensors
        .iter()
        .filter(|s| GROUPS[s.group] == group && s.count > 0)
        .filter_map(|s| {
            let mut line = format!("{} {}, avg {}", s.format(s.last?), s.name, s.format(s.avg));
            if s.group != FAN {
                line += &format!(", red {}", s.format(s.limit - LIMIT_MARGIN));
            }
            Some(line)
        })
        .collect();
    lines.join("\n")
}

/// The group a click event from swaybar is about. Other buttons and scrolling are ignored.
pub fn clicked_group(event: &str) -> Option<&'static str> {
    let event: String = event.split_whitespace().collect();
    if !event.contains("\"button\":1,") && !event.contains("\"button\":1}") {
        return None;
    }
    GROUPS.iter().find(|group| event.contains(&format!("\"name\":\"{}\"", group))).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensor(group: usize, limit: f32) -> Sensor {
        Sensor { group, device: PathBuf::new(), index: 1, name: String::new(), file: File::open("/dev/null").unwrap(), last: None, limit, avg: 0.0, count: 0 }
    }

    #[test]
    fn temperature_levels() {
        let mut s = sensor(0, 95.0);
        assert_eq!(s.update(90.0), Some(Level::Critical)); // also during warm-up
        let mut s = sensor(0, 95.0);
        for _ in 0..WARMUP {
            assert_eq!(s.update(40.0), Some(Level::Normal));
        }
        assert_eq!(s.update(50.0), Some(Level::Normal));
        assert_eq!(s.update(55.0), Some(Level::Unusual));
        assert_eq!(s.update(20.0), Some(Level::Normal)); // cold is fine
    }

    #[test]
    fn click_events() {
        assert_eq!(clicked_group("["), None);
        assert_eq!(clicked_group(r#",{ "name": "SSD", "x": 1, "button": 1, "event": 272 }"#), Some("SSD"));
        assert_eq!(clicked_group(r#"{"button":1,"name":"FAN"}"#), Some("FAN"));
        assert_eq!(clicked_group(r#"{"name":"CPU","button":1}"#), Some("CPU"));
        assert_eq!(clicked_group(r#"{"name":"SSD","button":4,"x":1}"#), None);
        assert_eq!(clicked_group(r#"{"name":"","button":1}"#), None);
    }

    #[test]
    fn fan_levels() {
        let mut s = sensor(FAN, 0.0);
        assert_eq!(s.update(0.0), None);
        for _ in 0..WARMUP {
            assert_eq!(s.update(1000.0), Some(Level::Normal));
        }
        assert_eq!(s.update(1400.0), Some(Level::Unusual));
        assert_eq!(s.update(600.0), Some(Level::Unusual));
        assert_eq!(s.update(0.0), Some(Level::Critical));
    }

    #[test]
    fn discovers_rereads_and_keeps_averages() {
        let root = std::env::temp_dir().join(format!("swaybar_status_test_{}", std::process::id()));
        let dir = root.join("hwmon7");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(root.join("hwmon8")).unwrap(); // no name: skipped
        fs::write(dir.join("name"), "nvme\n").unwrap();
        fs::write(dir.join("temp1_input"), "31850\n").unwrap();
        fs::write(dir.join("temp1_max"), "65261850\n").unwrap();
        fs::write(dir.join("temp1_crit"), "84850\n").unwrap();
        fs::write(dir.join("fan10_input"), "900\n").unwrap();
        fs::write(dir.join("fan2_input"), "800\n").unwrap();

        let mut sensors = discover(&root, &[]);
        assert_eq!(sensors[0].limit, 84.85);
        assert_eq!(blocks(&mut sensors), (vec![("SSD", "SSD 32°".to_string()), ("FAN", "FAN 800 900".to_string())], true));
        assert_eq!(details(&sensors, "SSD"), "32° nvme (hwmon7), avg 32°, red 80°");
        assert_eq!(details(&sensors, "FAN"), "800 fan2 (hwmon7), avg 800\n900 fan10 (hwmon7), avg 900");
        fs::write(dir.join("temp1_input"), "80000\n").unwrap();
        assert!(blocks(&mut sensors).0[0].1.contains("#cc0000"));

        let again = discover(&root, &sensors);
        assert_eq!((again[0].avg, again[0].count), (sensors[0].avg, 2));
        fs::write(dir.join("temp1_input"), "").unwrap();
        assert_eq!(blocks(&mut sensors), (vec![("FAN", "FAN 800 900".to_string())], false));
        assert_eq!(details(&sensors, "SSD"), "");
        fs::remove_dir_all(&root).unwrap();
    }
}
