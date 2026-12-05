use std::{
    process::Command,
    sync::{Arc, OnceLock},
    thread,
    time::Instant,
};

use tokio::sync::oneshot;
use tracing::{error, info, warn};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    TrayIconBuilder,
};
use winit::{
    application::ApplicationHandler,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
};

use crate::{
    config::AgentConfig,
    config_store::ConfigStore,
    icon::{build_tray_icon, is_template},
    panel::{Panel, PanelAction, Section},
    paths::{self, APP_DISPLAY_NAME},
    run_server,
    scale::ScaleManager,
    AppState,
};

#[derive(Debug, Clone)]
enum UserEvent {
    Menu(MenuEvent),
    Command(AgentCommand),
    /// The panel wants a frame at this time.
    PanelRepaint(Instant),
}

/// Requests the HTTP side (`PUT /config`) sends to the tray event loop.
#[derive(Debug, Clone, Copy)]
pub(crate) enum AgentCommand {
    /// The stored configuration changed; refresh the tray status and icon.
    ConfigChanged,
}

/// Lets the HTTP server reach the tray event loop, which only exists once the tray runs.
#[derive(Default)]
pub(crate) struct TrayHandle {
    proxy: OnceLock<EventLoopProxy<UserEvent>>,
}

impl TrayHandle {
    /// Returns false when the event loop is not running (yet, or any more).
    pub(crate) fn send(&self, command: AgentCommand) -> bool {
        self.proxy
            .get()
            .is_some_and(|proxy| proxy.send_event(UserEvent::Command(command)).is_ok())
    }
}

pub(crate) fn run(state: AppState, open_panel: Option<Section>) {
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let tray_state = state.clone();

    let server_thread = thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();

        runtime.block_on(async move {
            let shutdown = async move {
                let _ = shutdown_rx.await;
            };

            if let Err(err) = run_server(state, shutdown).await {
                error!("Failed to run hardware agent server: {err}");
            }
        });
    });

    if let Err(err) = run_tray_app(tray_state, shutdown_tx, open_panel) {
        error!("Tray application failed: {err}");
    }

    let _ = server_thread.join();
}

fn run_tray_app(
    state: AppState,
    shutdown_tx: oneshot::Sender<()>,
    open_panel: Option<Section>,
) -> Result<(), String> {
    let event_loop = build_event_loop()?;
    let _ = state.tray.proxy.set(event_loop.create_proxy());

    let menu_proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event));
    }));

    let mut app = TrayApp::new(state, shutdown_tx, event_loop.create_proxy());
    app.open_panel_on_start = open_panel;
    event_loop.run_app(&mut app).map_err(|err| err.to_string())
}

fn build_event_loop() -> Result<EventLoop<UserEvent>, String> {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

        EventLoop::<UserEvent>::with_user_event()
            .with_activation_policy(ActivationPolicy::Accessory)
            .build()
            .map_err(|err| err.to_string())
    }

    #[cfg(not(target_os = "macos"))]
    {
        EventLoop::<UserEvent>::with_user_event()
            .build()
            .map_err(|err| err.to_string())
    }
}

struct TrayApp {
    config_store: Arc<ConfigStore>,
    scale: Arc<ScaleManager>,
    config: AgentConfig,
    listening_port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
    state: AppState,
    event_proxy: EventLoopProxy<UserEvent>,
    open_panel_on_start: Option<Section>,
    panel: Option<Panel>,
    tray_icon: Option<tray_icon::TrayIcon>,
    status_item: Option<MenuItem>,
    open_panel_item: Option<MenuItem>,
    reload_config_item: Option<MenuItem>,
    restart_item: Option<MenuItem>,
    open_config_item: Option<MenuItem>,
    open_logs_item: Option<MenuItem>,
    quit_item: Option<MenuItem>,
}

impl TrayApp {
    fn new(
        state: AppState,
        shutdown_tx: oneshot::Sender<()>,
        event_proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        let config_store = Arc::clone(&state.config_store);
        let scale = Arc::clone(&state.scale);
        let config = config_store.get();
        let listening_port = config.port;

        Self {
            config_store,
            scale,
            listening_port,
            config,
            shutdown_tx: Some(shutdown_tx),
            state,
            event_proxy,
            open_panel_on_start: None,
            panel: None,
            tray_icon: None,
            status_item: None,
            open_panel_item: None,
            reload_config_item: None,
            restart_item: None,
            open_config_item: None,
            open_logs_item: None,
            quit_item: None,
        }
    }

