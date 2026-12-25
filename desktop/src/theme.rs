//! 介面的顏色與樣式。一律是深色：看照片和影片時，周圍暗一點才看得準。

use eframe::egui::{
    style::ScrollStyle, vec2, Button, Color32, Context, CornerRadius, Margin, RichText, Shadow, Stroke, Theme, Visuals,
};

const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// 預覽與時間軸的底。
pub const BASE: Color32 = rgb(0x0F1012);
/// 面板。
pub const PANEL: Color32 = rgb(0x17181B);
/// 按鈕、輸入框與軌道。
pub const RAISED: Color32 = rgb(0x24262B);
pub const HOVER: Color32 = rgb(0x31343B);
pub const LINE: Color32 = rgb(0x2C2E34);
pub const TEXT: Color32 = rgb(0xE8E9EB);
pub const WEAK: Color32 = rgb(0x9A9DA3);
/// 最重要的動作。
pub const CORAL: Color32 = rgb(0xFF5350);
/// 選取的片段。
pub const YELLOW: Color32 = rgb(0xF6C945);
pub const WARN: Color32 = rgb(0xFFB547);
/// 各種軌道的片段。
pub const SHOT: Color32 = rgb(0x2B4F8C);
pub const COVER: Color32 = rgb(0x5B4BA3);
pub const TITLE: Color32 = rgb(0xA8652A);
pub const MUSIC: Color32 = rgb(0x1D3A4A);
/// 波形。
pub const WAVE: Color32 = rgb(0x38A3FF);

pub fn apply(context: &Context) {
    context.set_theme(Theme::Dark);
    context.all_styles_mut(|style| {
        // 捲軸一直看得到，才知道下面還有東西，也不會蓋住內容。
        style.spacing.scroll = ScrollStyle::thin();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(9.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        style.spacing.menu_margin = Margin::same(6);
        style.visuals = visuals();
    });
}

fn visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = rgb(0x1D1F23);
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(8);
    let shadow = |offset, blur| Shadow { offset: [0, offset], blur, spread: 0, color: Color32::from_black_alpha(120) };
    (visuals.window_shadow, visuals.popup_shadow) = (shadow(10, 28), shadow(4, 14));
    visuals.extreme_bg_color = BASE;
    visuals.faint_bg_color = rgb(0x1D1F23);
    visuals.weak_text_color = Some(WEAK);
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = rgb(0xFF6B68);
    visuals.hyperlink_color = rgb(0x6DB9FF);
    visuals.selection.bg_fill = rgb(0x2F5FA8);
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (widget, fill, text) in [
        (&mut widgets.inactive, RAISED, TEXT),
        (&mut widgets.hovered, HOVER, Color32::WHITE),
        (&mut widgets.active, rgb(0x3A3E46), Color32::WHITE),
        (&mut widgets.open, HOVER, Color32::WHITE),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.2, text);
        widget.corner_radius = CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    // 勾選框和按鈕的底色一樣時看不出哪裡可以勾。
    widgets.inactive.bg_fill = rgb(0x3A3D44);
    visuals
}

/// 最重要的動作，例如輸出影片。
pub fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(CORAL)
}
