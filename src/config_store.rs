use std::{
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::AgentConfig;
use crate::paths::{config_file_candidates, default_config_path};

#[derive(Debug, Error)]
pub enum ConfigStoreError {
    #[error("Failed to serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),

    #[error("Failed to parse config: {0}")]
    Parse(#[from] toml::de::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A value is out of range; the message is for the person changing the settings.
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone)]
pub struct ConfigStore {
    inner: Arc<RwLock<StoredConfig>>,
    /// Held across read-change-save, so two updates at once do not undo each other.
    updating: Arc<Mutex<()>>,
}

#[derive(Clone)]
struct StoredConfig {
    path: PathBuf,
    agent: AgentConfig,
}

impl ConfigStore {
    pub fn load() -> Self {
        for path in config_file_candidates() {
            if !path.exists() {
                continue;
            }

            match std::fs::read_to_string(&path) {
                Ok(contents) => match toml::from_str::<AgentConfig>(&contents) {
                    Ok(agent) => {
                        tracing::info!("Loaded config from {}", path.display());
                        return Self::from_parts(path, checked(agent));
                    }
                    Err(err) => {
                        tracing::error!("Failed to parse {}: {err}", path.display());
                        keep_invalid_copy(&path);
                    }
                },
                Err(err) => tracing::warn!("Failed to read {}: {err}", path.display()),
            }
        }

        tracing::info!("No config.toml found, using defaults");
        Self::from_parts(default_config_path(), AgentConfig::default())
    }

    fn from_parts(path: PathBuf, agent: AgentConfig) -> Self {
        Self {
            inner: Arc::new(RwLock::new(StoredConfig { path, agent })),
            updating: Arc::default(),
        }
    }

    pub fn get(&self) -> AgentConfig {
        self.inner.read().expect("config lock").agent.clone()
    }

    pub fn path(&self) -> PathBuf {
        self.inner.read().expect("config lock").path.clone()
    }

    /// Changes the current configuration and saves it, as one step.
    pub fn update(
        &self,
        change: impl FnOnce(AgentConfig) -> Result<AgentConfig, String>,
    ) -> Result<PathBuf, ConfigStoreError> {
        let _guard = self.updating.lock().unwrap_or_else(|e| e.into_inner());
        let next = change(self.get()).map_err(ConfigStoreError::Invalid)?;
        self.save(next)
    }

    pub fn save(&self, agent: AgentConfig) -> Result<PathBuf, ConfigStoreError> {
        let toml = toml::to_string_pretty(&agent)?;
        let path = self.path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Write a sibling file and rename it over the old one, so a crash or a full disk
        // midway never leaves half a config.
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, toml)?;
        if let Err(err) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.into());
        }
        self.inner.write().expect("config lock").agent = agent;
        Ok(path)
    }

    /// Re-read `config.toml` from disk into memory. Used after manual edits from the tray.
    pub fn reload_from_disk(&self) -> Result<AgentConfig, ConfigStoreError> {
        let mut candidates = vec![self.path()];
        for path in config_file_candidates() {
            if !candidates.iter().any(|existing| existing == &path) {
                candidates.push(path);
            }
        }

        for path in candidates {
            if !path.exists() {
                continue;
            }

            let contents = std::fs::read_to_string(&path)?;
            let agent = checked(toml::from_str::<AgentConfig>(&contents)?);
            let mut guard = self.inner.write().expect("config lock");
            guard.path = path.clone();
            guard.agent = agent.clone();
            tracing::info!("Reloaded config from {}", path.display());
            return Ok(agent);
        }

        Err(ConfigStoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "No config.toml found to reload",
        )))
    }
}

/// Applies the panel's clean-up to a hand-edited file. A file with a value out of range
/// is still used as written, with the problem in the log.
fn checked(agent: AgentConfig) -> AgentConfig {
    match agent.clone().normalized() {
        Ok(normalized) => {
            if normalized.scale.protocol != agent.scale.protocol {
                tracing::warn!(
                    "Scale protocol \"{}\" in config.toml is read as \"{}\"",
                    agent.scale.protocol,
                    normalized.scale.protocol
                );
            }
            normalized
        }
        Err(message) => {
            tracing::warn!("config.toml has an invalid value: {message}");
            agent
        }
    }
}

