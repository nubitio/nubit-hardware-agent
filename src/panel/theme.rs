//! Colors, type and textures of the panel.
//!
//! Values follow the Nubit Labs design system: brand `#0a6cff`, accent `#00d2ff`, the
//! inverse surface `#0b1530`, Lexend, and 8 / 12 / 16 px radii. Dark is built on the
//! inverse surface; light uses the canvas tokens.

use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, TextureHandle};

pub const BRAND: Color32 = Color32::from_rgb(0x0a, 0x6c, 0xff);
pub const BRAND_HOVER: Color32 = Color32::from_rgb(0x00, 0x46, 0xc7);
pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0xd2, 0xff);
pub const INVERSE: Color32 = Color32::from_rgb(0x0b, 0x15, 0x30);
pub const WHITE: Color32 = Color32::WHITE;

/// Colors used on the always-dark surfaces (scale readout, log console), in both themes.
pub mod ink {
    use egui::Color32;

    pub const TEXT: Color32 = Color32::from_rgb(0xc9, 0xd2, 0xe8);
    pub const DIM: Color32 = Color32::from_rgb(0x7e, 0x8b, 0xad);
    pub const FAINT: Color32 = Color32::from_rgb(0x5c, 0x6a, 0x8f);
    pub const CONSOLE: Color32 = Color32::from_rgb(0x06, 0x0c, 0x1d);
    pub const WARN: Color32 = Color32::from_rgb(0xf6, 0xbd, 0x4b);
    pub const ERROR: Color32 = Color32::from_rgb(0xff, 0x8a, 0x96);
}

pub const R_SM: u8 = 8;
pub const R_MD: u8 = 12;
pub const R_LG: u8 = 16;

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub canvas: Color32,
    pub rail: Color32,
    pub surface: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_2: Color32,
    pub text_3: Color32,
    pub link: Color32,
    pub ok: Color32,
    pub danger: Color32,
    /// Background of the scale readout.
    pub readout: Color32,
    /// Tint of the icon of the selected navigation entry.
    pub nav_icon: Color32,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                canvas: Color32::from_rgb(0x07, 0x0e, 0x22),
                rail: INVERSE,
                surface: Color32::from_rgb(0x0f, 0x1b, 0x3c),
                field: Color32::from_rgb(0x0a, 0x14, 0x30),
                hover: Color32::from_rgb(0x17, 0x22, 0x40),
                active: Color32::from_rgb(0x0b, 0x26, 0x5c),
                border: Color32::from_rgb(0x1f, 0x29, 0x45),
                border_strong: Color32::from_rgb(0x36, 0x40, 0x5c),
                text: Color32::from_rgb(0xf1, 0xf4, 0xfb),
                text_2: Color32::from_rgb(0x9a, 0xa6, 0xc4),
                text_3: Color32::from_rgb(0x7e, 0x8b, 0xad),
                link: Color32::from_rgb(0x6f, 0xb1, 0xff),
                ok: Color32::from_rgb(0x34, 0xd6, 0xa2),
                danger: Color32::from_rgb(0xff, 0x6b, 0x7a),
                readout: Color32::from_rgb(0x0e, 0x1b, 0x3d),
                nav_icon: ACCENT,
            }
        } else {
            Self {
                dark,
                canvas: Color32::from_rgb(0xf8, 0xf9, 0xfb),
                rail: WHITE,
                surface: WHITE,
                field: WHITE,
                hover: Color32::from_rgb(0xf1, 0xf2, 0xf6),
                active: Color32::from_rgb(0xef, 0xf6, 0xff),
                border: Color32::from_rgb(0xe2, 0xe5, 0xeb),
                border_strong: Color32::from_rgb(0xce, 0xd3, 0xdc),
                text: Color32::from_rgb(0x0b, 0x1f, 0x4f),
                text_2: Color32::from_rgb(0x52, 0x5b, 0x6c),
                text_3: Color32::from_rgb(0x6b, 0x74, 0x86),
                link: BRAND_HOVER,
                ok: Color32::from_rgb(0x0c, 0x8f, 0x66),
                danger: Color32::from_rgb(0xc9, 0x28, 0x3a),
                readout: INVERSE,
                nav_icon: BRAND,
            }
        }
    }

    /// Applies the theme to egui's own widgets (text fields, combo boxes, scroll bars…).
    pub fn apply(&self, ctx: &egui::Context) {
        use egui::{CornerRadius, Stroke, TextStyle};

        let mut visuals = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let radius = CornerRadius::same(R_SM);

        // Without this egui follows the system theme and ignores the visuals set below
        // whenever the two differ.
        ctx.set_theme(if self.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });

        visuals.override_text_color = Some(self.text);
        visuals.panel_fill = self.canvas;
        visuals.window_fill = self.surface;
        visuals.window_stroke = Stroke::new(1.0, self.border_strong);
        visuals.window_corner_radius = CornerRadius::same(R_MD);
        visuals.menu_corner_radius = CornerRadius::same(R_SM);
        visuals.extreme_bg_color = self.field;
        visuals.text_edit_bg_color = Some(self.field);
        visuals.faint_bg_color = self.hover;
        visuals.hyperlink_color = self.link;
        visuals.selection.bg_fill = BRAND.gamma_multiply(if self.dark { 0.55 } else { 0.25 });
        visuals.selection.stroke = Stroke::new(1.0, BRAND);

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        widgets.noninteractive.corner_radius = radius;

        widgets.inactive.bg_fill = self.field;
        widgets.inactive.weak_bg_fill = self.field;
        widgets.inactive.bg_stroke = Stroke::new(1.0, self.border_strong);
        widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        widgets.inactive.corner_radius = radius;

        widgets.hovered.bg_fill = self.hover;
        widgets.hovered.weak_bg_fill = self.hover;
        widgets.hovered.bg_stroke = Stroke::new(1.0, self.text_3);
        widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        widgets.hovered.corner_radius = radius;
        widgets.hovered.expansion = 0.0;

        widgets.active.bg_fill = self.active;
        widgets.active.weak_bg_fill = self.active;
        widgets.active.bg_stroke = Stroke::new(1.0, BRAND);
        widgets.active.fg_stroke = Stroke::new(1.0, self.text);
        widgets.active.corner_radius = radius;
        widgets.active.expansion = 0.0;

        widgets.open.bg_fill = self.field;
        widgets.open.weak_bg_fill = self.field;
        widgets.open.bg_stroke = Stroke::new(1.0, BRAND);
        widgets.open.fg_stroke = Stroke::new(1.0, self.text);
        widgets.open.corner_radius = radius;

        ctx.set_visuals(visuals);
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(12.0, 7.0);
            style.spacing.interact_size = egui::vec2(40.0, 34.0);
            style.spacing.combo_height = 320.0;
            style.spacing.scroll.bar_width = 8.0;
            style.text_styles = [
                (
                    TextStyle::Small,
                    FontId::new(12.0, FontFamily::Proportional),
                ),
                (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
                (TextStyle::Button, FontId::new(14.0, medium())),
                (TextStyle::Heading, FontId::new(24.0, semibold())),
                (
                    TextStyle::Monospace,
                    FontId::new(12.5, FontFamily::Monospace),
                ),
            ]
            .into();
        });
    }
}

