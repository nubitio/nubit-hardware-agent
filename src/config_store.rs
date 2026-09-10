use std::{
    io::Write,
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
                        if let Err(err) = restrict_permissions(&path) {
                            tracing::warn!("Failed to restrict config permissions: {err}");
                        }
                        tracing::info!("Loaded config from {}", path.display());
                        return Self::from_parts(path, agent);
                    }
                    Err(err) => tracing::warn!("Failed to parse {}: {err}", path.display()),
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&path)?
                .write_all(toml.as_bytes())?;
        }
        #[cfg(not(unix))]
        std::fs::write(&path, toml)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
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
            let agent = toml::from_str::<AgentConfig>(&contents)?;
            restrict_permissions(&path)?;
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

fn restrict_permissions(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Payload accepted by PUT /config — port changes require agent restart.
#[derive(Debug, Deserialize, Serialize)]
pub struct AgentConfigUpdate {
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub tray_icon: Option<String>,
    pub allowed_origins: Option<Vec<String>>,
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

        if let Some(allowed_origins) = self.allowed_origins {
            next.allowed_origins = allowed_origins;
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
