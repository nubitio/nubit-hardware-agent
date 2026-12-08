//! What the panel shows and does: five sections over the agent's live state.

use std::{
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
    Vec2,
};

use super::{
    theme::{self, ink, Textures, Theme, ACCENT, BRAND, R_LG, R_MD, WHITE},
    widgets::{self, ButtonKind},
};
use crate::{
    config::AgentConfig,
    logs, paths,
    scale::{ScaleStatus, SerialPortInfo, WeightReading, SUPPORTED_PROTOCOLS},
    update::UpdateState,
    AppState,
};

const MAX_LOG_LINES: usize = 3000;
const CONTENT_WIDTH: f32 = 860.0;
const BAUD_RATES: [u32; 8] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Overview,
    Printer,
    Scale,
    Logs,
    Agent,
}

impl Section {
    /// Section named on the command line (`--panel=balanza`); unknown names open the overview.
    pub fn from_arg(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "impresora" | "printer" => Self::Printer,
            "balanza" | "scale" => Self::Scale,
            "registros" | "logs" => Self::Logs,
            "agente" | "agent" => Self::Agent,
            _ => Self::Overview,
        }
    }
}

/// Things the panel asks the tray application to do after a frame.
pub enum PanelAction {
    /// The stored configuration changed: refresh the tray status and icon.
    ConfigChanged,
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LevelFilter {
    All,
    Warnings,
    Errors,
}

struct LogEntry {
    time: String,
    level: Level,
    label: &'static str,
    message: String,
    raw: String,
}

struct Toast {
    text: String,
    is_error: bool,
    until: Instant,
}

pub struct PanelApp {
    state: AppState,
    theme: Theme,
    textures: Textures,
    section: Section,
    /// The system's preference, used while `panel_theme` is "auto".
    system_dark: bool,

    saved: AgentConfig,
    draft: AgentConfig,
    /// What is typed in the allowed-origins field; `draft.allowed_origins` is its parsed form.
    origins_text: String,

    printers: Option<Vec<String>>,
    printers_rx: Option<Receiver<Vec<String>>>,
    ports: Option<Vec<SerialPortInfo>>,
    print_rx: Option<Receiver<Result<(), String>>>,

    logs: Vec<LogEntry>,
    log_offset: Option<u64>,
    last_log_poll: Option<Instant>,
    log_filter: LevelFilter,
    log_query: String,
    log_follow: bool,
    /// Errors already in view, so the badge counts only new ones.
    errors_seen: usize,

    toast: Option<Toast>,
    actions: Vec<PanelAction>,
}

impl PanelApp {
    pub fn new(ctx: &egui::Context, state: AppState, section: Section, system_dark: bool) -> Self {
        theme::install_fonts(ctx);
        let saved = state.config_store.get();
        let theme = Theme::new(resolve_dark(&saved.panel_theme, system_dark));
        theme.apply(ctx);

        Self {
            textures: Textures::load(ctx),
            origins_text: saved.allowed_origins.join(", "),
            draft: saved.clone(),
            saved,
            state,
            theme,
            section,
            system_dark,
            printers: None,
            printers_rx: None,
            ports: None,
            print_rx: None,
            logs: Vec::new(),
            log_offset: None,
            last_log_poll: None,
            log_filter: LevelFilter::All,
            log_query: String::new(),
            log_follow: true,
            errors_seen: 0,
            toast: None,
            actions: Vec::new(),
        }
    }

    pub fn take_actions(&mut self) -> Vec<PanelAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn show_section(&mut self, section: Section) {
        self.section = section;
    }

    /// The stored configuration changed outside the panel (API, tray reload).
    pub fn config_changed(&mut self, ctx: &egui::Context) {
        let stored = self.state.config_store.get();
        if !self.is_dirty() {
            self.draft = stored.clone();
        }
        self.saved = stored;
        self.refresh_theme(ctx);
    }

    pub fn system_theme_changed(&mut self, ctx: &egui::Context, dark: bool) {
        self.system_dark = dark;
        self.refresh_theme(ctx);
    }

    fn refresh_theme(&mut self, ctx: &egui::Context) {
        let dark = resolve_dark(&self.saved.panel_theme, self.system_dark);
        if dark != self.theme.dark {
            self.theme = Theme::new(dark);
            self.theme.apply(ctx);
        }
    }

    /// The theme the window frame should take: forced when the person chose one, the
    /// system's otherwise.
    pub fn window_theme(&self) -> Option<winit::window::Theme> {
        match self.saved.panel_theme.as_str() {
            "dark" => Some(winit::window::Theme::Dark),
            "light" => Some(winit::window::Theme::Light),
            _ => None,
        }
    }

