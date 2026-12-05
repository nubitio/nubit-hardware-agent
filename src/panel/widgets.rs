//! The panel's own widgets: navigation entries, settings rows, switch, segmented control,
//! buttons. egui's stock widgets are used for text fields and combo boxes.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Response,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};

use super::theme::{self, Theme, BRAND, BRAND_HOVER, R_MD, R_SM, WHITE};

pub fn icon(texture: &TextureHandle, size: f32, tint: Color32) -> egui::Image<'static> {
    egui::Image::new((texture.id(), Vec2::splat(size))).tint(tint)
}

/// A full-color image (logo) drawn at exactly `size`.
pub fn picture(texture: &TextureHandle, size: Vec2) -> egui::Image<'static> {
    egui::Image::new((texture.id(), size))
}

/// An entry of the left navigation. `badge` shows a count on the right.
pub fn nav_item(
    ui: &mut Ui,
    th: &Theme,
    texture: &TextureHandle,
    label: &str,
    selected: bool,
    badge: Option<usize>,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    let painter = ui.painter();

    if selected {
        painter.rect_filled(rect, CornerRadius::same(R_SM), th.active);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(R_SM), th.hover);
    }

    let icon_rect = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(19.0, 0.0),
        Vec2::splat(18.0),
    );
    let icon_tint = if selected { th.nav_icon } else { th.text_2 };
    icon(texture, 18.0, icon_tint).paint_at(ui, icon_rect);

    let (color, family) = if selected {
        (th.text, theme::medium())
    } else if response.hovered() {
        (th.text, FontFamily::Proportional)
    } else {
        (th.text_2, FontFamily::Proportional)
    };
    ui.painter().text(
        rect.left_center() + egui::vec2(40.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::new(14.0, family),
        color,
    );

    if let Some(count) = badge.filter(|count| *count > 0) {
        let text = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let galley = ui
            .painter()
            .layout_no_wrap(text, FontId::new(11.0, theme::semibold()), WHITE);
        let size = Vec2::new((galley.size().x + 12.0).max(20.0), 20.0);
        let pill = egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(10.0 + size.x / 2.0, 0.0),
            size,
        );
        ui.painter()
            .rect_filled(pill, CornerRadius::same(10), th.danger);
        ui.painter()
            .galley(pill.center() - galley.size() / 2.0, galley, WHITE);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq)]
pub enum ButtonKind {
    Primary,
    /// Bordered, on a surface.
    Ghost,
}

pub fn button(
    ui: &mut Ui,
    th: &Theme,
    kind: ButtonKind,
    texture: Option<&TextureHandle>,
    label: &str,
) -> Response {
    button_enabled(ui, th, kind, texture, label, true)
}

pub fn button_enabled(
    ui: &mut Ui,
    th: &Theme,
    kind: ButtonKind,
    texture: Option<&TextureHandle>,
    label: &str,
    enabled: bool,
) -> Response {
    let (text_color, fill, stroke) = match kind {
        ButtonKind::Primary => (WHITE, BRAND, Stroke::NONE),
        ButtonKind::Ghost => (
            th.text,
            Color32::TRANSPARENT,
            Stroke::new(1.0, th.border_strong),
        ),
    };

    let text = RichText::new(label)
        .color(text_color)
        .font(FontId::new(13.5, theme::medium()));
    let widget = match texture {
        Some(texture) => egui::Button::image_and_text(icon(texture, 16.0, text_color), text),
        None => egui::Button::new(text),
    }
    .fill(fill)
    .stroke(stroke)
    .corner_radius(CornerRadius::same(R_SM))
    .min_size(Vec2::new(0.0, 32.0));

    // Scoped so the hover colors of this button do not leak into the widgets after it.
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        let hover_fill = match kind {
            ButtonKind::Primary => BRAND_HOVER,
            ButtonKind::Ghost => th.hover,
        };
        visuals.widgets.hovered.weak_bg_fill = hover_fill;
        visuals.widgets.hovered.bg_fill = hover_fill;
        visuals.widgets.active.weak_bg_fill = hover_fill;
        visuals.widgets.active.bg_fill = hover_fill;
        if kind == ButtonKind::Primary {
            visuals.widgets.hovered.bg_stroke = Stroke::NONE;
            visuals.widgets.active.bg_stroke = Stroke::NONE;
        }
        ui.add_enabled(enabled, widget)
    })
    .inner
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A square button that shows only an icon. `hint` is its tooltip and accessible name.
pub fn icon_button(ui: &mut Ui, th: &Theme, texture: &TextureHandle, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(R_SM), th.hover);
    }
    let tint = if response.hovered() {
        th.text
    } else {
        th.text_2
    };
    icon(texture, 18.0, tint).paint_at(
        ui,
        egui::Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
}

/// On/off switch. Returns true when the value changed.
pub fn switch(ui: &mut Ui, th: &Theme, on: &mut bool) -> bool {
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(44.0, 26.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let track = if *on { BRAND } else { th.border_strong };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(13), track);
    let x = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), how_on);
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), 10.0, WHITE);

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .changed()
}

