//! GPU load/temperature and CPU temperature for the system monitor, without admin rights.
//! - GPU (NVIDIA): the driver's own nvml.dll (load and core temperature).
//! - CPU: LibreHardwareMonitor's web server (Options → Remote Web Server, port 8085), its
//!   "Core Average" temperature (else "CPU Package", else the mean of the cores). Windows itself
//!   only hands CPU temperatures to administrators.
//! Read on a worker thread, once per `tick()` (the widget ticks every 2 s while it is on screen),
//! so the desktop never waits for a sensor; what is missing is simply not shown.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Reading {
    /// 0..1
    pub gpu_load: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub cpu_temp: Option<f32>,
}

pub struct Sensors {
    last: Arc<Mutex<Reading>>,
    tx: Option<Sender<()>>,
}

impl Default for Sensors {
    fn default() -> Self { Sensors { last: Arc::new(Mutex::new(Reading::default())), tx: None } }
}

impl Sensors {
    /// Ask for a fresh reading (returns at once; the worker starts on the first call).
    pub fn tick(&mut self) {
        let tx = self.tx.get_or_insert_with(|| {
            let (tx, rx) = channel::<()>();
            let last = self.last.clone();
            let _ = std::thread::Builder::new().name("sensors".into()).spawn(move || {
                let mut nv = Nvml::load();
                let mut lhm_retry = Instant::now();
                while rx.recv().is_ok() {
                    while rx.try_recv().is_ok() {}
                    let (gpu_load, gpu_temp) = nv.as_mut().map(|n| n.read()).unwrap_or((None, None));
                    let mut cpu_temp = None;
                    if Instant::now() >= lhm_retry {
                        cpu_temp = lhm_json().and_then(|j| cpu_temp_from_lhm(&j));
                        // not running / web server off: look again in 30 s
                        if cpu_temp.is_none() { lhm_retry = Instant::now() + Duration::from_secs(30); }
                    }
                    *last.lock().unwrap() = Reading { gpu_load, gpu_temp, cpu_temp };
                }
            });
            tx
        });
        let _ = tx.send(());
    }

    pub fn get(&self) -> Reading { *self.last.lock().unwrap() }
}

// ---- NVIDIA (nvml.dll ships with every NVIDIA driver)

#[repr(C)]
#[derive(Default)]
struct Utilization { gpu: u32, memory: u32 }

type Init = unsafe extern "C" fn() -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut usize) -> i32;
type Util = unsafe extern "C" fn(usize, *mut Utilization) -> i32;
type Temp = unsafe extern "C" fn(usize, i32, *mut u32) -> i32;

struct Nvml { dev: usize, util: Util, temp: Temp }

impl Nvml {
    fn load() -> Option<Nvml> {
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        use windows::core::{s, w};
        unsafe {
            let lib = LoadLibraryW(w!("nvml.dll")).ok()?;
            let init: Init = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
            let by_index: ByIndex = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let util: Util = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetUtilizationRates"))?);
            let temp: Temp = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
            if init() != 0 { return None; }
            let mut dev = 0usize;
            if by_index(0, &mut dev) != 0 { return None; }
            Some(Nvml { dev, util, temp })
        }
    }

    fn read(&mut self) -> (Option<f32>, Option<f32>) {
        unsafe {
            let mut u = Utilization::default();
            let load = ((self.util)(self.dev, &mut u) == 0).then(|| (u.gpu.min(100) as f32) / 100.0);
            let mut t = 0u32;
            // 0 = NVML_TEMPERATURE_GPU
            let temp = ((self.temp)(self.dev, 0, &mut t) == 0 && t > 0 && t < 150).then_some(t as f32);
            (load, temp)
        }
    }
}

// ---- LibreHardwareMonitor web server

fn lhm_json() -> Option<serde_json::Value> {
    use std::io::{Read, Write};
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 8085));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok()?;
    // HTTP/1.0: no chunked answer to undo
    s.write_all(b"GET /data.json HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
    let mut b = Vec::new();
    let _ = s.take(8 << 20).read_to_end(&mut b);
    let at = b.windows(4).position(|w| w == b"\r\n\r\n")?;
    serde_json::from_slice(&b[at + 4..]).ok()
}

/// "45,5 °C" / "45.5 °C" → 45.5
fn number(v: &serde_json::Value) -> Option<f32> {
    if let Some(f) = v.as_f64() { return Some(f as f32); }
    let s = v.as_str()?;
    let n: String = s.chars().take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.' || *c == '-').collect();
    n.replace(',', ".").parse().ok()
}

