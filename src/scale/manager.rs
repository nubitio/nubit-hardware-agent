use std::{
    io::Read,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use serialport::{DataBits, FlowControl, Parity, StopBits};
use thiserror::Error;

use crate::config::ScaleConfig;
use crate::config_store::ConfigStore;

use super::protocols::{frame_flag, FrameFlag, ScaleProtocol, WeightUnit};

#[derive(Debug, Error)]
pub enum ScaleError {
    #[error("Scale integration is disabled in config.toml")]
    Disabled,

    #[error("Serial port error: {0}")]
    Serial(#[from] serialport::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("No weight reading available yet")]
    NoReading,
}

#[derive(Debug, Clone, Serialize)]
pub struct WeightReading {
    pub kg: f64,
    pub value: f64,
    pub unit: WeightUnit,
    pub stable: bool,
    pub connected: bool,
    pub protocol: String,
    pub port: Option<String>,
    pub raw: Option<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaleStatus {
    pub enabled: bool,
    pub connected: bool,
    pub protocol: String,
    pub port: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SerialPortInfo {
    pub name: String,
    pub description: Option<String>,
}

enum ScaleCommand {
    Reload,
}

pub struct ScaleManager {
    config_store: Arc<ConfigStore>,
    reading: Arc<RwLock<WeightReading>>,
    status: Arc<RwLock<ScaleStatus>>,
    cmd_tx: Sender<ScaleCommand>,
}

impl ScaleManager {
    pub fn new(config_store: Arc<ConfigStore>) -> Self {
        let scale_config = config_store.get().scale;
        let protocol = scale_config.protocol.clone();
        let port = scale_config.serial_port.clone();
        let enabled = scale_config.enabled;

        let reading = Arc::new(RwLock::new(WeightReading {
            kg: 0.0,
            value: 0.0,
            unit: WeightUnit::Kg,
            stable: false,
            connected: false,
            protocol: protocol.clone(),
            port: port.clone(),
            raw: None,
            updated_at_ms: 0,
        }));

        let status = Arc::new(RwLock::new(ScaleStatus {
            enabled,
            connected: false,
            protocol,
            port,
            last_error: None,
        }));

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let supervisor_store = Arc::clone(&config_store);
        let supervisor_reading = Arc::clone(&reading);
        let supervisor_status = Arc::clone(&status);

        thread::spawn(move || {
            run_supervisor(
                supervisor_store,
                supervisor_reading,
                supervisor_status,
                cmd_rx,
            );
        });

        Self {
            config_store,
            reading,
            status,
            cmd_tx,
        }
    }

    pub fn reload(&self) {
        let _ = self.cmd_tx.send(ScaleCommand::Reload);
    }

    pub fn list_ports(&self) -> Vec<SerialPortInfo> {
        serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|port| SerialPortInfo {
                description: Some(describe_port(&port.port_type)),
                name: port.port_name,
            })
            .collect()
    }

    pub fn status(&self) -> ScaleStatus {
        let mut status = self.status.read().expect("scale status lock").clone();
        let config = self.config_store.get().scale;
        status.enabled = config.enabled;
        status.protocol = config.protocol;
        status.port = config.serial_port;
        status
    }

    pub fn weight(&self) -> Result<WeightReading, ScaleError> {
        let config = self.config_store.get().scale;
        if !config.enabled {
            return Err(ScaleError::Disabled);
        }

        let reading = self.reading.read().expect("scale reading lock").clone();
        if reading.updated_at_ms == 0 || is_stale(&reading, config.max_age_ms, unix_ms()) {
            return Err(ScaleError::NoReading);
        }
        Ok(reading)
    }
}

/// A scale that is switched off, unplugged or showing an error stops sending weight; what
/// it sent before must not be handed out as the current weight.
fn is_stale(reading: &WeightReading, max_age_ms: u64, now_ms: u64) -> bool {
    max_age_ms > 0 && now_ms.saturating_sub(reading.updated_at_ms) > max_age_ms
}

fn run_supervisor(
    config_store: Arc<ConfigStore>,
    reading: Arc<RwLock<WeightReading>>,
    status: Arc<RwLock<ScaleStatus>>,
    cmd_rx: Receiver<ScaleCommand>,
) {
    // The reconnect loop runs for as long as the scale is unplugged; the same failure is
    // logged once, not on every attempt.
    let mut last_logged_error: Option<String> = None;

    loop {
        let config = config_store.get().scale;
        sync_status_from_config(&status, &config);

        if !config.enabled {
            reset_reading(&reading, &config);
            wait_for_reload(&cmd_rx);
            continue;
        }

        let Some(port_name) = config.serial_port.clone() else {
            set_error(&status, "scale.serial_port is not configured");
            reset_reading(&reading, &config);
            wait_for_reload(&cmd_rx);
            continue;
        };

        let Some(protocol) = ScaleProtocol::parse_id(&config.protocol) else {
            set_error(&status, &format!("Unknown protocol: {}", config.protocol));
            reset_reading(&reading, &config);
            wait_for_reload(&cmd_rx);
            continue;
        };

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let reader_config = config.clone();
        let reader_port = port_name.clone();
        let reader_reading = Arc::clone(&reading);
        let reader_status = Arc::clone(&status);

        let reader_handle = thread::spawn(move || {
            let mut connected = false;
            let result = run_reader(
                &reader_config,
                protocol,
                &reader_port,
                &reader_reading,
                &reader_status,
                &stop_rx,
                &mut connected,
            );
            result.map_err(|err| {
                let message = format!("Scale reader error on {reader_port}: {err}");
                set_error(&reader_status, &message);
                (message, connected)
            })
        });

        let mut reloaded = false;
        loop {
            match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(ScaleCommand::Reload) => {
                    let _ = stop_tx.send(());
                    reloaded = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = stop_tx.send(());
                    let _ = reader_handle.join();
                    return;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if reader_handle.is_finished() {
                        break;
                    }
                }
            }
        }

        let outcome = reader_handle.join();
        // Whatever the scale sent before is not its weight any more.
        reset_reading(&reading, &config);
        if reloaded {
            last_logged_error = None;
        }
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err((message, was_connected))) => {
                if was_connected || last_logged_error.as_deref() != Some(message.as_str()) {
                    tracing::error!("{message}");
                    if !was_connected {
                        tracing::info!("Retrying the scale port until it is available");
                    }
                }
                last_logged_error = Some(message);
            }
            Err(_) => tracing::error!("Scale reader thread panicked"),
        }

        thread::sleep(Duration::from_millis(300));
    }
}

