//! 上方的「編輯」「檢視」「工具」選單。動作和按鈕、快捷鍵共用同一套方法。

use super::{photos::VIEWS, App};
use eframe::egui::{Button, Ui};

impl App {
    pub(super) fn edit_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("編輯", |ui| {
            let named = |action: &str, name: Option<&str>| name.map_or(action.into(), |name| format!("{action}：{name}"));
            let (undo, redo) = (self.history.undo_name(), self.history.redo_name());
            let some = !self.document.items.is_empty();
            let mut item = |enabled: bool, text: String, key: &str| {
                ui.add_enabled(enabled, Button::new(text).shortcut_text(key)).clicked()
            };
            if item(undo.is_some(), named("復原", undo), "Ctrl+Z") {
                self.undo(false);
            }
            if item(redo.is_some(), named("重做", redo), "Ctrl+Y") {
                self.undo(true);
            }
            if item(self.can_split(), "從播放位置分割".into(), "S") {
                self.split();
            }
            if item(self.pick.is_some() || (some && !self.selected.is_empty()), "移除選取的片段".into(), "Delete") {
                self.remove_picked();
            }
            if item(some, "選取主畫面全部片段".into(), "Ctrl+A") {
                self.select_all();
            }
            if item(some, "清空主畫面".into(), "") {
                self.pick = None;
                self.select_all();
                self.remove_selected();
            }
            if item(true, "加入標題".into(), "T") {
                self.add_title();
            }
            if item(some, "下一張需檢查的照片".into(), "F3") {
                self.next_review();
            }
            if item(self.can_mark_ok(), "這張偵測沒問題".into(), "F4") {
                self.mark_ok();
            }
        });
    }

    pub(super) fn view_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("檢視", |ui| {
            let library = Button::selectable(self.settings.library_open, "顯示素材庫").shortcut_text("Ctrl+B");
            if ui.add(library).clicked() {
                self.toggle_library();
            }
            let music = Button::selectable(self.is_library_visible(), "音樂素材庫").shortcut_text("Ctrl+M");
            if ui.add(music).clicked() {
                self.show_library(!self.is_library_visible());
            }
            let inspector = Button::selectable(self.settings.inspector_open, "顯示屬性面板").shortcut_text("Ctrl+I");
            if ui.add(inspector).clicked() {
                self.toggle_inspector();
            }
            let source = Button::selectable(self.settings.source_open, "顯示原圖預覽");
            if ui.add(source).clicked() {
                self.settings.source_open = !self.settings.source_open;
                self.save_settings();
            }
            ui.separator();
            let chosen = self.view();
            for (index, view) in VIEWS.iter().enumerate() {
                let key = format!("Ctrl+{}", index + 1);
                if ui.add(Button::selectable(index == chosen, view.name).shortcut_text(key)).clicked() {
                    self.set_view(index);
                }
            }
        });
    }

    pub(super) fn tools_menu(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.menu_button("工具", |ui| {
            if ui.button("設定…").clicked() {
                self.open_settings();
            }
            if ui.button("設定 FFmpeg 路徑…").clicked() {
                self.pick_ffmpeg(frame);
            }
            if ui.button("工作紀錄…").clicked() {
                self.show_log = true;
            }
        });
    }
}