/// The CPU temperature from LibreHardwareMonitor's data.json tree: "Core Average", else
/// "CPU Package" (or AMD's "Core (Tctl/Tdie)"), else the mean of the "CPU Core #n" sensors.
pub fn cpu_temp_from_lhm(root: &serde_json::Value) -> Option<f32> {
    fn walk<'a>(n: &'a serde_json::Value, in_cpu: bool, out: &mut Vec<(&'a str, f32)>) {
        let text = n.get("Text").and_then(|t| t.as_str()).unwrap_or("");
        let img = n.get("ImageURL").and_then(|t| t.as_str()).unwrap_or("");
        let id = n.get("SensorId").and_then(|t| t.as_str()).unwrap_or("");
        let cpu = in_cpu || img.contains("cpu") || id.contains("cpu/");
        let is_temp = n.get("Type").and_then(|t| t.as_str()).map_or(id.contains("/temperature/") || n.get("Value").and_then(|v| v.as_str()).is_some_and(|v| v.contains("°C")), |t| t == "Temperature");
        if cpu && is_temp && let Some(v) = n.get("Value").and_then(number) && v > 0.0 && v < 150.0 { out.push((text, v)); }
        if let Some(ch) = n.get("Children").and_then(|c| c.as_array()) { for c in ch { walk(c, cpu, out); } }
    }
    let mut t = Vec::new();
    walk(root, false, &mut t);
    let find = |name: &str| t.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|x| x.1);
    find("Core Average").or_else(|| find("CPU Package")).or_else(|| find("Core (Tctl/Tdie)")).or_else(|| {
        let cores: Vec<f32> = t.iter().filter(|(n, _)| n.starts_with("CPU Core #") || n.starts_with("Core #")).map(|x| x.1).collect();
        (!cores.is_empty()).then(|| cores.iter().sum::<f32>() / cores.len() as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree(cpu_sensors: serde_json::Value) -> serde_json::Value {
        json!({"Text": "Sensor", "Children": [{"Text": "DESKTOP", "Children": [
            {"Text": "Intel Core i7-9700K", "ImageURL": "images_icon/cpu.png", "Children": [
                {"Text": "Temperatures", "ImageURL": "images_icon/temperature.png", "Children": cpu_sensors}]},
            {"Text": "NVIDIA GeForce GTX 1660 Ti", "ImageURL": "images_icon/nvidia.png", "Children": [
                {"Text": "Temperatures", "Children": [{"Text": "GPU Core", "Value": "38,0 °C", "Type": "Temperature", "SensorId": "/gpu-nvidia/0/temperature/0"}]}]}
        ]}]})
    }

    #[test]
    fn core_average_wins() {
        let j = tree(json!([
            {"Text": "CPU Core #1", "Value": "40,0 °C", "Type": "Temperature", "SensorId": "/intelcpu/0/temperature/0"},
            {"Text": "CPU Package", "Value": "47,0 °C", "Type": "Temperature", "SensorId": "/intelcpu/0/temperature/8"},
            {"Text": "Core Average", "Value": "43,5 °C", "Type": "Temperature", "SensorId": "/intelcpu/0/temperature/10"}]));
        assert_eq!(cpu_temp_from_lhm(&j), Some(43.5));
    }

    #[test]
    fn falls_back_to_package_then_cores_and_ignores_the_gpu() {
        let j = tree(json!([{"Text": "CPU Package", "Value": "47.0 °C"}, {"Text": "CPU Core #1", "Value": "40.0 °C"}]));
        assert_eq!(cpu_temp_from_lhm(&j), Some(47.0));
        let j = tree(json!([{"Text": "CPU Core #1", "Value": "40,0 °C"}, {"Text": "CPU Core #2", "Value": "44,0 °C"}]));
        assert_eq!(cpu_temp_from_lhm(&j), Some(42.0));
        let j = tree(json!([]));
        assert_eq!(cpu_temp_from_lhm(&j), None, "the GPU's temperature is not the CPU's");
    }

    #[test]
    fn numbers_in_both_locales() {
        assert_eq!(number(&json!("45,5 °C")), Some(45.5));
        assert_eq!(number(&json!("45.5 °C")), Some(45.5));
        assert_eq!(number(&json!(51.0)), Some(51.0));
        assert_eq!(number(&json!("-")), None);
    }
}