    fn is_dirty(&self) -> bool {
        self.draft != self.saved
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error: false,
            until: Instant::now() + Duration::from_millis(3200),
        });
    }

    fn notify_error(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error: true,
            until: Instant::now() + Duration::from_secs(7),
        });
    }

    // ── Frame ────────────────────────────────────────────────────────────────

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll_background(ui.ctx());
        let th = self.theme;

        egui::Panel::left("rail")
            .exact_size(228.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(th.rail)
                    .inner_margin(Margin::symmetric(12, 16)),
            )
            .show(ui, |ui| self.rail(ui));

        if self.state.listening_port != self.saved.port {
            egui::Panel::top("restart-notice")
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(BRAND)
                        .inner_margin(Margin::symmetric(36, 10)),
                )
                .show(ui, |ui| self.restart_notice(ui));
        }

        if self.is_dirty() {
            egui::Panel::bottom("save-bar")
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(th.surface)
                        .stroke(Stroke::new(1.0, th.border))
                        .inner_margin(Margin::symmetric(36, 12)),
                )
                .show(ui, |ui| self.save_bar(ui));
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(th.canvas))
            .show(ui, |ui| {
                // The rail's edge.
                let rect = ui.max_rect();
                ui.painter()
                    .vline(rect.left(), rect.y_range(), Stroke::new(1.0, th.border));

                if self.section == Section::Logs {
                    self.padded(ui, f32::INFINITY, |this, ui| this.logs_view(ui));
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.padded(ui, CONTENT_WIDTH, |this, ui| match this.section {
                                Section::Overview => this.overview(ui),
                                Section::Printer => this.printer_view(ui),
                                Section::Scale => this.scale_view(ui),
                                Section::Agent => this.agent_view(ui),
                                Section::Logs => {}
                            });
                        });
                }
            });

        self.toast_ui(ui.ctx());

        // Weight, status and logs change on their own; keep the panel live while it is open.
        ui.ctx().request_repaint_after(Duration::from_millis(300));
    }

    /// Lays `add` out in a centered column of at most `max_width`, with page padding.
    fn padded(&mut self, ui: &mut Ui, max_width: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        let available = ui.available_width();
        let width = (available - 72.0).min(max_width).max(200.0);
        let side = ((available - width) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.add_space(28.0);
                add(self, ui);
                ui.add_space(28.0);
            });
        });
    }

    // ── Rail ─────────────────────────────────────────────────────────────────

    fn rail(&mut self, ui: &mut Ui) {
        let th = self.theme;
        ui.spacing_mut().item_spacing.y = 2.0;

        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.add(widgets::picture(
                &self.textures.isotipo,
                Vec2::new(34.0, 28.0),
            ));
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new("Hardware Agent")
                        .color(th.text)
                        .font(FontId::new(15.0, theme::semibold())),
                );
                ui.label(RichText::new("Nubit Labs").color(th.text_3).size(12.0));
            });
        });
        ui.add_space(18.0);

        let unseen_errors = self
            .logs
            .iter()
            .filter(|entry| entry.level == Level::Error)
            .count()
            .saturating_sub(self.errors_seen);

        let entries = [
            (Section::Overview, "Resumen", &self.textures.home, None),
            (Section::Printer, "Impresora", &self.textures.printer, None),
            (Section::Scale, "Balanza", &self.textures.scale, None),
            (
                Section::Logs,
                "Registros",
                &self.textures.logs,
                Some(unseen_errors),
            ),
            (Section::Agent, "Agente", &self.textures.agent, None),
        ];
        let mut go = None;
        for (section, label, texture, badge) in entries {
            let badge = badge.filter(|_| self.section != Section::Logs);
            if widgets::nav_item(ui, &th, texture, label, self.section == section, badge).clicked()
            {
                go = Some(section);
            }
        }
        if let Some(section) = go {
            self.section = section;
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("v{}", self.state.version))
                        .color(th.text_3)
                        .size(12.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (texture, hint) = if th.dark {
                        (&self.textures.sun, "Cambiar a tema claro")
                    } else {
                        (&self.textures.moon, "Cambiar a tema oscuro")
                    };
                    if widgets::icon_button(ui, &th, texture, hint).clicked() {
                        self.toggle_theme(ui.ctx());
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                let (color, text) = match self.state.server_error.get() {
                    Some(error) => (th.danger, format!("API detenida: {error}")),
                    None => (
                        th.ok,
                        format!("Activo en 127.0.0.1:{}", self.state.listening_port),
                    ),
                };
                ui.painter().circle_filled(dot.center(), 4.0, color);
                ui.label(RichText::new(text).color(th.text_2).size(12.0));
            });
            ui.add_space(4.0);
            let (line, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter()
                .hline(line.x_range(), line.center().y, Stroke::new(1.0, th.border));
        });
    }

    /// The theme choice is saved at once, apart from any settings still being edited.
    fn toggle_theme(&mut self, ctx: &egui::Context) {
        let next = if self.theme.dark { "light" } else { "dark" };
        let mut stored = self.saved.clone();
        stored.panel_theme = next.to_owned();
        match self.state.config_store.save(stored.clone()) {
            Ok(_) => {
                self.draft.panel_theme = next.to_owned();
                self.saved = stored;
            }
            Err(err) => tracing::warn!("Failed to save the panel theme: {err}"),
        }
        self.theme = Theme::new(next == "dark");
        self.theme.apply(ctx);
    }

    // ── Bars ─────────────────────────────────────────────────────────────────

    fn restart_notice(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "El puerto guardado es {}, pero el agente sigue en el {}. Reinícialo para aplicar el cambio.",
                    self.saved.port, self.state.listening_port
                ))
                .color(WHITE),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = egui::Button::new(
                    RichText::new("Reiniciar agente")
                        .color(WHITE)
                        .font(FontId::new(13.5, theme::medium())),
                )
                .fill(Color32::from_white_alpha(36))
                .stroke(Stroke::new(1.0, Color32::from_white_alpha(77)));
                if ui.add(button).clicked() {
                    self.actions.push(PanelAction::Restart);
                }
            });
        });
    }

    fn save_bar(&mut self, ui: &mut Ui) {
        let th = self.theme;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Hay cambios sin guardar.")
                    .color(th.text)
                    .font(FontId::new(14.0, theme::medium())),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, &th, ButtonKind::Primary, None, "Guardar cambios").clicked()
                {
                    self.save();
                }
                if widgets::button(ui, &th, ButtonKind::Ghost, None, "Descartar").clicked() {
                    self.draft = self.saved.clone();
                }
            });
        });
    }

    fn save(&mut self) {
        let config = match self.draft.clone().normalized() {
            Ok(config) => config,
            Err(message) => return self.notify_error(message),
        };
        match self.state.config_store.save(config.clone()) {
            Ok(_) => {
                self.saved = config.clone();
                self.draft = config;
                self.state.scale.reload();
                self.actions.push(PanelAction::ConfigChanged);
                tracing::info!("Configuration saved from the panel");
                self.notify("Cambios guardados.");
            }
            Err(err) => self.notify_error(format!("No se pudo guardar: {err}")),
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else { return };
        if Instant::now() >= toast.until {
            self.toast = None;
            return;
        }
        let edge = if toast.is_error {
            self.theme.danger
        } else {
            ACCENT
        };
        egui::Area::new("toast".into())
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-20.0, 20.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::INVERSE)
                    .stroke(Stroke::new(1.0, edge))
                    .corner_radius(CornerRadius::same(R_MD))
                    .inner_margin(Margin::symmetric(16, 11))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.label(RichText::new(&toast.text).color(WHITE));
                    });
            });
    }

    fn head(
        &mut self,
        ui: &mut Ui,
        title: &str,
        subtitle: &str,
        action: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let th = self.theme;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).color(th.text).heading());
                ui.label(RichText::new(subtitle).color(th.text_2));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| action(self, ui));
        });
        ui.add_space(16.0);
    }

    // ── Resumen ──────────────────────────────────────────────────────────────

    fn overview(&mut self, ui: &mut Ui) {
        let th = self.theme;
        self.head(
            ui,
            "Resumen",
            "Estado de los dispositivos conectados a este equipo.",
            |_, _| {},
        );
        self.readout(ui, "Balanza", "Actívala en Balanza para ver el peso aquí.");
        ui.add_space(20.0);

        let status = self.state.scale.status();
        let printer = &self.saved.printer;
        let printer_text = if let Some(name) = &printer.system_printer_name {
            format!("Cola del sistema: {name}")
        } else if let Some(vendor) = &printer.usb_vendor_id {
            format!("USB directo, fabricante {}", vendor.to_uppercase())
        } else if printer.prefer_system_backend {
            "Impresora predeterminada del sistema".to_owned()
        } else {
            "Automática: USB directo y, si no hay, la cola del sistema".to_owned()
        };
        let (scale_text, scale_bad) = scale_summary(&status);
        let api_text = format!("http://127.0.0.1:{}", self.state.listening_port);

        let mut go = None;
        widgets::group(ui, &th, |rows, ui| {
            let devices = [
                (Section::Printer, "Impresora", printer_text.as_str(), false),
                (Section::Scale, "Balanza", scale_text.as_str(), scale_bad),
                (Section::Agent, "API local", api_text.as_str(), false),
            ];
            for (section, title, text, bad) in devices {
                let color = if bad { th.danger } else { th.text_2 };
                rows.row_with(ui, title, text, color, |ui| {
                    if widgets::button(ui, &th, ButtonKind::Ghost, None, "Configurar").clicked() {
                        go = Some(section);
                    }
                });
            }
        });
        if let Some(section) = go {
            self.section = section;
        }

        ui.add_space(22.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Actividad reciente")
                    .color(th.text_2)
                    .font(FontId::new(13.0, theme::medium())),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .link(
                        RichText::new("Ver todos los registros")
                            .color(th.link)
                            .size(13.0),
                    )
                    .clicked()
                {
                    self.section = Section::Logs;
                }
            });
        });
        ui.add_space(4.0);
        console_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
            let start = self.logs.len().saturating_sub(6);
            if self.logs.is_empty() {
                ui.label(RichText::new("Sin actividad todavía.").color(ink::DIM));
            }
            for entry in &self.logs[start..] {
                log_row(ui, entry);
            }
        });
    }

    // ── Scale readout ────────────────────────────────────────────────────────

    fn readout(&mut self, ui: &mut Ui, name: &str, off_hint: &str) {
        let th = self.theme;
        let status = self.state.scale.status();
        let reading: Option<WeightReading> = self.state.scale.weight().ok();
        let live = reading.as_ref().is_some_and(|r| r.connected);
        let stable = live && reading.as_ref().is_some_and(|r| r.stable);
        let failed = status.enabled && !status.connected && status.last_error.is_some();

        Frame::new()
            .fill(th.readout)
            .stroke(Stroke::new(1.0, Color32::from_white_alpha(31)))
            .corner_radius(CornerRadius::same(R_LG))
            .inner_margin(Margin::symmetric(22, 16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(name)
                            .color(ink::TEXT)
                            .font(FontId::new(14.0, theme::medium())),
                    );
                    if status.enabled {
                        if let Some(port) = &status.port {
                            widgets::chip(ui, port);
                        }
                        widgets::chip(ui, &status.protocol);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, color) = if !status.enabled {
                            ("Sin lectura", ink::DIM)
                        } else if stable {
                            ("Estable", ACCENT)
                        } else if live {
                            ("Midiendo", ink::TEXT)
                        } else if failed {
                            ("Sin conexión", ink::ERROR)
                        } else if status.connected {
                            ("Esperando datos", ink::DIM)
                        } else {
                            ("Conectando", ink::DIM)
                        };
                        ui.label(RichText::new(text).color(color).size(13.0));
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 4.0, color);
                    });
                });

                if !status.enabled {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Balanza desactivada")
                            .color(ink::FAINT)
                            .size(28.0),
                    );
                    ui.label(RichText::new(off_hint).color(ink::DIM).monospace());
                    return;
                }

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (text, color) = match &reading {
                        Some(r) if live => (format!("{:.3}", r.kg), WHITE),
                        _ => ("-.---".to_owned(), ink::FAINT),
                    };
                    ui.label(
                        RichText::new(text)
                            .color(color)
                            .font(FontId::new(76.0, theme::light())),
                    );
                    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                        ui.add_space(14.0);
                        ui.label(RichText::new("kg").color(ink::DIM).size(22.0));
                    });
                });

                let (bar, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 3.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(bar, CornerRadius::same(2), Color32::from_white_alpha(20));
                let target = if stable {
                    1.0
                } else if live {
                    0.45
                } else {
                    0.0
                };
                let fill = ui
                    .ctx()
                    .animate_value_with_time(ui.id().with("bar"), target, 0.25);
                if fill > 0.0 {
                    let mut filled = bar;
                    filled.set_width(bar.width() * fill);
                    ui.painter()
                        .rect_filled(filled, CornerRadius::same(2), ACCENT);
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }

                ui.add_space(4.0);
                let raw = if failed {
                    status.last_error.clone().unwrap_or_default()
                } else if let Some(raw) = reading.as_ref().and_then(|r| r.raw.as_deref()) {
                    format!("Trama: {raw}")
                } else {
                    "Todavía no llega ninguna trama de la balanza.".to_owned()
                };
                ui.add(egui::Label::new(RichText::new(raw).color(ink::DIM).monospace()).truncate());
            });
    }

    // ── Impresora ────────────────────────────────────────────────────────────

    fn printer_view(&mut self, ui: &mut Ui) {
        let th = self.theme;
        if self.printers.is_none() && self.printers_rx.is_none() {
            self.load_printers();
        }

        self.head(
            ui,
            "Impresora",
            "Tickets ESC/POS por USB directo o por la cola del sistema, y más impresoras por nombre.",
            |this, ui| {
                let busy = this.print_rx.is_some();
                let label = if busy {
                    "Imprimiendo…"
                } else {
                    "Imprimir prueba"
                };
                let texture = &this.textures.printer;
                if widgets::button_enabled(ui, &th, ButtonKind::Ghost, Some(texture), label, !busy)
                    .clicked()
                {
                    this.test_print();
                }
            },
        );

        let all = self.printers.clone().unwrap_or_default();
        let (hid, system): (Vec<String>, Vec<String>) =
            all.into_iter().partition(|name| hid_ids(name).is_some());
        let loading = self.printers_rx.is_some();
        let mut refresh = false;
        let mut use_hid: Option<(String, String)> = None;

        widgets::group_title(ui, &th, "Destino");
        let draft = &mut self.draft.printer;
        let saved = &self.saved.printer;
        let refresh_icon = &self.textures.refresh;
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Orden de envío",
                "Qué canal se intenta primero. Si falla, el agente prueba el otro.",
                |ui| {
                    widgets::segmented(
                        ui,
                        &th,
                        &mut draft.prefer_system_backend,
                        &[(false, "USB directo"), (true, "Cola del sistema")],
                    );
                },
            );
            rows.row(
                ui,
                "Impresora del sistema",
                "La que usa la cola de impresión.",
                |ui| {
                    if widgets::icon_button(ui, &th, refresh_icon, "Volver a buscar impresoras")
                        .clicked()
                    {
                        refresh = true;
                    }
                    let current = draft.system_printer_name.clone();
                    let label = match &current {
                        None if loading => "Buscando…".to_owned(),
                        None => "Predeterminada del sistema".to_owned(),
                        Some(name) if system.contains(name) || loading => name.clone(),
                        Some(name) => format!("{name} (no disponible)"),
                    };
                    let combo = egui::ComboBox::from_id_salt("system-printer")
                        .width(250.0)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.system_printer_name,
                                None,
                                "Predeterminada del sistema",
                            );
                            for name in &system {
                                ui.selectable_value(
                                    &mut draft.system_printer_name,
                                    Some(name.clone()),
                                    name,
                                );
                            }
                        });
                    if draft.system_printer_name != saved.system_printer_name {
                        widgets::mark_modified(ui, combo.response.rect);
                    }
                },
            );
        });

        widgets::group_title(ui, &th, "USB directo");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Impresoras USB detectadas",
                "Sin identificadores, el agente usa la primera de una marca conocida.",
                |ui| {
                    ui.vertical(|ui| {
                        if hid.is_empty() {
                            let text = if loading {
                                "Buscando…"
                            } else {
                                "Ninguna conectada ahora."
                            };
                            ui.label(RichText::new(text).color(th.text_3).size(13.0));
                        }
                        for name in &hid {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(name).size(13.0));
                                if widgets::button(ui, &th, ButtonKind::Ghost, None, "Usar esta")
                                    .clicked()
                                {
                                    use_hid = hid_ids(name);
                                }
                            });
                        }
                    });
                },
            );
            rows.row(
                ui,
                "Vendor ID",
                "Hexadecimal, por ejemplo 04b8 para Epson.",
                |ui| {
                    optional_text(
                        ui,
                        &mut draft.usb_vendor_id,
                        &saved.usb_vendor_id,
                        "Automático",
                    )
                },
            );
            rows.row(
                ui,
                "Product ID",
                "Hexadecimal. Requiere el Vendor ID.",
                |ui| {
                    optional_text(
                        ui,
                        &mut draft.usb_product_id,
                        &saved.usb_product_id,
                        "Automático",
                    );
                },
            );
            rows.row(ui, "Tamaño de bloque", "Bytes por escritura USB.", |ui| {
                number(ui, &mut draft.chunk_size, saved.chunk_size, 2..=65536);
            });
        });

        widgets::group_title(ui, &th, "Impresoras adicionales");
        let extra = &mut self.draft.printers;
        let saved_extra = &self.saved.printers;
        let mut remove: Option<usize> = None;
        let mut add = false;
        widgets::group(ui, &th, |rows, ui| {
            for (index, printer) in extra.iter_mut().enumerate() {
                let saved = saved_extra.get(index);
                rows.row(
                    ui,
                    "Nombre",
                    "Con el que la aplicación la pide, por ejemplo etiquetas.",
                    |ui| {
                        if widgets::button(ui, &th, ButtonKind::Ghost, None, "Quitar").clicked() {
                            remove = Some(index);
                        }
                        let response =
                            widgets::text_field(ui, &mut printer.name, 150.0, "etiquetas", true);
                        if saved.is_none_or(|saved| saved.name != printer.name) {
                            widgets::mark_modified(ui, response.rect);
                        }
                    },
                );
                rows.row(
                    ui,
                    "Impresora del sistema",
                    "Solo imprime en esta; si no está, el trabajo falla.",
                    |ui| {
                        let current = printer.system_printer_name.clone();
                        let label = if current.is_empty() {
                            "Elegir…".to_owned()
                        } else if system.contains(&current) || loading {
                            current.clone()
                        } else {
                            format!("{current} (no disponible)")
                        };
                        let combo = egui::ComboBox::from_id_salt(("extra-printer", index))
                            .width(250.0)
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                for name in &system {
                                    ui.selectable_value(
                                        &mut printer.system_printer_name,
                                        name.clone(),
                                        name,
                                    );
                                }
                            });
                        if saved.is_none_or(|saved| {
                            saved.system_printer_name != printer.system_printer_name
                        }) {
                            widgets::mark_modified(ui, combo.response.rect);
                        }
                    },
                );
            }
            rows.row(
                ui,
                "Otra impresora",
                "Para etiquetas, cocina o un segundo ticket. La aplicación la elige por su nombre; los trabajos sin nombre van a la impresora de arriba.",
                |ui| {
                    if widgets::button(ui, &th, ButtonKind::Ghost, None, "Agregar impresora")
                        .clicked()
                    {
                        add = true;
                    }
                },
            );
        });
        if let Some(index) = remove {
            self.draft.printers.remove(index);
        }
        if add {
            self.draft.printers.push(Default::default());
        }

        if let Some((vendor, product)) = use_hid {
            self.draft.printer.usb_vendor_id = Some(vendor);
            self.draft.printer.usb_product_id = Some(product);
        }
        if refresh {
            self.load_printers();
        }
    }

    /// Listing system printers runs an OS command, so it happens off the UI thread.
    fn load_printers(&mut self) {
        let (tx, rx) = mpsc::channel();
        let printer = self.state.printer.clone();
        std::thread::spawn(move || {
            let _ = tx.send(printer.list());
        });
        self.printers_rx = Some(rx);
    }

    fn test_print(&mut self) {
        if self.is_dirty() {
            return self.notify_error("Guarda los cambios antes de imprimir la prueba.");
        }
        let (tx, rx) = mpsc::channel();
        let printer = self.state.printer.clone();
        let ticket = test_ticket(self.state.version);
        std::thread::spawn(move || {
            let _ = tx.send(printer.print(&ticket).map_err(|err| err.to_string()));
        });
        self.print_rx = Some(rx);
    }

    // ── Balanza ──────────────────────────────────────────────────────────────

    fn scale_view(&mut self, ui: &mut Ui) {
        let th = self.theme;
        if self.ports.is_none() {
            self.ports = Some(self.state.scale.list_ports());
        }

        self.head(
            ui,
            "Balanza",
            "Balanzas RS-232 con lectura continua de peso.",
            |_, _| {},
        );
        self.readout(
            ui,
            "Lectura en vivo",
            "Activa «Leer la balanza» y elige el puerto serie.",
        );

        let ports = self.ports.clone().unwrap_or_default();
        let mut refresh = false;
        let draft = &mut self.draft.scale;
        let saved = &self.saved.scale;
        let refresh_icon = &self.textures.refresh;

        widgets::group_title(ui, &th, "Conexión");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Leer la balanza",
                "Mantiene abierto el puerto serie y publica el peso.",
                |ui| {
                    widgets::switch(ui, &th, &mut draft.enabled);
                },
            );
            rows.row(
                ui,
                "Puerto serie",
                "Donde está conectada la balanza o su adaptador USB.",
                |ui| {
                    if widgets::icon_button(ui, &th, refresh_icon, "Volver a buscar puertos")
                        .clicked()
                    {
                        refresh = true;
                    }
                    let label = match &draft.serial_port {
                        None => "Sin elegir".to_owned(),
                        Some(name) if ports.iter().any(|p| &p.name == name) => name.clone(),
                        Some(name) => format!("{name} (no disponible)"),
                    };
                    let combo = egui::ComboBox::from_id_salt("serial-port")
                        .width(250.0)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut draft.serial_port, None, "Sin elegir");
                            for port in &ports {
                                ui.selectable_value(
                                    &mut draft.serial_port,
                                    Some(port.name.clone()),
                                    &port.name,
                                );
                            }
                        });
                    if draft.serial_port != saved.serial_port {
                        widgets::mark_modified(ui, combo.response.rect);
                    }
                },
            );
            let protocol = SUPPORTED_PROTOCOLS.iter().find(|p| p.id == draft.protocol);
            let hint = protocol.map_or("", |p| p.description);
            rows.row(ui, "Protocolo", hint, |ui| {
                let label = protocol
                    .map_or(draft.protocol.as_str(), |p| p.name)
                    .to_owned();
                let before = draft.protocol.clone();
                let combo = egui::ComboBox::from_id_salt("protocol")
                    .width(250.0)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for p in SUPPORTED_PROTOCOLS {
                            ui.selectable_value(&mut draft.protocol, p.id.to_owned(), p.name);
                        }
                    });
                // Picking a protocol also proposes the speed that hardware normally uses.
                if draft.protocol != before {
                    if let Some(p) = SUPPORTED_PROTOCOLS.iter().find(|p| p.id == draft.protocol) {
                        draft.baud_rate = p.default_baud_rate;
                    }
                }
                if draft.protocol != saved.protocol {
                    widgets::mark_modified(ui, combo.response.rect);
                }
            });
        });

        widgets::group_title(ui, &th, "Puerto serie");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Velocidad",
                "Baudios. Si la trama sale ilegible, prueba 4800 o 2400.",
                |ui| {
                    let combo = egui::ComboBox::from_id_salt("baud")
                        .width(250.0)
                        .selected_text(draft.baud_rate.to_string())
                        .show_ui(ui, |ui| {
                            for rate in BAUD_RATES {
                                ui.selectable_value(&mut draft.baud_rate, rate, rate.to_string());
                            }
                        });
                    if draft.baud_rate != saved.baud_rate {
                        widgets::mark_modified(ui, combo.response.rect);
                    }
                },
            );
            rows.row(ui, "Bits de datos", "", |ui| {
                widgets::segmented(ui, &th, &mut draft.data_bits, &[(7, "7"), (8, "8")]);
            });
            rows.row(ui, "Paridad", "", |ui| {
                let mut parity = match draft.parity.as_str() {
                    "even" => "even",
                    "odd" => "odd",
                    _ => "none",
                };
                let options = [("none", "Ninguna"), ("even", "Par"), ("odd", "Impar")];
                if widgets::segmented(ui, &th, &mut parity, &options) {
                    draft.parity = parity.to_owned();
                }
            });
            rows.row(ui, "Bits de parada", "", |ui| {
                widgets::segmented(ui, &th, &mut draft.stop_bits, &[(1, "1"), (2, "2")]);
            });
        });

        widgets::group_title(ui, &th, "Peso estable");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Lecturas iguales",
                "Cuántas seguidas hacen falta para dar el peso por estable.",
                |ui| number(ui, &mut draft.stable_reads, saved.stable_reads, 1..=50),
            );
            rows.row(
                ui,
                "Ventana",
                "Milisegundos mínimos entre esas lecturas.",
                |ui| {
                    number(
                        ui,
                        &mut draft.stable_window_ms,
                        saved.stable_window_ms,
                        0..=10000,
                    )
                },
            );
        });

        if refresh {
            self.ports = Some(self.state.scale.list_ports());
        }
    }

    // ── Registros ────────────────────────────────────────────────────────────

    fn logs_view(&mut self, ui: &mut Ui) {
        let th = self.theme;
        self.errors_seen = self
            .logs
            .iter()
            .filter(|entry| entry.level == Level::Error)
            .count();

        let path = paths::log_file().display().to_string();
        self.head(ui, "Registros", &path, |_, _| {});

        ui.horizontal(|ui| {
            widgets::segmented(
                ui,
                &th,
                &mut self.log_filter,
                &[
                    (LevelFilter::All, "Todo"),
                    (LevelFilter::Warnings, "Avisos y errores"),
                    (LevelFilter::Errors, "Errores"),
                ],
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(
                    ui,
                    &th,
                    ButtonKind::Ghost,
                    Some(&self.textures.folder),
                    "Abrir carpeta",
                )
                .clicked()
                {
                    self.open_folder(paths::log_dir());
                }
                if widgets::button(
                    ui,
                    &th,
                    ButtonKind::Ghost,
                    Some(&self.textures.copy),
                    "Copiar",
                )
                .clicked()
                {
                    self.copy_logs(ui.ctx());
                }
                ui.checkbox(&mut self.log_follow, "Seguir");
                let width = ui.available_width() - 8.0;
                widgets::text_field(
                    ui,
                    &mut self.log_query,
                    width,
                    "Buscar en los registros",
                    false,
                );
            });
        });
        ui.add_space(6.0);

        let query = self.log_query.trim().to_lowercase();
        let filter = self.log_filter;
        let visible: Vec<&LogEntry> = self
            .logs
            .iter()
            .filter(|entry| entry_matches(entry, filter, &query))
            .collect();

        let height = (ui.available_height() - 28.0).max(120.0);
        console_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(height);
            if visible.is_empty() {
                let text = if self.logs.is_empty() {
                    "El agente todavía no ha escrito registros."
                } else {
                    "Ningún registro coincide con el filtro."
                };
                ui.centered_and_justified(|ui| ui.label(RichText::new(text).color(ink::DIM)));
                return;
            }
            let row_height = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
            ui.spacing_mut().item_spacing.y = 4.0;
            let output = ScrollArea::both()
                .auto_shrink([false, false])
                .stick_to_bottom(self.log_follow)
                .show_rows(ui, row_height - 4.0, visible.len(), |ui, range| {
                    for entry in &visible[range] {
                        log_row(ui, entry);
                    }
                });
            // Scrolling up to read stops following; going back to the end resumes it.
            let at_end = output.state.offset.y + output.inner_rect.height()
                >= output.content_size.y - row_height;
            if ui.rect_contains_pointer(output.inner_rect)
                && ui.input(|i| i.smooth_scroll_delta.y != 0.0)
            {
                self.log_follow = at_end;
            }
        });
    }

    fn copy_logs(&mut self, ctx: &egui::Context) {
        let query = self.log_query.trim().to_lowercase();
        let text = self
            .logs
            .iter()
            .filter(|entry| entry_matches(entry, self.log_filter, &query))
            .map(|entry| entry.raw.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        ctx.copy_text(text);
        self.notify("Registros copiados.");
    }

    // ── Agente ───────────────────────────────────────────────────────────────

    fn agent_view(&mut self, ui: &mut Ui) {
        let th = self.theme;
        self.head(
            ui,
            "Agente",
            "El servicio local que conecta las aplicaciones web con el hardware.",
            |this, ui| {
                if widgets::button(
                    ui,
                    &th,
                    ButtonKind::Ghost,
                    Some(&this.textures.power),
                    "Reiniciar agente",
                )
                .clicked()
                {
                    this.actions.push(PanelAction::Restart);
                }
            },
        );

        let config_path = self.state.config_store.path();
        let log_path = paths::log_file();
        let mut open: Option<std::path::PathBuf> = None;
        let mut reload = false;
        let draft = &mut self.draft;
        let saved = &self.saved;
        let folder = &self.textures.folder;
        // The draft was replaced from outside the field (saved, discarded, reloaded).
        let origins_text = &mut self.origins_text;
        if parse_origins(origins_text) != draft.allowed_origins {
            *origins_text = draft.allowed_origins.join(", ");
        }

        widgets::group_title(ui, &th, "API local");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(
                ui,
                "Puerto HTTP",
                "Solo acepta conexiones desde este equipo (127.0.0.1). Cambiarlo requiere reiniciar el agente y actualizar las aplicaciones que lo usan.",
                |ui| number(ui, &mut draft.port, saved.port, 1024..=65535),
            );
            rows.row(ui, "Icono de la bandeja", "Se aplica al reiniciar.", |ui| {
                let options = [
                    ("auto", "Automático"),
                    ("color", "Color"),
                    ("dark", "Oscuro"),
                    ("light", "Claro"),
                ];
                let label = options
                    .iter()
                    .find(|(id, _)| *id == draft.tray_icon)
                    .map_or(draft.tray_icon.as_str(), |(_, name)| name)
                    .to_owned();
                let combo = egui::ComboBox::from_id_salt("tray-icon")
                    .width(250.0)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (id, name) in options {
                            ui.selectable_value(&mut draft.tray_icon, id.to_owned(), name);
                        }
                    });
                if draft.tray_icon != saved.tray_icon {
                    widgets::mark_modified(ui, combo.response.rect);
                }
            });
        });

        let updater = std::sync::Arc::clone(&self.state.updater);
        let version = self.state.version;
        widgets::group_title(ui, &th, "Actualizaciones");
        widgets::group(ui, &th, |rows, ui| {
            let state = updater.state();
            let (status, action) = update_summary(&state);
            let title = format!("Versión {version}");
            rows.row(ui, &title, &status, |ui| {
                let (label, install) = match action {
                    UpdateAction::Check => ("Buscar ahora", false),
                    UpdateAction::Install => ("Instalar ahora", true),
                    UpdateAction::Busy => return,
                };
                let kind = if install {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                };
                if widgets::button(ui, &th, kind, None, label).clicked() {
                    if install {
                        updater.install_now();
                    } else {
                        updater.check_now();
                    }
                }
            });
            rows.row(
                ui,
                "Versiones nuevas",
                "Automático las instala cuando el agente lleva 10 minutos sin imprimir ni pesar; el agente se reinicia unos segundos. Solo se instalan versiones firmadas por Nubit Labs.",
                |ui| {
                    let options = [
                        ("auto", "Instalar automáticamente"),
                        ("notify", "Solo avisar"),
                        ("off", "No buscar"),
                    ];
                    let label = options
                        .iter()
                        .find(|(id, _)| *id == draft.auto_update)
                        .map_or(draft.auto_update.as_str(), |(_, name)| name)
                        .to_owned();
                    let combo = egui::ComboBox::from_id_salt("auto-update")
                        .width(250.0)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for (id, name) in options {
                                ui.selectable_value(&mut draft.auto_update, id.to_owned(), name);
                            }
                        });
                    if draft.auto_update != saved.auto_update {
                        widgets::mark_modified(ui, combo.response.rect);
                    }
                },
            );
        });

        widgets::group_title(ui, &th, "Seguridad");
        widgets::group(ui, &th, |rows, ui| {
            let hint = if draft.allowed_origins.is_empty() {
                "Vacío: cualquier página abierta en este equipo puede imprimir, leer el peso y cambiar ajustes. Escribe la dirección de tu aplicación para que solo ella pueda (https://*.ejemplo.com para todos sus subdominios). Varias, separadas por comas."
            } else {
                "Solo estas direcciones pueden usar el agente desde el navegador. https://*.ejemplo.com permite todos los subdominios. Varias, separadas por comas."
            };
            rows.row(ui, "Sitios permitidos", hint, |ui| {
                let response =
                    widgets::text_field(ui, origins_text, 250.0, "https://app.ejemplo.com", true);
                if response.changed() {
                    draft.allowed_origins = parse_origins(origins_text);
                }
                if draft.allowed_origins != saved.allowed_origins {
                    widgets::mark_modified(ui, response.rect);
                }
            });
        });

        widgets::group_title(ui, &th, "Archivos");
        widgets::group(ui, &th, |rows, ui| {
            rows.row(ui, "Configuración", "", |ui| {
                if widgets::button(ui, &th, ButtonKind::Ghost, Some(folder), "Abrir carpeta")
                    .clicked()
                {
                    open = config_path.parent().map(Into::into);
                }
                if widgets::button(ui, &th, ButtonKind::Ghost, None, "Recargar desde el disco")
                    .clicked()
                {
                    reload = true;
                }
            });
            path_line(ui, &th, &config_path.display().to_string());
            rows.row(ui, "Registros", "", |ui| {
                if widgets::button(ui, &th, ButtonKind::Ghost, Some(folder), "Abrir carpeta")
                    .clicked()
                {
                    open = Some(paths::log_dir());
                }
            });
            path_line(ui, &th, &log_path.display().to_string());
        });

        ui.add_space(26.0);
        ui.horizontal(|ui| {
            let logo = if th.dark {
                &self.textures.logo_negative
            } else {
                &self.textures.logo
            };
            ui.add(widgets::picture(logo, Vec2::new(72.0, 48.0)));
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {}. Software libre con licencia MIT.",
                        paths::APP_DISPLAY_NAME,
                        self.state.version
                    ))
                    .color(th.text_2)
                    .size(13.0),
                );
                ui.hyperlink_to(
                    RichText::new("github.com/nubitio/nubit-hardware-agent")
                        .color(th.link)
                        .size(13.0),
                    "https://github.com/nubitio/nubit-hardware-agent",
                );
            });
        });

        if let Some(folder) = open {
            self.open_folder(folder);
        }
        if reload {
            self.reload_from_disk();
        }
    }

    fn open_folder(&mut self, folder: std::path::PathBuf) {
        if let Err(err) = crate::tray::open_folder(folder) {
            self.notify_error(format!("No se pudo abrir la carpeta: {err}"));
        }
    }

    /// Discards edits in progress: the file on disk is what the person asked for.
    fn reload_from_disk(&mut self) {
        match self.state.config_store.reload_from_disk() {
            Ok(config) => {
                self.saved = config.clone();
                self.draft = config;
                self.state.scale.reload();
                self.actions.push(PanelAction::ConfigChanged);
                tracing::info!("Configuration reloaded from disk");
                self.notify("Configuración recargada desde el disco.");
            }
            Err(err) => self.notify_error(format!("No se pudo recargar: {err}")),
        }
    }

    // ── Background work ──────────────────────────────────────────────────────

    fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.printers_rx {
            if let Ok(printers) = rx.try_recv() {
                self.printers = Some(printers);
                self.printers_rx = None;
            }
        }

        if let Some(rx) = &self.print_rx {
            if let Ok(result) = rx.try_recv() {
                self.print_rx = None;
                match result {
                    Ok(()) => self.notify("Prueba enviada a la impresora."),
                    Err(err) => self.notify_error(format!("No se pudo imprimir: {err}")),
                }
            }
        }

        let due = self
            .last_log_poll
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(1000));
        if due {
            self.last_log_poll = Some(Instant::now());
            if let Ok(chunk) = logs::read_log(&paths::log_file(), self.log_offset) {
                self.log_offset = Some(chunk.offset);
                let fresh = chunk.lines.into_iter().map(parse_log_line);
                if chunk.reset {
                    self.logs = fresh.collect();
                    // Errors already in the file when the panel opens are history, not news.
                    self.errors_seen = self
                        .logs
                        .iter()
                        .filter(|entry| entry.level == Level::Error)
                        .count();
                } else {
                    self.logs.extend(fresh);
                }
                if self.logs.len() > MAX_LOG_LINES {
                    let excess = self.logs.len() - MAX_LOG_LINES;
                    let dropped_errors = self.logs[..excess]
                        .iter()
                        .filter(|entry| entry.level == Level::Error)
                        .count();
                    self.errors_seen = self.errors_seen.saturating_sub(dropped_errors);
                    self.logs.drain(..excess);
                }
            }
        }

        let _ = ctx;
    }
}