fn wait_for_reload(cmd_rx: &Receiver<ScaleCommand>) {
    loop {
        match cmd_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(ScaleCommand::Reload) => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn sync_status_from_config(status: &Arc<RwLock<ScaleStatus>>, config: &ScaleConfig) {
    if let Ok(mut st) = status.write() {
        st.enabled = config.enabled;
        st.protocol = config.protocol.clone();
        st.port = config.serial_port.clone();
    }
}

fn reset_reading(reading: &Arc<RwLock<WeightReading>>, config: &ScaleConfig) {
    if let Ok(mut rd) = reading.write() {
        rd.connected = false;
        rd.stable = false;
        rd.protocol = config.protocol.clone();
        rd.port = config.serial_port.clone();
        rd.updated_at_ms = 0;
    }
}

fn set_error(status: &Arc<RwLock<ScaleStatus>>, message: &str) {
    if let Ok(mut st) = status.write() {
        st.connected = false;
        st.last_error = Some(message.to_string());
    }
}

fn run_reader(
    config: &ScaleConfig,
    protocol: ScaleProtocol,
    port_name: &str,
    reading: &Arc<RwLock<WeightReading>>,
    status: &Arc<RwLock<ScaleStatus>>,
    stop_rx: &Receiver<()>,
    connected: &mut bool,
) -> Result<(), ScaleError> {
    let mut port = open_port(config, port_name)?;
    *connected = true;
    tracing::info!(
        "Scale connected on {} using protocol {}",
        port_name,
        protocol.info().id
    );
    if !config
        .protocol
        .trim()
        .eq_ignore_ascii_case(protocol.info().id)
    {
        tracing::warn!(
            "Protocol \"{}\" in the configuration is read as \"{}\"",
            config.protocol.trim(),
            protocol.info().id
        );
    }

    if let Ok(mut st) = status.write() {
        st.connected = true;
        st.last_error = None;
    }

    let mut buffer = Vec::new();
    let mut scratch = [0u8; 256];
    let mut tracker = StabilityTracker::new(config.stable_reads, config.stable_window_ms);

    loop {
        if stop_rx.try_recv().is_ok() {
            tracing::info!("Scale reader stopping for config reload");
            return Ok(());
        }

        let n = match port.read(&mut scratch) {
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => {
                continue;
            }
            Err(err) => return Err(err.into()),
        };

        if n == 0 {
            thread::sleep(Duration::from_millis(20));
            continue;
        }

        buffer.extend_from_slice(&scratch[..n]);

        while let Some(pos) = buffer.iter().position(|b| *b == b'\n' || *b == b'\r') {
            let line_bytes: Vec<u8> = buffer.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes).to_string();
            if line.trim().is_empty() {
                continue;
            }

            handle_frame(reading, protocol, port_name, &mut tracker, &line);
        }

        if buffer.len() > 80 {
            let raw = String::from_utf8_lossy(&buffer).to_string();
            handle_frame(reading, protocol, port_name, &mut tracker, &raw);
            buffer.clear();
        }
    }
}

fn handle_frame(
    reading: &Arc<RwLock<WeightReading>>,
    protocol: ScaleProtocol,
    port_name: &str,
    tracker: &mut StabilityTracker,
    raw: &str,
) {
    let flag = frame_flag(raw);
    if flag == FrameFlag::Overload {
        // Not a weight: stop reporting the previous one right away.
        if let Ok(mut rd) = reading.write() {
            rd.stable = false;
            rd.updated_at_ms = 0;
        }
        return;
    }

    if let Some(parsed) = protocol.parse_line(raw) {
        let steady = tracker.update(parsed.unit.as_kg(parsed.value));
        // The scale's own "unstable" outranks equal readings in a row.
        let stable = steady && flag != FrameFlag::Unstable;
        publish_reading(reading, protocol, port_name, raw, &parsed, stable);
    }
}

/// A label for the port list. Leaves out the USB serial number: the list is served to
/// web pages, and a serial number identifies the machine.
fn describe_port(port_type: &serialport::SerialPortType) -> String {
    match port_type {
        serialport::SerialPortType::UsbPort(usb) => {
            let name = [usb.manufacturer.as_deref(), usb.product.as_deref()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if name.is_empty() {
                format!("USB (VID:{:04X} PID:{:04X})", usb.vid, usb.pid)
            } else {
                format!("USB {name} (VID:{:04X} PID:{:04X})", usb.vid, usb.pid)
            }
        }
        serialport::SerialPortType::BluetoothPort => "Bluetooth".to_owned(),
        serialport::SerialPortType::PciPort => "Puerto serie integrado".to_owned(),
        serialport::SerialPortType::Unknown => "Puerto serie".to_owned(),
    }
}

fn publish_reading(
    reading: &Arc<RwLock<WeightReading>>,
    protocol: ScaleProtocol,
    port_name: &str,
    line: &str,
    parsed: &super::protocols::ParsedWeight,
    stable: bool,
) {
    let kg = parsed.unit.as_kg(parsed.value);
    let now_ms = unix_ms();
    if let Ok(mut rd) = reading.write() {
        rd.kg = kg;
        rd.value = parsed.value;
        rd.unit = parsed.unit;
        rd.stable = stable;
        rd.connected = true;
        rd.protocol = protocol.info().id.to_string();
        rd.port = Some(port_name.to_string());
        rd.raw = Some(line.trim().to_string());
        rd.updated_at_ms = now_ms;
    }
}

fn open_port(config: &ScaleConfig, port_name: &str) -> Result<Box<dyn Read + Send>, ScaleError> {
    let mut last_error = None;
    for attempt in 1..=5 {
        match open_port_once(config, port_name) {
            Ok(port) => {
                if attempt > 1 {
                    tracing::info!("Scale port {port_name} opened after {attempt} attempts");
                }
                return Ok(port);
            }
            Err(err) => {
                tracing::debug!("Scale port {port_name} open attempt {attempt}/5 failed: {err}");
                last_error = Some(err);
                thread::sleep(Duration::from_millis(300));
            }
        }
    }

    Err(last_error.expect("scale port open attempts should record an error"))
}

fn open_port_once(
    config: &ScaleConfig,
    port_name: &str,
) -> Result<Box<dyn Read + Send>, ScaleError> {
    let parity = match config.parity.to_ascii_lowercase().as_str() {
        "even" => Parity::Even,
        "odd" => Parity::Odd,
        _ => Parity::None,
    };

    let data_bits = match config.data_bits {
        5 => DataBits::Five,
        6 => DataBits::Six,
        7 => DataBits::Seven,
        _ => DataBits::Eight,
    };

    let stop_bits = match config.stop_bits {
        2 => StopBits::Two,
        _ => StopBits::One,
    };

    let builder = serialport::new(port_name, config.baud_rate)
        .data_bits(data_bits)
        .parity(parity)
        .stop_bits(stop_bits)
        .flow_control(FlowControl::None)
        .timeout(Duration::from_millis(200));

    let port = match builder.open() {
        Ok(port) => port,
        Err(err) => {
            #[cfg(target_os = "windows")]
            {
                tracing::debug!(
                    "Opening scale port {port_name} with full serial settings failed: {err}. Retrying with minimal settings."
                );
                match serialport::new(port_name, config.baud_rate)
                    .timeout(Duration::from_millis(200))
                    .open()
                {
                    Ok(port) => port,
                    Err(minimal_err) => {
                        tracing::debug!(
                            "Opening scale port {port_name} with minimal serial settings failed: {minimal_err}. Retrying with raw Win32 reads."
                        );
                        return open_raw_windows_port(port_name);
                    }
                }
            }

            #[cfg(not(target_os = "windows"))]
            {
                return Err(err.into());
            }
        }
    };

    Ok(port)
}

#[cfg(target_os = "windows")]
fn open_raw_windows_port(port_name: &str) -> Result<Box<dyn Read + Send>, ScaleError> {
    RawWindowsSerialPort::open(port_name)
        .map(|port| Box::new(port) as Box<dyn Read + Send>)
        .map_err(ScaleError::Io)
}

struct StabilityTracker {
    last_kg: Option<f64>,
    stable_count: u8,
    stable_reads_required: u8,
    stable_window: Duration,
    last_change: Instant,
}

impl StabilityTracker {
    fn new(stable_reads_required: u8, stable_window_ms: u64) -> Self {
        Self {
            last_kg: None,
            stable_count: 0,
            stable_reads_required: stable_reads_required.max(1),
            stable_window: Duration::from_millis(stable_window_ms.max(50)),
            last_change: Instant::now(),
        }
    }

    fn update(&mut self, kg: f64) -> bool {
        let same = self.last_kg.is_some_and(|prev| (prev - kg).abs() < 0.001);

        if same && self.last_change.elapsed() >= self.stable_window {
            self.stable_count = self.stable_count.saturating_add(1);
        } else if !same {
            self.last_kg = Some(kg);
            self.stable_count = 1;
            self.last_change = Instant::now();
        }

        self.stable_count >= self.stable_reads_required
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
struct RawWindowsSerialPort {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(target_os = "windows")]
const GENERIC_READ: u32 = 0x8000_0000;
#[cfg(target_os = "windows")]
const GENERIC_WRITE: u32 = 0x4000_0000;
#[cfg(target_os = "windows")]
const OPEN_EXISTING: u32 = 3;
#[cfg(target_os = "windows")]
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

#[cfg(target_os = "windows")]
extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *mut std::ffi::c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: *mut std::ffi::c_void,
    ) -> windows_sys::Win32::Foundation::HANDLE;

    fn ReadFile(
        hFile: windows_sys::Win32::Foundation::HANDLE,
        lpBuffer: *mut std::ffi::c_void,
        nNumberOfBytesToRead: u32,
        lpNumberOfBytesRead: *mut u32,
        lpOverlapped: *mut std::ffi::c_void,
    ) -> i32;
}

#[cfg(target_os = "windows")]
impl RawWindowsSerialPort {
    fn open(port_name: &str) -> std::io::Result<Self> {
        use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr::null_mut};

        use windows_sys::Win32::{
            Devices::Communication::{SetCommTimeouts, COMMTIMEOUTS},
            Foundation::INVALID_HANDLE_VALUE,
        };

        let device_name = format!(r"\\.\{port_name}");
        let wide_name: Vec<u16> = OsStr::new(&device_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let handle = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };

        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }

        let mut timeouts = COMMTIMEOUTS {
            ReadIntervalTimeout: 100,
            ReadTotalTimeoutMultiplier: 0,
            ReadTotalTimeoutConstant: 200,
            WriteTotalTimeoutMultiplier: 0,
            WriteTotalTimeoutConstant: 200,
        };

        let timeout_ok = unsafe { SetCommTimeouts(handle, &mut timeouts) } != 0;
        if !timeout_ok {
            let err = std::io::Error::last_os_error();
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            return Err(err);
        }

        tracing::info!("Scale port {port_name} opened with raw Win32 serial fallback");
        Ok(Self { handle })
    }
}