    fn build_tray(&mut self) -> Result<(), String> {
        let menu = Menu::new();
        let status_text = status_label(&self.config, self.listening_port);
        let status_item = MenuItem::new(status_text, false, None);
        let open_panel_item = MenuItem::new("Abrir panel", true, None);
        let reload_config_item = MenuItem::new("Recargar configuración", true, None);
        let restart_item = MenuItem::new("Reiniciar agente", true, None);
        let open_config_item = MenuItem::new("Abrir carpeta de configuración", true, None);
        let open_logs_item = MenuItem::new("Abrir carpeta de registros", true, None);
        let quit_item = MenuItem::new("Salir", true, None);

        menu.append(&status_item).map_err(|err| err.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| err.to_string())?;
        menu.append(&open_panel_item)
            .map_err(|err| err.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| err.to_string())?;
        menu.append(&reload_config_item)
            .map_err(|err| err.to_string())?;
        menu.append(&restart_item).map_err(|err| err.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| err.to_string())?;
        menu.append(&open_config_item)
            .map_err(|err| err.to_string())?;
        menu.append(&open_logs_item)
            .map_err(|err| err.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| err.to_string())?;
        menu.append(&quit_item).map_err(|err| err.to_string())?;

        let tooltip = format!(
            "{APP_DISPLAY_NAME}\n{}",
            status_label(&self.config, self.listening_port)
        );
        let tray_icon = TrayIconBuilder::new()
            .with_tooltip(tooltip)
            .with_menu(Box::new(menu))
            .with_icon(build_tray_icon(&self.config.tray_icon)?)
            .with_icon_as_template(is_template(&self.config.tray_icon))
            .build()
            .map_err(|err| err.to_string())?;

        self.status_item = Some(status_item);
        self.open_panel_item = Some(open_panel_item);
        self.reload_config_item = Some(reload_config_item);
        self.restart_item = Some(restart_item);
        self.open_config_item = Some(open_config_item);
        self.open_logs_item = Some(open_logs_item);
        self.quit_item = Some(quit_item);
        self.tray_icon = Some(tray_icon);

        Ok(())
    }

    fn refresh_tray_status(&mut self) {
        let status_text = status_label(&self.config, self.listening_port);
        if let Some(item) = &self.status_item {
            item.set_text(&status_text);
        }

        if let Some(icon) = &self.tray_icon {
            let tooltip = format!("{APP_DISPLAY_NAME}\n{status_text}");
            if let Err(err) = icon.set_tooltip(Some(tooltip.as_str())) {
                warn!("Failed to update tray tooltip: {err}");
            }
            if let Ok(tray_image) = build_tray_icon(&self.config.tray_icon) {
                if let Err(err) = icon.set_icon(Some(tray_image)) {
                    warn!("Failed to update tray icon: {err}");
                }
                icon.set_icon_as_template(is_template(&self.config.tray_icon));
            }
        }
    }

    fn reload_config(&mut self) {
        match self.config_store.reload_from_disk() {
            Ok(config) => {
                self.config = config;
                self.scale.reload();
                self.refresh_tray_status();
                if let Some(panel) = &mut self.panel {
                    panel.config_changed();
                }
                info!("Configuration reloaded from disk");

                if self.config.port != self.listening_port {
                    warn!(
                        "Config port is {} but the agent is listening on {}. \
                         Use 'Reiniciar agente' to apply the new port.",
                        self.config.port, self.listening_port
                    );
                }
            }
            Err(err) => warn!("Failed to reload configuration: {err}"),
        }
    }

    /// Opens the panel window, or brings it to the front if it is already open.
    fn open_panel(&mut self, event_loop: &ActiveEventLoop, section: Option<Section>) {
        if let Some(panel) = &mut self.panel {
            if let Some(section) = section {
                panel.show_section(section);
            }
            panel.focus();
            return;
        }

        let proxy = self.event_proxy.clone();
        let wake = move |when| {
            let _ = proxy.send_event(UserEvent::PanelRepaint(when));
        };
        let section = section.unwrap_or(Section::Overview);
        match Panel::open(event_loop, self.state.clone(), section, wake) {
            Ok(panel) => self.panel = Some(panel),
            Err(err) => error!("Failed to open the panel: {err}"),
        }
    }

    fn handle_panel_actions(&mut self, actions: Vec<PanelAction>, event_loop: &ActiveEventLoop) {
        for action in actions {
            match action {
                PanelAction::ConfigChanged => {
                    self.config = self.config_store.get();
                    self.refresh_tray_status();
                }
                PanelAction::Restart => return self.restart_agent(event_loop),
            }
        }
    }

