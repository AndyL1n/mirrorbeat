//! 版面：左邊素材、右邊屬性、下面時間軸，中間剩下的都給預覽。拖過就記住，下次開啟還是一樣。

use super::App;
use crate::theme;
use eframe::egui::{self, vec2, CursorIcon, Rect, Response, Role, Sense, Stroke, Ui, WidgetInfo};

/// 各區最窄的寬度，以及一定要留給中間預覽的大小。
const MATERIALS: f32 = 210.0;
const INSPECTOR: f32 = 260.0;
const TIMELINE: f32 = 190.0;
const VIEWER: egui::Vec2 = vec2(280.0, 170.0);
const GRIP: f32 = 10.0;

/// 兩塊區域之間的拉桿。name 是給報讀軟體唸的名稱。
pub(super) fn grip(ui: &Ui, area: Rect, name: &str) -> Response {
    let response = ui.interact(area, ui.scope_id().with(name), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, name));
    let upright = area.height() > area.width();
    let active = response.hovered() || response.dragged();
    if active {
        ui.set_cursor_icon(if upright { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
    }
    let half = if upright { vec2(0.0, 18.0) } else { vec2(26.0, 0.0) };
    let color = if active { theme::YELLOW } else { theme::LINE.gamma_multiply(1.6) };
    ui.painter().line_segment([area.center() - half, area.center() + half], Stroke::new(3.0, color));
    response
}

/// 上緣的一條細線：方向鍵與刪除鍵現在給這一區。
fn mark_active(ui: &Ui, area: Rect) {
    ui.painter().hline(area.x_range(), area.top() + 1.0, Stroke::new(2.0, theme::YELLOW.gamma_multiply(0.7)));
}

/// 收起或展開兩側面板的小按鈕。回傳有沒有按下。
pub(super) fn fold(ui: &mut Ui, arrow: &str, name: &str, key: &str) -> bool {
    ui.button(arrow).accessible_name(name).on_hover_text(format!("{name}（{key}）")).clicked()
}

impl App {
    pub(super) fn toggle_library(&mut self) {
        self.settings.library_open = !self.settings.library_open;
        self.save_settings();
    }

    pub(super) fn toggle_inspector(&mut self) {
        self.settings.inspector_open = !self.settings.inspector_open;
        self.save_settings();
    }

    pub(super) fn close_library_button(&mut self, ui: &mut Ui) {
        if fold(ui, "«", "收起素材面板", "Ctrl+B") {
            self.toggle_library();
        }
    }

    /// 左邊的素材；收起來時留一條細欄放展開鈕。
    pub(super) fn left_side(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        if !self.settings.library_open {
            self.forget_list_area();
            egui::Panel::left("rail").resizable(false).exact_size(36.0).show(ui, |ui| {
                ui.add_space(2.0);
                if fold(ui, "»", "展開素材面板", "Ctrl+B") {
                    self.toggle_library();
                }
            });
            return;
        }
        // 視窗縮小時只是暫時變窄，記住的寬度不變，放大就會恢復。
        let others = VIEWER.x + if self.settings.inspector_open { INSPECTOR } else { 0.0 };
        let widest = (ui.available_width() - others).max(MATERIALS);
        let width = self.settings.library_width.clamp(MATERIALS, widest);
        let panel = egui::Panel::left("library").resizable(false).exact_size(width);
        let area = panel.show(ui, |ui| self.side_panel(ui, frame)).response.rect;
        if self.is_list_active() {
            mark_active(ui, area);
        }
        let edge = Rect::from_center_size(area.right_center(), vec2(GRIP, area.height()));
        let grip = grip(ui, edge, "素材面板的寬度").on_hover_text("左右拖曳可調整素材面板的寬度");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.settings.library_width = (pointer.x - area.left()).clamp(MATERIALS, widest);
        }
        if grip.drag_stopped() {
            self.save_settings();
        }
    }

    /// 右邊的屬性：選取的片段與整支影片的設定。
    pub(super) fn right_side(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        if !self.settings.inspector_open {
            egui::Panel::right("inspector-rail").resizable(false).exact_size(36.0).show(ui, |ui| {
                ui.add_space(2.0);
                if fold(ui, "«", "展開屬性面板", "Ctrl+I") {
                    self.toggle_inspector();
                }
            });
            return;
        }
        let widest = (ui.available_width() - VIEWER.x).max(INSPECTOR);
        let width = self.settings.inspector_width.clamp(INSPECTOR, widest);
        let panel = egui::Panel::right("inspector").resizable(false).exact_size(width);
        let area = panel.show(ui, |ui| self.inspector(ui, frame)).response.rect;
        let edge = Rect::from_center_size(area.left_center(), vec2(GRIP, area.height()));
        let grip = grip(ui, edge, "屬性面板的寬度").on_hover_text("左右拖曳可調整屬性面板的寬度");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.settings.inspector_width = (area.right() - pointer.x).clamp(INSPECTOR, widest);
        }
        if grip.drag_stopped() {
            self.save_settings();
        }
    }

    /// 下面的時間軸，橫跨整個視窗。
    pub(super) fn bottom_side(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let highest = (ui.available_height() - VIEWER.y).max(TIMELINE);
        let height = self.settings.timeline_height.clamp(TIMELINE, highest);
        let style = egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 4 });
        let panel = egui::Panel::bottom("timeline").resizable(false).exact_size(height).frame(style);
        let area = panel.show(ui, |ui| self.timeline_panel(ui, frame)).response.rect;
        if !self.is_list_active() {
            mark_active(ui, area);
        }
        let edge = Rect::from_center_size(area.center_top(), vec2(area.width(), GRIP));
        let grip = grip(ui, edge, "時間軸的高度").on_hover_text("上下拖曳可調整時間軸與預覽的高度");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.settings.timeline_height = (area.bottom() - pointer.y).clamp(TIMELINE, highest);
        }
        if grip.drag_stopped() {
            self.save_settings();
        }
    }
}

#[cfg(test)]
impl App {
    pub fn settings(&self) -> &crate::settings::Settings {
        &self.settings
    }
}