fn resolve_dark(preference: &str, system_dark: bool) -> bool {
    match preference {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    }
}

fn scale_summary(status: &ScaleStatus) -> (String, bool) {
    if !status.enabled {
        ("Desactivada".to_owned(), false)
    } else if status.connected {
        (
            format!(
                "Conectada en {}, protocolo {}",
                status.port.as_deref().unwrap_or("?"),
                status.protocol
            ),
            false,
        )
    } else if let Some(error) = &status.last_error {
        (error.clone(), true)
    } else {
        (
            format!(
                "Conectando a {}…",
                status.port.as_deref().unwrap_or("un puerto sin definir")
            ),
            false,
        )
    }
}

/// `"TM-T20 (VID:04B8 PID:0E28)"` → `("04b8", "0e28")`. System printers have no IDs.
fn hid_ids(name: &str) -> Option<(String, String)> {
    let ids = name.strip_suffix(')')?.rsplit_once("(VID:")?.1;
    let (vendor, product) = ids.split_once(" PID:")?;
    let is_hex = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
    (is_hex(vendor) && is_hex(product))
        .then(|| (vendor.to_ascii_lowercase(), product.to_ascii_lowercase()))
}

/// ESC/POS: reset, centred title, left-aligned details, feed, partial cut. ASCII only, so
/// it prints the same whatever code page the printer is set to.
fn test_ticket(version: &str) -> Vec<u8> {
    let now = chrono::Local::now().format("%d/%m/%Y %H:%M:%S");
    let mut ticket = vec![0x1b, 0x40, 0x1b, 0x61, 0x01, 0x1b, 0x45, 0x01];
    ticket.extend_from_slice(b"Nubit Hardware Agent\n");
    ticket.extend_from_slice(&[0x1b, 0x45, 0x00]);
    ticket.extend_from_slice(b"Prueba de impresion\n\n");
    ticket.extend_from_slice(&[0x1b, 0x61, 0x00]);
    ticket.extend_from_slice(format!("Fecha:   {now}\n").as_bytes());
    ticket.extend_from_slice(format!("Version: {version}\n").as_bytes());
    ticket.extend_from_slice(b"--------------------------------\n");
    ticket.extend_from_slice(b"Si lees esto, la impresora\nesta bien configurada.\n\n\n\n\n");
    ticket.extend_from_slice(&[0x1d, 0x56, 0x42, 0x00]);
    ticket
}

