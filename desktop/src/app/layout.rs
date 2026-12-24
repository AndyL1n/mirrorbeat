//! 版面：左側素材庫與雙預覽的大小。拖過就記住，下次開啟還是一樣。

use super::{App, CYAN};
use eframe::egui::{
    self, pos2, vec2, CursorIcon, Rect, Response, Role, Sense, Stroke, Ui, UiBuilder, WidgetInfo,
};

/// 素材庫最窄的寬度，以及一定要留給右邊的寬度。
const LIBRARY: f32 = 210.0;
const REST: f32 = 460.0;
/// 預覽最低的高度，以及一定要留給設定區的高度。
const PREVIEW: f32 = 180.0;
const PAGE: f32 = 110.0;
const GRIP: f32 = 14.0;

/// 兩塊區域之間的拉桿。name 是給報讀軟體唸的名稱。
pub(super) fn grip(ui: &Ui, area: Rect, name: &str) -> Response {
    let response = ui.interact(area, ui.scope_id().with(name), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, name));
    let upright = area.height() > area.width();
    let active = response.hovered() || response.dragged();
    if active {
        ui.set_cursor_icon(if upright { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
    }
    let half = if upright { vec2(0.0, 20.0) } else { vec2(34.0, 0.0) };
    let color = if active { CYAN } else { ui.visuals().weak_text_color() };
    ui.painter().line_segment([area.center() - half, area.center() + half], Stroke::new(3.0, color));
    response
}

impl App {
    // ------------------------------------------------------------ 素材庫

    pub(super) fn toggle_library(&mut self) {
        self.settings.library_open = !self.settings.library_open;
        self.save_settings();
    }

    pub(super) fn close_library_button(&mut self, ui: &mut Ui) {
        if ui.button("«").on_hover_text("收起素材庫（Ctrl+B）").clicked() {
            self.toggle_library();
        }
    }

    /// 左側的素材庫；收起來時留一條細欄放展開鈕。
    pub(super) fn left_side(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        if !self.settings.library_open {
            egui::Panel::left("rail").resizable(false).exact_size(38.0).show(ui, |ui| {
                ui.add_space(2.0);
                if ui.button("»").on_hover_text("展開素材庫（Ctrl+B）").clicked() {
                    self.toggle_library();
                }
            });
            return;
        }
        // 視窗縮小時只是暫時變窄，記住的寬度不變，放大就會恢復。
        let widest = (ui.available_width() - REST).max(LIBRARY);
        let width = self.settings.library_width.clamp(LIBRARY, widest);
        let panel = egui::Panel::left("library").resizable(false).exact_size(width).show_separator_line(false);
        let area = panel.show(ui, |ui| self.photo_panel(ui, frame)).response.rect;
        let edge = Rect::from_center_size(area.right_center(), vec2(GRIP, area.height()));
        let grip = grip(ui, edge, "素材庫的寬度").on_hover_text("左右拖曳可調整素材庫的寬度");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.settings.library_width = (pointer.x - area.left()).clamp(LIBRARY, widest);
        }
        if grip.drag_stopped() {
            self.save_settings();
        }
    }

    // ------------------------------------------------------------ 雙預覽

    /// 原圖與成品的長寬比；兩邊依這個比例分寬度，才會一樣高、都放到最大。
    fn preview_shapes(&self) -> (f32, f32) {
        let shape = |size: mirrorbeat::alignment::Size| size.width as f32 / size.height as f32;
        let source = self.document.items.get(self.current).map_or(0.75, |item| shape(item.photo.size));
        // 很長的全景照也要留地方給成品。
        (source.clamp(0.3, 2.5), shape(self.document.setup.canvas).clamp(0.3, 2.5))
    }

    /// 分隔線的位置（左邊佔的比例）；拖過就以使用者的為準。
    pub(super) fn preview_split(&self) -> f32 {
        let (source, output) = self.preview_shapes();
        self.split.unwrap_or(source / (source + output)).clamp(0.2, 0.8)
    }

    /// 釘在上面的雙預覽與下緣的拉桿。高度是使用者拖的，沒拖過就自動。
    pub(super) fn pinned_previews(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let room = (area.height() - GRIP - PAGE).max(PREVIEW);
        // 再高也只會多出黑邊。
        let (source, output) = self.preview_shapes();
        let split = self.preview_split();
        let useful = area.width() * (split / source).max((1.0 - split) / output);
        let highest = useful.min(room).max(PREVIEW);
        // 自動高度：設定區放完剩下的都給預覽，但至少佔 55%。
        let spare = room + PAGE - self.page_height;
        let wanted = if self.settings.preview_height > 0.0 { self.settings.preview_height } else { spare.max(room * 0.55) };
        let height = wanted.clamp(PREVIEW, highest);

        let pane = Rect::from_min_size(area.min, vec2(area.width(), height));
        ui.scope_builder(UiBuilder::new().max_rect(pane), |ui| self.previews(ui));
        let edge = Rect::from_min_max(pane.left_bottom(), pos2(area.right(), pane.bottom() + GRIP));
        ui.advance_cursor_after_rect(pane.union(edge));
        let grip = grip(ui, edge, "預覽的高度").on_hover_text("上下拖曳可放大／縮小預覽，雙擊恢復自動高度");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            let wanted = pointer.y - area.top() - GRIP / 2.0;
            if wanted > highest + GRIP {
                self.status = if useful <= room {
                    "預覽已經佔滿寬度；把左側素材庫拉窄或放大視窗，還能再拉高".into()
                } else {
                    "預覽已經佔滿視窗高度；放大視窗還能再拉高".into()
                };
            }
            self.settings.preview_height = wanted.clamp(PREVIEW, highest);
        }
        if grip.double_clicked() {
            self.settings.preview_height = 0.0;
            self.split = None;
        }
        if grip.drag_stopped() || grip.double_clicked() {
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