/// The agent falls back to defaults when a file does not parse, and the next save would
/// replace it. Keep what the person wrote next to it.
fn keep_invalid_copy(path: &std::path::Path) {
    let mut copy = path.as_os_str().to_owned();
    copy.push(".invalid");
    match std::fs::copy(path, &copy) {
        Ok(_) => tracing::warn!(
            "Using default settings. The unreadable file was copied to {}",
            PathBuf::from(copy).display()
        ),
        Err(err) => tracing::warn!("Could not keep a copy of the unreadable config: {err}"),
    }
}

/// Payload accepted by PUT /config — port changes require agent restart.
#[derive(Debug, Deserialize, Serialize)]
pub struct AgentConfigUpdate {
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub tray_icon: Option<String>,
    #[serde(default)]
    pub printer: Option<PrinterConfigUpdate>,
    #[serde(default)]
    pub scale: Option<crate::config::ScaleConfig>,
    /// Replaces the whole list of extra printers.
    #[serde(default)]
    pub printers: Option<Vec<crate::config::NamedPrinter>>,
}

#[derive(Debug, Deserialize, Serialize, Default)]
pub struct PrinterConfigUpdate {
    pub usb_vendor_id: Option<String>,
    pub usb_product_id: Option<String>,
    pub chunk_size: Option<usize>,
    pub system_printer_name: Option<String>,
    pub prefer_system_backend: Option<bool>,
}

impl AgentConfigUpdate {
    pub fn merge_into(self, current: AgentConfig) -> AgentConfig {
        let mut next = current;

        if let Some(port) = self.port {
            next.port = port;
        }

        if let Some(tray_icon) = self.tray_icon {
            next.tray_icon = tray_icon;
        }

        if let Some(printer) = self.printer {
            if let Some(v) = printer.usb_vendor_id {
                next.printer.usb_vendor_id = Some(v);
            }
            if let Some(v) = printer.usb_product_id {
                next.printer.usb_product_id = Some(v);
            }
            if let Some(v) = printer.chunk_size {
                next.printer.chunk_size = v;
            }
            if let Some(v) = printer.system_printer_name {
                next.printer.system_printer_name = Some(v);
            }
            if let Some(v) = printer.prefer_system_backend {
                next.printer.prefer_system_backend = v;
            }
        }

        if let Some(scale) = self.scale {
            next.scale = scale;
        }

        if let Some(printers) = self.printers {
            next.printers = printers;
        }

        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &std::path::Path) -> ConfigStore {
        std::fs::create_dir_all(dir).unwrap();
        ConfigStore::from_parts(dir.join("config.toml"), AgentConfig::default())
    }

    #[test]
    fn printer_fields_merge_and_scale_is_replaced() {
        let mut current = AgentConfig::default();
        current.printer.system_printer_name = Some("POS".into());
        current.scale.baud_rate = 4800;
        current.allowed_origins = vec!["https://app.example.com".into()];

        let update: AgentConfigUpdate = serde_json::from_str(
            r#"{ "printer": { "prefer_system_backend": true },
                 "scale": { "enabled": true, "serial_port": "COM3" },
                 "allowed_origins": [] }"#,
        )
        .unwrap();
        let next = update.merge_into(current);

        assert!(next.printer.prefer_system_backend);
        assert_eq!(next.printer.system_printer_name.as_deref(), Some("POS"));
        assert_eq!(next.scale.serial_port.as_deref(), Some("COM3"));
        assert_eq!(next.scale.baud_rate, 9600);
        // Not part of the API payload: a web page cannot open the agent to other sites.
        assert_eq!(next.allowed_origins, ["https://app.example.com"]);
    }

    #[test]
    fn update_saves_valid_changes_and_refuses_invalid_ones() {
        let dir = std::env::temp_dir().join(format!("nha-store-test-{}", std::process::id()));
        let store = store_in(&dir);

        let path = store
            .update(|mut config| {
                config.port = 9000;
                config.normalized()
            })
            .unwrap();
        assert_eq!(store.get().port, 9000);
        let on_disk: AgentConfig =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk.port, 9000);
        assert!(!dir.join("config.toml.tmp").exists());

        let refused = store.update(|mut config| {
            config.port = 80;
            config.normalized()
        });
        assert!(matches!(refused, Err(ConfigStoreError::Invalid(_))));
        assert_eq!(store.get().port, 9000);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