/// `2026-12-05T09:39:29.016782-05:00  INFO nubit_hardware_agent::tray: message`.
/// Anything else (a panic, output of another program) is kept whole as an info line.
fn parse_log_line(raw: String) -> LogEntry {
    let parsed = (|| {
        let (stamp, rest) = raw.split_once(char::is_whitespace)?;
        let time = stamp.split_once('T')?.1.get(..8)?;
        let rest = rest.trim_start();
        let (label, rest) = rest.split_once(' ')?;
        let (level, label) = match label {
            "TRACE" => (Level::Debug, "TRACE"),
            "DEBUG" => (Level::Debug, "DEBUG"),
            "INFO" => (Level::Info, "INFO"),
            "WARN" => (Level::Warn, "WARN"),
            "ERROR" => (Level::Error, "ERROR"),
            _ => return None,
        };
        // Drop the module path; it is noise for the person reading the panel.
        let message = match rest.split_once(": ") {
            Some((target, message)) if !target.contains(' ') => message,
            _ => rest,
        };
        Some((time.to_owned(), level, label, message.to_owned()))
    })();

    match parsed {
        Some((time, level, label, message)) => LogEntry {
            time,
            level,
            label,
            message,
            raw,
        },
        None => LogEntry {
            time: String::new(),
            level: Level::Info,
            label: "",
            message: raw.clone(),
            raw,
        },
    }
}