/// One-of-many choice shown as adjoining buttons. Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    th: &Theme,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    let font = |selected: bool| {
        let family = if selected {
            theme::medium()
        } else {
            FontFamily::Proportional
        };
        FontId::new(13.0, family)
    };
    let widths: Vec<f32> = options
        .iter()
        .map(|(option, label)| {
            let galley =
                ui.painter()
                    .layout_no_wrap((*label).to_owned(), font(*value == *option), WHITE);
            galley.size().x + 26.0
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 2.0 * (options.len().saturating_sub(1)) as f32 + 8.0;

    let (outer, _) = ui.allocate_exact_size(Vec2::new(total, 34.0), Sense::hover());
    ui.painter()
        .rect_filled(outer, CornerRadius::same(10), th.field);
    ui.painter().rect_stroke(
        outer,
        CornerRadius::same(10),
        Stroke::new(1.0, th.border_strong),
        StrokeKind::Inside,
    );

    // Laid out by hand, left to right, whatever direction the surrounding row flows in.
    let mut x = outer.left() + 4.0;
    for ((option, label), width) in options.iter().zip(widths) {
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, outer.top() + 4.0),
            Vec2::new(width, outer.height() - 8.0),
        );
        x += width + 2.0;
        let selected = *value == *option;
        let response = ui.interact(rect, ui.id().with(("segment", *label)), Sense::click());
        let color = if selected { WHITE } else { th.text_2 };
        if selected {
            ui.painter().rect_filled(rect, CornerRadius::same(7), BRAND);
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(7), th.hover);
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            font(selected),
            color,
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !selected
        {
            *value = *option;
            changed = true;
        }
    }
    changed
}

/// Small heading above a group of settings.
pub fn group_title(ui: &mut Ui, th: &Theme, text: &str) {
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(2.0);
        ui.label(
            RichText::new(text)
                .color(th.text_2)
                .font(FontId::new(13.0, theme::medium())),
        );
    });
    ui.add_space(2.0);
}

/// A bordered surface holding settings rows.
pub fn group(ui: &mut Ui, th: &Theme, add_rows: impl FnOnce(&mut Rows<'_>, &mut Ui)) {
    Frame::new()
        .fill(th.surface)
        .stroke(Stroke::new(1.0, th.border))
        .corner_radius(CornerRadius::same(R_MD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut rows = Rows { th, count: 0 };
            add_rows(&mut rows, ui);
        });
}

pub struct Rows<'a> {
    th: &'a Theme,
    count: usize,
}

impl Rows<'_> {
    /// A setting: its name and a line of help on the left, the control on the right.
    pub fn row(&mut self, ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
        let color = self.th.text_2;
        self.row_with(ui, title, hint, color, control);
    }

    /// Like [`Self::row`], with the second line in `hint_color` (e.g. an error state).
    pub fn row_with(
        &mut self,
        ui: &mut Ui,
        title: &str,
        hint: &str,
        hint_color: Color32,
        control: impl FnOnce(&mut Ui),
    ) {
        let th = self.th;
        self.separator(ui);
        Frame::new()
            .inner_margin(Margin::symmetric(16, 11))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.set_min_height(36.0);
                    let label_width = (ui.available_width() * 0.56).clamp(200.0, 440.0);
                    let title = RichText::new(title)
                        .color(th.text)
                        .font(FontId::new(14.0, theme::medium()));
                    ui.allocate_ui_with_layout(
                        Vec2::new(label_width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(label_width);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if hint.is_empty() {
                                // A lone title sits on the control's centre line.
                                ui.add_space(8.0);
                            }
                            ui.label(title);
                            if !hint.is_empty() {
                                ui.label(RichText::new(hint).color(hint_color).size(13.0));
                            }
                        },
                    );
                    // A fixed-height slot: framed controls would otherwise stretch to
                    // whatever height the page has left.
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 36.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            control(ui);
                        },
                    );
                });
            });
    }

    fn separator(&mut self, ui: &mut Ui) {
        if self.count > 0 {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().hline(
                rect.x_range(),
                rect.center().y,
                Stroke::new(1.0, self.th.border),
            );
        }
        self.count += 1;
    }
}

/// A small rounded label, used for the port and protocol on the readout.
pub fn chip(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(Color32::from_white_alpha(18))
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(26)))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(theme::ink::TEXT).size(12.0));
        });
}

/// A text field styled like the rest of the form.
pub fn text_field(ui: &mut Ui, value: &mut String, width: f32, hint: &str, mono: bool) -> Response {
    let mut edit = egui::TextEdit::singleline(value)
        .desired_width(width)
        .hint_text(hint)
        .margin(Margin::symmetric(10, 8));
    if mono {
        edit = edit.font(egui::TextStyle::Monospace);
    }
    ui.add(edit)
}

/// Outline in the brand color around `rect`, for a field whose value differs from the saved one.
pub fn mark_modified(ui: &Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(R_SM),
        Stroke::new(1.0, BRAND),
        StrokeKind::Outside,
    );
}
