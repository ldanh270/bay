use eframe::egui::{self, Button, Color32, Frame, RichText, Stroke, TextEdit, Ui, vec2};

pub(super) const PAPER: Color32 = Color32::from_rgb(244, 243, 236);
pub(super) const WHITE: Color32 = Color32::from_rgb(255, 254, 249);
pub(super) const INK: Color32 = Color32::from_rgb(25, 43, 39);
pub(super) const MUTED: Color32 = Color32::from_rgb(82, 103, 96);
pub(super) const LINE: Color32 = Color32::from_rgb(220, 226, 213);
pub(super) const MINT: Color32 = Color32::from_rgb(219, 238, 192);
pub(super) const GREEN: Color32 = Color32::from_rgb(37, 111, 73);
pub(super) const DANGER: Color32 = Color32::from_rgb(145, 48, 38);
pub(super) const SIDE_TEXT: Color32 = Color32::from_rgb(231, 239, 224);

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
    style.visuals.override_text_color = Some(INK);
    style.visuals.widgets.inactive.bg_fill = WHITE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    style.visuals.widgets.hovered.bg_fill = MINT;
    style.visuals.selection.bg_fill = MINT;
    ctx.set_global_style(style);
}

pub(super) fn card() -> Frame {
    Frame::new()
        .fill(WHITE)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(8)
        .inner_margin(15)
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
        Button::new(RichText::new(text).strong())
            .fill(MINT)
            .stroke(Stroke::NONE),
    )
}

pub(super) fn field(ui: &mut Ui, label: &str, value: &mut String, placeholder: &str) {
    let label = ui.label(RichText::new(label).strong());
    ui.add(
        TextEdit::singleline(value)
            .desired_width(380.0)
            .hint_text(placeholder),
    )
    .labelled_by(label.id);
}