    fn restart_agent(&mut self, event_loop: &ActiveEventLoop) {
        let mut args: Vec<&str> = Vec::new();
        if self.panel.is_some() {
            args.push("--panel");
        }

        match std::env::current_exe() {
            Ok(exe) => match Command::new(exe).args(args).spawn() {
                Ok(_) => info!("Spawned new agent process for restart"),
                Err(err) => warn!("Failed to spawn agent restart: {err}"),
            },
            Err(err) => warn!("Failed to resolve agent executable for restart: {err}"),
        }

        if let Some(shutdown_tx) = self.shutdown_tx.take() {
            let _ = shutdown_tx.send(());
        }
        event_loop.exit();
    }

    fn handle_menu_event(&mut self, event: MenuEvent, event_loop: &ActiveEventLoop) {
        if self
            .open_panel_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            self.open_panel(event_loop, None);
            return;
        }

        if self
            .reload_config_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            self.reload_config();
            return;
        }

        if self
            .restart_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            self.restart_agent(event_loop);
            return;
        }

        if self
            .open_config_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            let folder = self
                .config_store
                .path()
                .parent()
                .map(std::path::PathBuf::from)
                .unwrap_or_else(paths::config_dir);
            if let Err(err) = open_folder(folder) {
                warn!("Failed to open config folder: {err}");
            }
            return;
        }

        if self
            .open_logs_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            if let Err(err) = open_folder(paths::log_dir()) {
                warn!("Failed to open logs folder: {err}");
            }
            return;
        }

        if self
            .quit_item
            .as_ref()
            .is_some_and(|item| event.id == *item.id())
        {
            if let Some(shutdown_tx) = self.shutdown_tx.take() {
                let _ = shutdown_tx.send(());
            }
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for TrayApp {
    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.id() == window_id) else {
            return;
        };

        let outcome = panel.on_window_event(event);
        // Closing the panel frees the window and the GPU; the agent keeps running in the tray.
        if outcome.close {
            self.panel = None;
        }
        self.handle_panel_actions(outcome.actions, event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let wake_at = self.panel.as_mut().and_then(Panel::before_sleep);
        event_loop.set_control_flow(match wake_at {
            Some(when) => ControlFlow::WaitUntil(when),
            None => ControlFlow::Wait,
        });
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.tray_icon.is_none() {
            if let Err(err) = self.build_tray() {
                error!("Failed to create tray icon: {err}");
                if let Some(shutdown_tx) = self.shutdown_tx.take() {
                    let _ = shutdown_tx.send(());
                }
                event_loop.exit();
                return;
            }

            if let Some(section) = self.open_panel_on_start.take() {
                self.open_panel(event_loop, Some(section));
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Menu(event) => self.handle_menu_event(event, event_loop),
            UserEvent::Command(AgentCommand::ConfigChanged) => {
                self.config = self.config_store.get();
                self.refresh_tray_status();
                if let Some(panel) = &mut self.panel {
                    panel.config_changed();
                }
            }
            UserEvent::PanelRepaint(when) => {
                if let Some(panel) = &mut self.panel {
                    panel.schedule(when);
                }
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(shutdown_tx) = self.shutdown_tx.take() {
            let _ = shutdown_tx.send(());
        }
    }
}

fn status_label(config: &AgentConfig, listening_port: u16) -> String {
    let printer = if let Some(name) = &config.printer.system_printer_name {
        format!("Impresora: {name}")
    } else if config.printer.prefer_system_backend {
        "Impresora: sistema (predeterminada)".to_string()
    } else {
        "Impresora: auto (HID o sistema)".to_string()
    };

    let scale = if config.scale.enabled {
        let port = config.scale.serial_port.as_deref().unwrap_or("sin puerto");
        format!("Balanza: {} ({})", config.scale.protocol, port)
    } else {
        "Balanza: desactivada".to_string()
    };

    let port = if config.port == listening_port {
        format!("Puerto: {listening_port}")
    } else {
        format!(
            "Puerto: {listening_port} (config: {}, reiniciar)",
            config.port
        )
    };

    format!("{printer} | {scale} | {port}")
}

pub(crate) fn open_folder(path: std::path::PathBuf) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(&path)?;

    #[cfg(target_os = "windows")]
    Command::new("explorer").arg(path).spawn()?;

    #[cfg(target_os = "macos")]
    Command::new("open").arg(path).spawn()?;

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    Command::new("xdg-open").arg(path).spawn()?;

    Ok(())
}
