//! The panel window: a native egui interface to see logs and change settings.
//!
//! It lives inside the tray's winit event loop. The window, the GPU device and every
//! texture exist only while the panel is open; closing it leaves the agent running in the
//! tray with none of that allocated.

mod app;
mod theme;
mod widgets;

use std::{
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, Instant},
};

use egui::ViewportId;
use egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew, wgpu};
use winit::{
    event::WindowEvent,
    event_loop::ActiveEventLoop,
    window::{Window, WindowId},
};

pub(crate) use app::{PanelAction, Section};

use crate::{AppState, paths::APP_DISPLAY_NAME};

pub(crate) struct Panel {
    window: Arc<Window>,
    ctx: egui::Context,
    input: egui_winit::State,
    painter: egui_wgpu::winit::Painter,
    app: app::PanelApp,
    /// When the next frame is due if nothing else happens first.
    next_repaint: Option<Instant>,
    /// Theme last given to the window frame (title bar), kept in step with the panel's.
    frame_theme: Option<winit::window::Theme>,
}

/// What the tray application must do after the panel handled an event.
#[derive(Default)]
pub(crate) struct Outcome {
    pub actions: Vec<PanelAction>,
    pub close: bool,
}

impl Panel {
    /// `wake` is called (from any thread) when the panel needs a frame at the given time.
    pub(crate) fn open(
        event_loop: &ActiveEventLoop,
        state: AppState,
        section: Section,
        wake: impl Fn(Instant) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        use winit::dpi::LogicalSize;

        let mut attributes = Window::default_attributes()
            .with_title(APP_DISPLAY_NAME)
            .with_inner_size(LogicalSize::new(1120.0, 740.0))
            .with_min_inner_size(LogicalSize::new(880.0, 560.0));
        let (rgba, width, height) = theme::app_icon_rgba();
        if let Ok(icon) = winit::window::Icon::from_rgba(rgba, width, height) {
            attributes = attributes.with_window_icon(Some(icon));
        }

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|err| err.to_string())?,
        );

        let ctx = egui::Context::default();
        ctx.set_request_repaint_callback(move |info| wake(Instant::now() + info.delay));

        // An agent that sits in the tray all day should not wake the discrete GPU.
        let mut setup = WgpuSetupCreateNew::from_display_handle(event_loop.owned_display_handle());
        setup.power_preference = wgpu::PowerPreference::LowPower;
        let config = WgpuConfiguration {
            wgpu_setup: WgpuSetup::CreateNew(setup),
            ..Default::default()
        };
        let mut painter = pollster::block_on(egui_wgpu::winit::Painter::new(
            ctx.clone(),
            config,
            false,
            egui_wgpu::RendererOptions::default(),
        ));
        pollster::block_on(painter.set_window(ViewportId::ROOT, Some(Arc::clone(&window))))
            .map_err(|err| format!("no graphics device for the panel: {err}"))?;

        let input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            painter.max_texture_side(),
        );

        let system_dark = window.theme() != Some(winit::window::Theme::Light);
        let app = app::PanelApp::new(&ctx, state, section, system_dark);

        let mut panel = Self {
            window,
            ctx,
            input,
            painter,
            app,
            next_repaint: None,
            frame_theme: None,
        };
        panel.sync_frame_theme();
        panel.focus();
        // Asked both ways: a redraw request made before the window is on screen can be dropped.
        panel.window.request_redraw();
        panel.schedule(Instant::now() + Duration::from_millis(50));
        Ok(panel)
    }

    pub(crate) fn id(&self) -> WindowId {
        self.window.id()
    }

    pub(crate) fn focus(&self) {
        self.window.set_minimized(false);
        self.window.focus_window();
    }

    pub(crate) fn show_section(&mut self, section: Section) {
        self.app.show_section(section);
        self.window.request_redraw();
    }

    /// The stored configuration changed outside the panel.
    pub(crate) fn config_changed(&mut self) {
        self.app.config_changed(&self.ctx);
        self.window.request_redraw();
    }

    pub(crate) fn on_window_event(&mut self, event: WindowEvent) -> Outcome {
        let response = self.input.on_window_event(&self.window, &event);
        if response.repaint {
            self.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                return Outcome {
                    close: true,
                    ..Default::default()
                };
            }
            WindowEvent::Resized(size) => {
                if let (Some(width), Some(height)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    self.painter
                        .on_window_resized(ViewportId::ROOT, width, height);
                }
            }
            WindowEvent::ThemeChanged(theme) => {
                self.app
                    .system_theme_changed(&self.ctx, theme != winit::window::Theme::Light);
            }
            WindowEvent::Occluded(false) => self.window.request_redraw(),
            WindowEvent::RedrawRequested => return self.paint(),
            _ => {}
        }
        Outcome::default()
    }

    fn paint(&mut self) -> Outcome {
        self.next_repaint = None;

        let raw_input = self.input.take_egui_input(&self.window);
        let app = &mut self.app;
        let output = self.ctx.run_ui(raw_input, |ui| app.ui(ui));

        self.input
            .handle_platform_output(&self.window, output.platform_output);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        self.painter.paint_and_update_textures(
            ViewportId::ROOT,
            output.pixels_per_point,
            [0.0, 0.0, 0.0, 1.0],
            &primitives,
            &output.textures_delta,
            Vec::new(),
            &self.window,
        );

        self.sync_frame_theme();
        Outcome {
            actions: self.app.take_actions(),
            close: false,
        }
    }

    fn sync_frame_theme(&mut self) {
        let wanted = self.app.window_theme();
        if wanted != self.frame_theme {
            self.frame_theme = wanted;
            self.window.set_theme(wanted);
        }
    }

    /// Records that a frame is wanted at `when` (egui asked for it, possibly from a worker thread).
    pub(crate) fn schedule(&mut self, when: Instant) {
        self.next_repaint = Some(self.next_repaint.map_or(when, |current| current.min(when)));
    }

    /// Called when the event loop is about to sleep: paints if a frame is due, and returns
    /// when it wants to be woken next.
    pub(crate) fn before_sleep(&mut self) -> Option<Instant> {
        let due = self.next_repaint?;
        if due <= Instant::now() + Duration::from_millis(1) {
            self.next_repaint = None;
            self.window.request_redraw();
            None
        } else {
            Some(due)
        }
    }
}
