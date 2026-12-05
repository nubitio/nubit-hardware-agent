use serde::{Deserialize, Serialize};

/// Configuration loaded from `config.toml` next to the binary,
/// or from `~/.config/nubit-hardware-agent/config.toml` as fallback.
/// Legacy `efact-hardware-agent` / `efact-printer-agent` paths are still read for upgrades.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct AgentConfig {
    /// HTTP port to listen on. Default: 8765
    #[serde(default = "default_port")]
    pub port: u16,

    /// Tray icon style: auto, color, dark, or light.
    #[serde(default = "default_tray_icon")]
    pub tray_icon: String,

    /// Panel colors: auto (follow the system), dark, or light.
    #[serde(default = "default_panel_theme")]
    pub panel_theme: String,

    /// Printer settings. Top-level keys remain supported for legacy configs.
    #[serde(default, flatten)]
    pub printer: PrinterConfig,

    #[serde(default)]
    pub scale: ScaleConfig,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct PrinterConfig {
    /// Specific USB vendor_id to target (hex string, e.g. "04b8" for Epson).
    pub usb_vendor_id: Option<String>,

    /// Specific USB product_id to target (hex string).
    pub usb_product_id: Option<String>,

    /// USB output endpoint address. Default: 0x01 (most thermal printers).
    #[serde(default = "default_endpoint")]
    pub usb_endpoint: u8,

    /// Chunk size in bytes when writing to USB. Default: 4096
    #[serde(default = "default_chunk_size")]
    pub chunk_size: usize,

    /// Optional system printer name to target through the OS print spooler.
    pub system_printer_name: Option<String>,

    /// Prefer the system print backend before trying USB HID.
    #[serde(default)]
    pub prefer_system_backend: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct ScaleConfig {
    /// Enable RS-232 scale integration.
    #[serde(default)]
    pub enabled: bool,

    /// Serial port path, e.g. COM3, /dev/ttyUSB0, /dev/cu.usbserial-*
    pub serial_port: Option<String>,

    /// Scale protocol. See GET /scale/protocols for supported values.
    #[serde(default = "default_scale_protocol")]
    pub protocol: String,

    #[serde(default = "default_baud_rate")]
    pub baud_rate: u32,

    #[serde(default = "default_data_bits")]
    pub data_bits: u8,

    #[serde(default = "default_parity")]
    pub parity: String,

    #[serde(default = "default_stop_bits")]
    pub stop_bits: u8,

    /// Identical consecutive readings required to mark weight as stable.
    #[serde(default = "default_stable_reads")]
    pub stable_reads: u8,

    /// Minimum milliseconds between identical readings for stability.
    #[serde(default = "default_stable_window_ms")]
    pub stable_window_ms: u64,
}

fn default_port() -> u16 {
    8765
}

fn default_tray_icon() -> String {
    "auto".to_string()
}

fn default_panel_theme() -> String {
    "auto".to_string()
}

fn default_endpoint() -> u8 {
    0x01
}

fn default_chunk_size() -> usize {
    4096
}

fn default_scale_protocol() -> String {
    "generic".to_string()
}

fn default_baud_rate() -> u32 {
    9600
}

fn default_data_bits() -> u8 {
    8
}

fn default_parity() -> String {
    "none".to_string()
}

fn default_stop_bits() -> u8 {
    1
}

fn default_stable_reads() -> u8 {
    3
}

fn default_stable_window_ms() -> u64 {
    200
}

impl Default for PrinterConfig {
    fn default() -> Self {
        Self {
            usb_vendor_id: None,
            usb_product_id: None,
            usb_endpoint: default_endpoint(),
            chunk_size: default_chunk_size(),
            system_printer_name: None,
            prefer_system_backend: false,
        }
    }
}

impl Default for ScaleConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            serial_port: None,
            protocol: default_scale_protocol(),
            baud_rate: default_baud_rate(),
            data_bits: default_data_bits(),
            parity: default_parity(),
            stop_bits: default_stop_bits(),
            stable_reads: default_stable_reads(),
            stable_window_ms: default_stable_window_ms(),
        }
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            port: default_port(),
            tray_icon: default_tray_icon(),
            panel_theme: default_panel_theme(),
            printer: PrinterConfig::default(),
            scale: ScaleConfig::default(),
        }
    }
}

