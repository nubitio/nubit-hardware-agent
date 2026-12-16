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

    /// New versions: auto (install when the agent is not in use), notify (only show them
    /// in the panel) or off. Only changed from the panel or the file.
    #[serde(default = "default_auto_update")]
    pub auto_update: String,

    /// Web origins allowed to call the API, e.g. "https://app.example.com".
    /// Empty: any page in a browser on this machine can call it.
    /// Only changed from the panel or the file, never through the API.
    #[serde(default)]
    pub allowed_origins: Vec<String>,

    /// Printer settings. Top-level keys remain supported for legacy configs.
    #[serde(default, flatten)]
    pub printer: PrinterConfig,

    #[serde(default)]
    pub scale: ScaleConfig,

    /// More printers, each reached by its name: `POST /print?printer=<name>`.
    /// The settings above stay the printer used when a job names none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub printers: Vec<NamedPrinter>,
}

/// An extra printer (a label printer, a kitchen printer) on the system print queue.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Default)]
pub struct NamedPrinter {
    /// What a job asks for: letters, digits, `-` and `_`. Stored in lowercase.
    pub name: String,

    /// The printer's name in the OS print queue. A named printer never falls back to
    /// another one: a label must not come out of the receipt printer.
    pub system_printer_name: String,
}

impl AgentConfig {
    /// The extra printer a job asked for, whatever the case of the name.
    pub fn named_printer(&self, name: &str) -> Option<&NamedPrinter> {
        let name = name.trim();
        self.printers
            .iter()
            .find(|printer| printer.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct PrinterConfig {
    /// Specific USB vendor_id to target (hex string, e.g. "04b8" for Epson).
    pub usb_vendor_id: Option<String>,

    /// Specific USB product_id to target (hex string).
    pub usb_product_id: Option<String>,

    // `usb_endpoint` was a setting until 0.5.3. Nothing ever read it (HID writes do not
    // take an endpoint), so it is gone; the key is ignored in files that still have it.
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

    /// A reading older than this is no longer reported. 0 keeps the last one forever
    /// (for scales that only transmit when a key is pressed).
    #[serde(default = "default_max_age_ms")]
    pub max_age_ms: u64,
}

fn default_port() -> u16 {
    8765
}

fn default_tray_icon() -> String {
    "auto".to_string()
}

fn default_auto_update() -> String {
    "auto".to_string()
}

fn default_panel_theme() -> String {
    "auto".to_string()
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

fn default_max_age_ms() -> u64 {
    3000
}

impl Default for PrinterConfig {
    fn default() -> Self {
        Self {
            usb_vendor_id: None,
            usb_product_id: None,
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
            max_age_ms: default_max_age_ms(),
        }
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            port: default_port(),
            tray_icon: default_tray_icon(),
            panel_theme: default_panel_theme(),
            auto_update: default_auto_update(),
            allowed_origins: Vec::new(),
            printer: PrinterConfig::default(),
            scale: ScaleConfig::default(),
            printers: Vec::new(),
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

        self.auto_update = self.auto_update.trim().to_ascii_lowercase();
        if !crate::update::UpdateMode::IDS.contains(&self.auto_update.as_str()) {
            return Err("Actualizaciones: usa auto, notify u off.".into());
        }

        let mut origins = Vec::new();
        for origin in &self.allowed_origins {
            let origin = origin.trim().trim_end_matches('/').to_ascii_lowercase();
            if origin.is_empty() {
                continue;
            }
            let host = origin
                .strip_prefix("https://")
                .or_else(|| origin.strip_prefix("http://"));
            // `*.` may lead the host to allow every subdomain of a domain with a dot in
            // it: `*.example.com`, not `*.com` or a `*` anywhere else.
            let valid = host.is_some_and(|host| {
                let (name, wildcard) = match host.strip_prefix("*.") {
                    Some(rest) => (rest, true),
                    None => (host, false),
                };
                !name.is_empty()
                    && !name.contains(['/', ' ', '*'])
                    && !name.starts_with('.')
                    && (!wildcard || name.split(':').next().is_some_and(|n| n.contains('.')))
            });
            if !valid {
                return Err(format!(
                    "Origen permitido no válido: {origin}. Usa la forma https://app.ejemplo.com o https://*.ejemplo.com."
                ));
            }
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        self.allowed_origins = origins;

        clean(&mut self.printer.system_printer_name);
        if let Some(name) = &self.printer.system_printer_name
            && (name.len() > 255 || name.chars().any(char::is_control))
        {
            return Err("El nombre de la impresora no es válido.".into());
        }
        hex_id("Vendor ID", &mut self.printer.usb_vendor_id)?;
        hex_id("Product ID", &mut self.printer.usb_product_id)?;
        if self.printer.usb_product_id.is_some() && self.printer.usb_vendor_id.is_none() {
            return Err("Indica el Vendor ID junto con el Product ID.".into());
        }
        if !(2..=65536).contains(&self.printer.chunk_size) {
            return Err("El tamaño de bloque debe estar entre 2 y 65536 bytes.".into());
        }

        if self.printers.len() > 16 {
            return Err("Se admiten hasta 16 impresoras adicionales.".into());
        }
        let mut names: Vec<String> = Vec::new();
        for printer in &mut self.printers {
            printer.name = printer.name.trim().to_ascii_lowercase();
            printer.system_printer_name = printer.system_printer_name.trim().to_string();
            let name = &printer.name;
            if name.is_empty()
                || name.len() > 32
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(format!(
                    "Nombre de impresora adicional no válido: \"{name}\". Usa letras, números, guion o guion bajo (hasta 32), por ejemplo etiquetas."
                ));
            }
            if names.contains(name) {
                return Err(format!(
                    "Hay dos impresoras adicionales llamadas \"{name}\"."
                ));
            }
            let target = &printer.system_printer_name;
            if target.is_empty() {
                return Err(format!("Elige la impresora del sistema para \"{name}\"."));
            }
            if target.len() > 255 || target.chars().any(char::is_control) {
                return Err(format!(
                    "El nombre de la impresora del sistema de \"{name}\" no es válido."
                ));
            }
            names.push(name.clone());
        }

        let scale = &mut self.scale;
        clean(&mut scale.serial_port);
        // Aliases and retired ids are stored under the id the panel lists.
        match crate::scale::ScaleProtocol::parse_id(&scale.protocol) {
            Some(protocol) => scale.protocol = protocol.info().id.to_string(),
            None => {
                return Err(format!(
                    "Protocolo de balanza desconocido: {}.",
                    scale.protocol
                ));
            }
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

        let mut retired = AgentConfig::default();
        retired.scale.protocol = "Magellan".into();
        assert_eq!(retired.normalized().unwrap().scale.protocol, "generic");

        let mut bad = AgentConfig::default();
        bad.scale.protocol = "nope".into();
        assert!(bad.normalized().is_err());

        let mut bad = AgentConfig::default();
        bad.printer.system_printer_name = Some("POS\n80".into());
        assert!(bad.normalized().is_err());
    }

    #[test]
    fn normalized_checks_allowed_origins() {
        let config = AgentConfig {
            allowed_origins: vec![" https://App.Example.com/ ".into(), "".into()],
            ..Default::default()
        };
        let config = config.normalized().unwrap();
        assert_eq!(config.allowed_origins, ["https://app.example.com"]);

        let config = AgentConfig {
            allowed_origins: vec!["https://*.Nubit.pe".into()],
            ..Default::default()
        };
        assert_eq!(
            config.normalized().unwrap().allowed_origins,
            ["https://*.nubit.pe"]
        );

        for bad in [
            "app.example.com",
            "https://a.com/x",
            "https://*",
            "https://*.pe",
            "https://*.*.nubit.pe",
            "https://erp.*.pe",
            "https://*nubit.pe",
        ] {
            let config = AgentConfig {
                allowed_origins: vec![bad.into()],
                ..Default::default()
            };
            assert!(config.normalized().is_err(), "{bad}");
        }
    }

    #[test]
    fn allowed_origins_survive_a_toml_round_trip() {
        let config = AgentConfig {
            allowed_origins: vec!["https://app.example.com".into()],
            ..Default::default()
        };
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<AgentConfig>(&text).unwrap(), config);
    }

    #[test]
    fn retired_keys_in_old_files_are_ignored() {
        let config: AgentConfig = toml::from_str("usb_endpoint = 1\nchunk_size = 64").unwrap();
        assert_eq!(config.printer.chunk_size, 64);
        assert!(!toml::to_string(&config).unwrap().contains("usb_endpoint"));
    }

    #[test]
    fn named_printers_are_checked_and_survive_a_toml_round_trip() {
        let config: AgentConfig = toml::from_str(
            "port = 9000\n[[printers]]\nname = \" Etiquetas \"\nsystem_printer_name = \"ZDesigner ZD220\"\n",
        )
        .unwrap();
        let config = config.normalized().unwrap();
        assert_eq!(config.printers[0].name, "etiquetas");
        assert_eq!(
            config
                .named_printer("ETIQUETAS")
                .unwrap()
                .system_printer_name,
            "ZDesigner ZD220"
        );
        assert!(config.named_printer("cocina").is_none());

        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<AgentConfig>(&text).unwrap(), config);
        // No extra printers: the file keeps the shape older agents wrote.
        assert!(
            !toml::to_string(&AgentConfig::default())
                .unwrap()
                .contains("printers")
        );

        let printer = |name: &str, target: &str| NamedPrinter {
            name: name.into(),
            system_printer_name: target.into(),
        };
        for bad in [
            vec![printer("", "Zebra")],
            vec![printer("mis etiquetas", "Zebra")],
            vec![printer("etiquetas", " ")],
            vec![printer("etiquetas", "Zebra"), printer("Etiquetas", "Otra")],
        ] {
            let config = AgentConfig {
                printers: bad.clone(),
                ..Default::default()
            };
            assert!(config.normalized().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn auto_update_defaults_to_auto_and_is_validated() {
        let config: AgentConfig = toml::from_str("port = 9000").unwrap();
        assert_eq!(config.auto_update, "auto");

        let config = AgentConfig {
            auto_update: " Notify ".into(),
            ..Default::default()
        };
        assert_eq!(config.normalized().unwrap().auto_update, "notify");

        let config = AgentConfig {
            auto_update: "weekly".into(),
            ..Default::default()
        };
        assert!(config.normalized().is_err());
    }

    #[test]
    fn config_without_panel_theme_still_loads() {
        let config: AgentConfig = toml::from_str("port = 9000").unwrap();
        assert_eq!(config.panel_theme, "auto");
    }
}
