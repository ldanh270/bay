//! Shared palette and widget styles for the desktop window.

use eframe::egui::{self, Button, Color32, Frame, Label, RichText, Stroke, TextEdit, Ui, vec2};

pub(super) const PAPER: Color32 = Color32::from_rgb(241, 243, 237);
pub(super) const WHITE: Color32 = Color32::from_rgb(253, 254, 251);
pub(super) const INK: Color32 = Color32::from_rgb(28, 44, 38);
pub(super) const MUTED: Color32 = Color32::from_rgb(79, 99, 89);
pub(super) const LINE: Color32 = Color32::from_rgb(213, 222, 212);
pub(super) const MINT: Color32 = Color32::from_rgb(218, 237, 210);
pub(super) const GREEN: Color32 = Color32::from_rgb(31, 94, 62);
pub(super) const DANGER: Color32 = Color32::from_rgb(146, 45, 37);
pub(super) const SIDE_TEXT: Color32 = Color32::from_rgb(230, 239, 224);
pub(super) const SIDE_MUTED: Color32 = Color32::from_rgb(179, 198, 184);
const STRIPE: Color32 = Color32::from_rgb(247, 249, 244);

pub(super) fn style(ctx: &egui::Context) {
    let mut style = egui::Style::default();
    style.spacing.item_spacing = vec2(10.0, 10.0);
    style.spacing.button_padding = vec2(12.0, 7.0);
    for key in [egui::TextStyle::Body, egui::TextStyle::Button] {
        if let Some(font) = style.text_styles.get_mut(&key) {
            font.size = 14.0;
        }
    }
    style.visuals = egui::Visuals::light();
    style.visuals.widgets.noninteractive.fg_stroke.color = INK;
    style.visuals.widgets.inactive.bg_fill = WHITE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    style.visuals.widgets.inactive.fg_stroke.color = INK;
    style.visuals.widgets.hovered.bg_fill = MINT;
    style.visuals.widgets.hovered.fg_stroke.color = INK;
    style.visuals.widgets.active.bg_fill = MINT;
    style.visuals.widgets.active.fg_stroke.color = INK;
    style.visuals.selection = egui::style::Selection {
        bg_fill: MINT,
        stroke: Stroke::new(1.0, GREEN),
    };
    style.visuals.faint_bg_color = STRIPE;
    ctx.set_global_style(style);
}

pub(super) fn card() -> Frame {
    Frame::new()
        .fill(WHITE)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(10)
        .inner_margin(16)
}

pub(super) fn status(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (indicator, _) = ui.allocate_exact_size(vec2(8.0, 12.0), egui::Sense::hover());
        ui.painter().circle_filled(indicator.center(), 3.4, color);
        ui.colored_label(color, text);
    });
}

pub(super) fn primary_button(ui: &mut Ui, enabled: bool, text: &str) -> egui::Response {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(text).strong().color(WHITE))
            .fill(GREEN)
            .stroke(Stroke::NONE),
    )
}

/// A clipped single-line label whose full value stays available on hover.
pub(super) fn cell(ui: &mut Ui, text: &str) {
    ui.add(Label::new(text).truncate()).on_hover_text(text);
}

/// Copies an exact identifier independently of the available label width.
pub(super) fn copy_button(ui: &mut Ui, label: &str, value: &str) {
    if ui.small_button(label).on_hover_text(value).clicked() {
        ui.ctx().copy_text(value.to_owned());
    }
}

/// A read-only identifier that can be focused, selected and copied with the keyboard.
pub(super) fn identifier(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new(label).color(MUTED));
        copy_button(ui, "Copy", value);
        let mut value = value;
        ui.add(
            TextEdit::singleline(&mut value)
                .font(egui::TextStyle::Monospace)
                .desired_width(ui.available_width())
                .clip_text(true),
        )
        .labelled_by(label.id)
        .on_hover_text(value);
    });
}

/// Keeps labels attached to their inputs for keyboard and screen-reader users.
pub(super) fn field(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    placeholder: &str,
) -> egui::Response {
    let label = ui.label(RichText::new(label).strong());
    ui.add(
        TextEdit::singleline(value)
            .desired_width(ui.available_width().min(440.0))
            .hint_text(placeholder),
    )
    .labelled_by(label.id)
}