#[cfg(target_os = "windows")]
unsafe impl Send for RawWindowsSerialPort {}

#[cfg(target_os = "windows")]
impl Read for RawWindowsSerialPort {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::ptr::null_mut;

        let mut bytes_read = 0u32;
        let ok = unsafe {
            ReadFile(
                self.handle,
                buf.as_mut_ptr().cast(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut bytes_read,
                null_mut(),
            )
        } != 0;

        if ok {
            Ok(bytes_read as usize)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for RawWindowsSerialPort {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading_at(updated_at_ms: u64) -> WeightReading {
        WeightReading {
            kg: 1.0,
            value: 1.0,
            unit: WeightUnit::Kg,
            stable: true,
            connected: true,
            protocol: "generic".into(),
            port: None,
            raw: None,
            updated_at_ms,
        }
    }

    fn handled(lines: &[&str]) -> WeightReading {
        let reading = Arc::new(RwLock::new(reading_at(0)));
        let mut tracker = StabilityTracker::new(2, 50);
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                thread::sleep(Duration::from_millis(60));
            }
            handle_frame(&reading, ScaleProtocol::Generic, "test", &mut tracker, line);
        }
        let reading = reading.read().unwrap().clone();
        reading
    }

    #[test]
    fn equal_readings_become_stable_after_the_window() {
        let frame = "ST,GS,+  0.435kg";
        assert!(!handled(&[frame]).stable);
        let reading = handled(&[frame, frame]);
        assert!(reading.stable);
        assert!((reading.kg - 0.435).abs() < 1e-9);
        // A different weight starts over.
        assert!(!handled(&[frame, frame, "ST,GS,+  0.900kg"]).stable);
    }

    #[test]
    fn the_scale_unstable_flag_wins() {
        let frame = "US,GS,+  0.435kg";
        let reading = handled(&[frame, frame, frame]);
        assert!(!reading.stable);
        assert!(reading.updated_at_ms > 0);
    }

    #[test]
    fn overload_drops_the_previous_weight() {
        let frame = "ST,GS,+  0.435kg";
        let reading = handled(&[frame, frame, "OL,GS,+  0.000kg"]);
        assert_eq!(reading.updated_at_ms, 0);
        assert!(!reading.stable);
    }

    #[test]
    fn port_labels_leave_out_the_serial_number() {
        let usb = serialport::SerialPortType::UsbPort(serialport::UsbPortInfo {
            vid: 0x067b,
            pid: 0x2303,
            serial_number: Some("SECRET123".into()),
            manufacturer: Some("Prolific".into()),
            product: Some("USB-Serial".into()),
        });
        let label = describe_port(&usb);
        assert_eq!(label, "USB Prolific USB-Serial (VID:067B PID:2303)");
        assert!(!label.contains("SECRET"));
    }

    #[test]
    fn old_readings_expire_unless_disabled() {
        let reading = reading_at(10_000);
        assert!(!is_stale(&reading, 3000, 12_000));
        assert!(is_stale(&reading, 3000, 13_001));
        assert!(!is_stale(&reading, 0, 999_999));
        // A clock set back must not expire a fresh reading.
        assert!(!is_stale(&reading, 3000, 5_000));
    }
}