impl AgentConfig {
    /// Trims text fields and checks every value, as the panel does before saving.
    /// The error is a message for the person editing the settings (in Spanish, like the panel).
    pub fn normalized(mut self) -> Result<Self, String> {
        fn clean(value: &mut Option<String>) {
            *value = value
                .take()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
        }

        fn hex_id(label: &str, value: &mut Option<String>) -> Result<(), String> {
            clean(value);
            if let Some(v) = value {
                let digits = v.trim_start_matches("0x").to_ascii_lowercase();
                if digits.is_empty()
                    || digits.len() > 4
                    || u16::from_str_radix(&digits, 16).is_err()
                {
                    return Err(format!(
                        "{label}: usa hasta 4 dígitos hexadecimales, por ejemplo 04b8."
                    ));
                }
                *v = digits;
            }
            Ok(())
        }

        if self.port < 1024 {
            return Err("El puerto HTTP debe estar entre 1024 y 65535.".into());
        }

        self.tray_icon = self.tray_icon.trim().to_ascii_lowercase();
        if !["auto", "color", "dark", "light"].contains(&self.tray_icon.as_str()) {
            return Err("Icono de bandeja: usa auto, color, dark o light.".into());
        }
        self.panel_theme = self.panel_theme.trim().to_ascii_lowercase();
        if !["auto", "dark", "light"].contains(&self.panel_theme.as_str()) {
            return Err("Tema del panel: usa auto, dark o light.".into());
        }

        clean(&mut self.printer.system_printer_name);
        hex_id("Vendor ID", &mut self.printer.usb_vendor_id)?;
        hex_id("Product ID", &mut self.printer.usb_product_id)?;
        if self.printer.usb_product_id.is_some() && self.printer.usb_vendor_id.is_none() {
            return Err("Indica el Vendor ID junto con el Product ID.".into());
        }
        if !(2..=65536).contains(&self.printer.chunk_size) {
            return Err("El tamaño de bloque debe estar entre 2 y 65536 bytes.".into());
        }

        let scale = &mut self.scale;
        clean(&mut scale.serial_port);
        if crate::scale::ScaleProtocol::parse_id(&scale.protocol).is_none() {
            return Err(format!(
                "Protocolo de balanza desconocido: {}.",
                scale.protocol
            ));
        }
        scale.parity = scale.parity.trim().to_ascii_lowercase();
        if !["none", "odd", "even"].contains(&scale.parity.as_str()) {
            return Err("Paridad: usa none, odd o even.".into());
        }
        if !(5..=8).contains(&scale.data_bits) {
            return Err("Los bits de datos deben estar entre 5 y 8.".into());
        }
        if !(1..=2).contains(&scale.stop_bits) {
            return Err("Los bits de parada deben ser 1 o 2.".into());
        }
        if scale.baud_rate == 0 {
            return Err("La velocidad (baudios) debe ser mayor que cero.".into());
        }
        if scale.stable_reads == 0 {
            return Err("Las lecturas para estabilidad deben ser al menos 1.".into());
        }
        if scale.enabled && scale.serial_port.is_none() {
            return Err("Elige el puerto serie antes de activar la balanza.".into());
        }

        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_cleans_and_validates() {
        let mut config = AgentConfig::default();
        config.printer.system_printer_name = Some("  ".into());
        config.printer.usb_vendor_id = Some("0x04B8".into());
        let config = config.normalized().unwrap();
        assert_eq!(config.printer.system_printer_name, None);
        assert_eq!(config.printer.usb_vendor_id.as_deref(), Some("04b8"));

        let mut bad = AgentConfig::default();
        bad.scale.enabled = true;
        assert!(bad.normalized().is_err());

        let mut bad = AgentConfig::default();
        bad.scale.protocol = "nope".into();
        assert!(bad.normalized().is_err());
    }

    #[test]
    fn config_without_panel_theme_still_loads() {
        let config: AgentConfig = toml::from_str("port = 9000").unwrap();
        assert_eq!(config.panel_theme, "auto");
    }
}
