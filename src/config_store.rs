use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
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
}

#[derive(Clone)]
pub struct ConfigStore {
    inner: Arc<RwLock<StoredConfig>>,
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
        }
    }

    pub fn get(&self) -> AgentConfig {
        self.inner.read().expect("config lock").agent.clone()
    }

    pub fn path(&self) -> PathBuf {
        self.inner.read().expect("config lock").path.clone()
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
        Ok(normalized) => normalized,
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
}

#[derive(Debug, Deserialize, Serialize, Default)]
pub struct PrinterConfigUpdate {
    pub usb_vendor_id: Option<String>,
    pub usb_product_id: Option<String>,
    pub usb_endpoint: Option<u8>,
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
            if let Some(v) = printer.usb_endpoint {
                next.printer.usb_endpoint = v;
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

        next
    }
}