fn entry_matches(entry: &LogEntry, filter: LevelFilter, query: &str) -> bool {
    let level_ok = match filter {
        LevelFilter::All => true,
        LevelFilter::Warnings => entry.level >= Level::Warn,
        LevelFilter::Errors => entry.level >= Level::Error,
    };
    level_ok && (query.is_empty() || entry.raw.to_lowercase().contains(query))
}

fn console_frame() -> Frame {
    Frame::new()
        .fill(ink::CONSOLE)
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
        .corner_radius(CornerRadius::same(R_MD))
        .inner_margin(Margin::symmetric(14, 10))
}

/// One log line: time, level and message in fixed columns, never wrapped (the console
/// scrolls sideways instead).
fn log_row(ui: &mut Ui, entry: &LogEntry) {
    const TIME_WIDTH: f32 = 72.0;
    const LEVEL_WIDTH: f32 = 52.0;

    let (level_color, message_color) = match entry.level {
        Level::Error => (ink::ERROR, Color32::from_rgb(0xff, 0xc2, 0xc8)),
        Level::Warn => (ink::WARN, ink::TEXT),
        _ => (ink::DIM, ink::TEXT),
    };
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let height = ui.text_style_height(&egui::TextStyle::Monospace);
    let message = ui
        .painter()
        .layout_no_wrap(entry.message.clone(), font.clone(), message_color);

    let width = (TIME_WIDTH + LEVEL_WIDTH + message.size().x).max(ui.available_width());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    if entry.level == Level::Error {
        painter.rect_filled(
            rect.expand2(egui::vec2(4.0, 1.0)),
            CornerRadius::same(3),
            Color32::from_rgba_unmultiplied(0xff, 0x6b, 0x7a, 18),
        );
    }
    let left = egui::Align2::LEFT_CENTER;
    painter.text(
        rect.left_center(),
        left,
        &entry.time,
        font.clone(),
        ink::FAINT,
    );
    painter.text(
        rect.left_center() + egui::vec2(TIME_WIDTH, 0.0),
        left,
        entry.label,
        font,
        level_color,
    );
    painter.galley(
        egui::pos2(
            rect.left() + TIME_WIDTH + LEVEL_WIDTH,
            rect.center().y - message.size().y / 2.0,
        ),
        message,
        message_color,
    );
}

