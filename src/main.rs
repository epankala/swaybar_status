/*
# Emojis and characters for the status bar
# 💎 💻 💡 🔌 ⚡ 📁 🐧 ↑\|  🔋
*/

use std::fs::File;
use std::path::Path;
use std::sync::mpsc;
use std::{thread, time};
use std::io::{stdin,stdout,BufRead,Write};
//use std::any::type_name;

extern crate notify_rust;
use notify_rust::Notification;

mod sensors;
use sensors::{reread, Sensor};

const INTERVAL_SECS: u64 = 3;
const RESCAN_SECS: u64 = 60;

static mut PREV_CAP: i32 = 0;

fn _print_type_of<T>(_: &T) {
    println!("{}", std::any::type_name::<T>())
}

fn uptime_as_string_parts(time_up: f32) -> (i32, i32, i32, i32) {
	const SECONDS_IN_MINUTE: f32 = 60.0;
	const MINUTES_IN_HOUR: f32 = 60.0;
	const HOURS_IN_DAY: f32 = 24.0;
	const DAYS_IN_WEEK: f32 = 7.0;

    let time_up_w = (time_up / (SECONDS_IN_MINUTE * MINUTES_IN_HOUR * HOURS_IN_DAY * DAYS_IN_WEEK)) as i32;
    let time_up_w_rem = time_up % (SECONDS_IN_MINUTE * MINUTES_IN_HOUR * HOURS_IN_DAY * DAYS_IN_WEEK);
    let time_up_d = (time_up_w_rem / (SECONDS_IN_MINUTE * MINUTES_IN_HOUR * HOURS_IN_DAY)) as i32;
    let time_up_d_rem = time_up_w_rem % (SECONDS_IN_MINUTE * MINUTES_IN_HOUR * HOURS_IN_DAY);
    let time_up_h = (time_up_d_rem / (SECONDS_IN_MINUTE * MINUTES_IN_HOUR)) as i32;
    let time_up_h_rem = time_up_d_rem % (SECONDS_IN_MINUTE * MINUTES_IN_HOUR);
    let time_up_m = (time_up_h_rem / SECONDS_IN_MINUTE) as i32;

    (time_up_w, time_up_d, time_up_h, time_up_m)
}


fn open_battery() -> Option<(File, File)> {
    let dir = Path::new("/sys/class/power_supply/BAT0");
    Some((File::open(dir.join("capacity")).ok()?, File::open(dir.join("status")).ok()?))
}

/// Returns false if a sensor or the battery could not be read.
fn print_status(uptime: &File, loadavg: &File, cpus: f32, battery: &Option<(File, File)>, sensors: &mut [Sensor]) -> bool {
    let now = chrono::offset::Local::now();
    let ts_s = now.format("%Y-%m-%dT%H:%M (%:z)");
    let data_s = reread(uptime).expect("nouptime");
    let uptimes: Vec<&str> = data_s.split(" ").collect();
    let data_s = reread(loadavg).expect("noload");
    let loads: Vec<&str> = data_s.split(" ").collect();

    let time_idle: f32 = uptimes[1].parse().unwrap();
    let time_up: f32 = uptimes[0].parse().unwrap();
	let (time_up_w, time_up_d, time_up_h, time_up_m) = uptime_as_string_parts(time_up);

    // /proc/uptime sums idle time over all CPUs
    let pct_idle = (time_idle / cpus) / time_up;

    let (mut blocks, mut all_ok) = sensors::blocks(sensors);
    blocks.push(("", format!("{}w {}d {}h {}m ({:.1}%)", time_up_w, time_up_d, time_up_h, time_up_m, pct_idle*100.0)));
    blocks.push(("", format!("{} ({})", loads[0], loads[3])));

    let battery_now = battery.as_ref().map(|(capacity, status)| (reread(capacity), reread(status)));
    if let Some((Ok(capacity), Ok(stat_s))) = battery_now {
		let cap_i: i32 = capacity.parse().expect("Input not an integer");
		let bat_mode;

		// 💎 💻 💡 🔌 ⚡ 📁 🐧 ↑\|  🔋

		match stat_s.as_str() {
			"Not Charging" => {bat_mode="💎".to_string(); }
			"Charging" => {bat_mode="⚡".to_string(); }
			"Full" => { bat_mode="🔌".to_string(); }
			"Discharging" => {
				bat_mode="🔋".to_string();
			}
			_ => {
				bat_mode="🔌".to_string();
			}
		}

		unsafe {
			if cap_i < PREV_CAP {
				notify(Notification::new()
					.summary("Battery Status")
					.body(&format!("Battery at {}", cap_i))
					.timeout(10000) // Showing the notification for 10000ms
					.icon("firefox")
					.finalize());
			}
			PREV_CAP = cap_i;
		};
		blocks.push(("", format!("{} {}", cap_i, bat_mode)));
    } else if battery.is_some() {
		all_ok = false;
    }
    blocks.push(("", ts_s.to_string()));

    // The texts contain nothing that needs JSON escaping
    let json: Vec<String> = blocks.iter()
		.map(|(name, text)| format!("{{\"name\":\"{}\",\"full_text\":\"{}\",\"markup\":\"pango\"}}", name, text))
		.collect();
    println!("[{}],", json.join(","));
    stdout().flush().unwrap();
    all_ok
}

fn notify(notification: Notification) {
    // In a thread, as a missing notification daemon can block for a while
    thread::spawn(move || {
		let _ = notification.show();
    });
}

fn main() {
    let uptime = File::open("/proc/uptime").expect("nouptime");
    let loadavg = File::open("/proc/loadavg").expect("noload");
    let cpus = thread::available_parallelism().expect("cpu count").get() as f32;
    let hwmon = Path::new("/sys/class/hwmon");
    let mut battery = open_battery();
    let mut sensors = sensors::discover(hwmon, &[]);
    let mut scanned = time::Instant::now();
    let had_battery = battery.is_some();
    let mut most_sensors = sensors.len();

    // swaybar JSON protocol: a header, then an endless array of status lines
    println!("{{\"version\":1,\"click_events\":true}}\n[");

    // main keeps clicks_tx too, so the channel stays open if stdin is closed
    let (clicks_tx, clicks) = mpsc::channel();
    let tx = clicks_tx.clone();
    thread::spawn(move || {
		for line in stdin().lock().lines().map_while(Result::ok) {
			if let Some(group) = sensors::clicked_group(&line) {
				let _ = tx.send(group);
			}
		}
    });

    loop {
		let next = time::Instant::now() + time::Duration::from_secs(INTERVAL_SECS);
		let all_ok = print_status(&uptime, &loadavg, cpus, &battery, &mut sensors);
		// A device that went away or was reset leaves its open files dead, and
		// after suspend it can take a while to come back
		let missing = sensors.len() < most_sensors || (had_battery && battery.is_none());
		if (!all_ok || missing) && scanned.elapsed().as_secs() >= RESCAN_SECS {
			battery = open_battery();
			sensors = sensors::discover(hwmon, &sensors);
			most_sensors = most_sensors.max(sensors.len());
			scanned = time::Instant::now();
		}
		while let Ok(group) = clicks.recv_timeout(next.saturating_duration_since(time::Instant::now())) {
			notify(Notification::new().summary(group).body(&sensors::details(&sensors, group)).timeout(10000).finalize());
		}
    }
}