pub fn light() -> FontFamily {
    FontFamily::Name("lexend-light".into())
}

pub fn medium() -> FontFamily {
    FontFamily::Name("lexend-medium".into())
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("lexend-semibold".into())
}

/// Lexend for text (egui's own fonts stay as fallback and for monospace).
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let faces: [(&str, &'static [u8], FontFamily); 4] = [
        (
            "lexend-regular",
            include_bytes!("../../assets/fonts/Lexend-Regular.ttf"),
            FontFamily::Proportional,
        ),
        (
            "lexend-light",
            include_bytes!("../../assets/fonts/Lexend-Light.ttf"),
            light(),
        ),
        (
            "lexend-medium",
            include_bytes!("../../assets/fonts/Lexend-Medium.ttf"),
            medium(),
        ),
        (
            "lexend-semibold",
            include_bytes!("../../assets/fonts/Lexend-SemiBold.ttf"),
            semibold(),
        ),
    ];

    for (name, bytes, family) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        let mut chain = vec![name.to_owned()];
        chain.extend(fallback.iter().cloned());
        fonts.families.insert(family, chain);
    }

    ctx.set_fonts(fonts);
}

/// Images drawn by the panel. Icons are white and tinted where they are used.
pub struct Textures {
    pub isotipo: TextureHandle,
    pub logo: TextureHandle,
    pub logo_negative: TextureHandle,
    pub home: TextureHandle,
    pub printer: TextureHandle,
    pub scale: TextureHandle,
    pub logs: TextureHandle,
    pub agent: TextureHandle,
    pub refresh: TextureHandle,
    pub folder: TextureHandle,
    pub copy: TextureHandle,
    pub sun: TextureHandle,
    pub moon: TextureHandle,
    pub power: TextureHandle,
}

macro_rules! texture {
    ($ctx:expr_2021, $path:literal) => {
        load_png($ctx, $path, include_bytes!(concat!("../../assets/", $path)))
    };
}

impl Textures {
    pub fn load(ctx: &egui::Context) -> Self {
        Self {
            isotipo: texture!(ctx, "brand/isotipo.png"),
            logo: texture!(ctx, "brand/logo.png"),
            logo_negative: texture!(ctx, "brand/logo-negativo.png"),
            home: texture!(ctx, "icons/home.png"),
            printer: texture!(ctx, "icons/printer.png"),
            scale: texture!(ctx, "icons/scale.png"),
            logs: texture!(ctx, "icons/logs.png"),
            agent: texture!(ctx, "icons/agent.png"),
            refresh: texture!(ctx, "icons/refresh.png"),
            folder: texture!(ctx, "icons/folder.png"),
            copy: texture!(ctx, "icons/copy.png"),
            sun: texture!(ctx, "icons/sun.png"),
            moon: texture!(ctx, "icons/moon.png"),
            power: texture!(ctx, "icons/power.png"),
        }
    }
}

/// The embedded PNGs are part of the build, so a decode failure is a packaging bug.
fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("embedded PNG decodes")
        .to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR)
}

/// The application icon as raw RGBA, for the window.
pub fn app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let image = image::load_from_memory_with_format(
        include_bytes!("../../assets/brand/app-icon.png"),
        image::ImageFormat::Png,
    )
    .expect("embedded PNG decodes")
    .to_rgba8();
    let (width, height) = image.dimensions();
    (image.into_raw(), width, height)
}