/// A file path under a settings row, in monospace and selectable.
fn path_line(ui: &mut Ui, th: &Theme, path: &str) {
    Frame::new()
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 0,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(path).color(th.text_2).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
}

/// Text field for a value that may be left empty ("not set").
enum UpdateAction {
    Check,
    Install,
    /// Nothing to press while the updater is working.
    Busy,
}

/// The line under the installed version, and the button that goes with it.
fn update_summary(state: &UpdateState) -> (String, UpdateAction) {
    match state {
        UpdateState::Idle => ("Aún no se ha buscado.".into(), UpdateAction::Check),
        UpdateState::Checking => ("Buscando versiones nuevas…".into(), UpdateAction::Busy),
        UpdateState::UpToDate => ("Es la última versión.".into(), UpdateAction::Check),
        UpdateState::Available(v) => (
            format!("La versión {v} está disponible."),
            UpdateAction::Install,
        ),
        UpdateState::Downloading(v) => (format!("Descargando la versión {v}…"), UpdateAction::Busy),
        UpdateState::Ready(v) => (
            format!("La versión {v} está lista. Se instalará cuando el agente no esté en uso."),
            UpdateAction::Install,
        ),
        UpdateState::Restarting(v) => (
            format!("Versión {v} instalada. Reiniciando…"),
            UpdateAction::Busy,
        ),
        UpdateState::Manual(v) => (
            format!("La versión {v} está disponible, pero este equipo no puede instalarla solo. Vuelve a ejecutar el instalador."),
            UpdateAction::Check,
        ),
        UpdateState::Failed(message) => (message.clone(), UpdateAction::Check),
    }
}

/// The origins typed in the panel, separated by commas or spaces.
fn parse_origins(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn optional_text(ui: &mut Ui, value: &mut Option<String>, saved: &Option<String>, hint: &str) {
    let mut text = value.clone().unwrap_or_default();
    let response = widgets::text_field(ui, &mut text, 104.0, hint, true);
    if response.changed() {
        let text = text.trim().to_owned();
        *value = (!text.is_empty()).then_some(text);
    }
    if value != saved {
        widgets::mark_modified(ui, response.rect);
    }
}

fn number<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    saved: T,
    range: std::ops::RangeInclusive<T>,
) {
    let response = ui.add_sized(
        [124.0, 34.0],
        egui::DragValue::new(value).range(range).speed(0.0),
    );
    if value.to_f64() != saved.to_f64() {
        widgets::mark_modified(ui, response.rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agent_log_lines() {
        let entry = parse_log_line(
            "2026-12-05T09:39:29.016782-05:00  INFO nubit_hardware_agent::tray: Spawned new agent process"
                .to_owned(),
        );
        assert_eq!(entry.time, "09:39:29");
        assert!(entry.level == Level::Info);
        assert_eq!(entry.message, "Spawned new agent process");

        let entry = parse_log_line(
            "2026-12-05T14:39:33.818929Z ERROR nubit_hardware_agent: Print error: HID error: x"
                .to_owned(),
        );
        assert!(entry.level == Level::Error);
        assert_eq!(entry.message, "Print error: HID error: x");

        let entry = parse_log_line("thread 'main' panicked at src/x.rs".to_owned());
        assert_eq!(entry.time, "");
        assert_eq!(entry.message, "thread 'main' panicked at src/x.rs");
    }

    #[test]
    fn origins_field_accepts_commas_and_spaces() {
        assert_eq!(
            parse_origins(" https://a.example,http://localhost:5173  https://b.example, "),
            [
                "https://a.example",
                "http://localhost:5173",
                "https://b.example"
            ]
        );
        assert!(parse_origins(" , ").is_empty());
        // Typing a separator does not change the parsed list, so the field keeps it.
        assert_eq!(
            parse_origins("https://a.example,"),
            parse_origins("https://a.example")
        );
    }

    #[test]
    fn reads_usb_ids_from_printer_names() {
        assert_eq!(
            hid_ids("TM-T20III (VID:04B8 PID:0E28)"),
            Some(("04b8".to_owned(), "0e28".to_owned()))
        );
        assert_eq!(hid_ids("POS_D_BASIC_230"), None);
        assert_eq!(hid_ids("Odd (VID:XYZ1 PID:0000)"), None);
    }
}
