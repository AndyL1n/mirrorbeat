//! 「設定」視窗：和這台電腦有關、不寫進專案檔的選項。

use super::{open_with_system, section, App};
use crate::settings::DEFAULT_NAME;
use eframe::egui::{self, Button, RichText, TextStyle, Ui};
use mirrorbeat::encoders::Report;
use std::path::Path;

const NVIDIA_DRIVERS: &str = "https://www.nvidia.com/Download/index.aspx";

impl App {
    pub(super) fn open_settings(&mut self) {
        self.show_settings = true;
        self.find_tools();
        self.probe_encoders();
    }

    pub(super) fn settings_dialog(&mut self, frame: &eframe::Frame) {
        let context = self.context.clone();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("settings")).show(&context, |ui| {
            ui.set_width(540.0);
            ui.heading("設定");
            ui.add_space(4.0);
            let room = (context.content_rect().height() - 140.0).max(120.0);
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                section(ui, "輸出檔名", |ui| self.name_setting(ui));
                section(ui, "專案存檔", |ui| {
                    ui.checkbox(&mut self.settings.bundle, "存檔時把照片、影片與音樂一起複製到專案旁邊");
                    ui.weak("打開（建議）：原始檔案之後搬走、改名或刪掉，專案照樣開得起來。\n關閉：照片與影片只記下位置，不佔空間，但檔案一動就開不回來。音樂素材庫裡的音樂仍然會整首複製。");
                });
                section(ui, "輸出速度", |ui| self.gpu_setting(ui));
                self.setup_section(ui, frame);
                section(ui, "暫存與快取", |ui| self.cache_section(ui));
            });
            egui::Sides::new().show(
                ui,
                |ui| ui.weak(format!("MirrorBeat {}", env!("CARGO_PKG_VERSION"))),
                |ui| close = ui.button("完成").clicked(),
            );
        });
        if close || modal.should_close() {
            self.show_settings = false;
            self.save_settings();
        }
    }

    fn name_setting(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let name = &mut self.settings.name_template;
            let field = egui::TextEdit::singleline(name).hint_text(DEFAULT_NAME).desired_width(320.0);
            ui.add(field).widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "輸出檔名格式")
            });
            if ui.button("還原預設").clicked() {
                *name = DEFAULT_NAME.into();
            }
        });
        ui.label(format!("現在輸出會叫：{}.mp4", self.settings.output_name()));
        ui.weak("yyyy 年　MM 月　dd 日　HH 時　mm 分　ss 秒\n其他文字會原樣保留，例如「旅行_yyyyMMdd」。儲存專案時的預設檔名也用同一個格式。");
    }

    /// 打開「使用顯示卡編碼」時，輸出實際上會用什麼。
    pub(super) fn encoder_status(&self) -> String {
        match &self.encoders {
            _ if self.ffmpeg.is_none() => "還沒有 FFmpeg，裝好才能檢查顯示卡".into(),
            _ if self.probing => "檢查顯示卡中…".into(),
            None => "輸出時會檢查顯示卡能不能用".into(),
            Some(report) => match (report.encoder, report.driver_needed()) {
                (Some(encoder), None) => format!("✓ {}", encoder.label()),
                (Some(encoder), Some(_)) => format!("✓ {}（NVIDIA 驅動太舊，不能用 NVENC）", encoder.label()),
                (None, None) => "沒有可用的顯示卡編碼器，會用處理器".into(),
                (None, Some(_)) => "NVIDIA 驅動太舊，會用處理器".into(),
            },
        }
    }

    fn gpu_setting(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let fast = ui
                .checkbox(&mut self.settings.fast, "快速輸出")
                .on_hover_text("改用較快的編碼設定，時間約省一半，畫質略低一點點");
            let gpu = ui
                .checkbox(&mut self.settings.gpu, "使用顯示卡編碼")
                .on_hover_text("比處理器快，檔案會大一些。編不動時會自動改回處理器");
            if gpu.changed() {
                self.find_encoders();
            }
            if fast.changed() || gpu.changed() {
                self.save_settings();
            }
        });
        let driver = self.encoders.as_ref().and_then(Report::driver_needed);
        ui.vertical(|ui| {
            // 檢查完可能多一行說明。先留好兩行的位置，視窗才不會在正要按下「完成」時移動。
            ui.set_min_height(2.0 * ui.text_style_height(&TextStyle::Body) + ui.spacing().item_spacing.y);
            match &self.encoders {
                _ if self.probing => {
                    ui.weak("檢查中…");
                }
                None => {
                    ui.weak("還沒有 FFmpeg，不能檢查");
                }
                Some(report) => {
                    let text = match report.encoder {
                        Some(encoder) => format!("✓ 可以使用 {}", encoder.label()),
                        None => "這台電腦沒有可用的顯示卡編碼器，會改用處理器編碼。".into(),
                    };
                    let line = ui.label(RichText::new(text).strong());
                    if !report.errors.is_empty() {
                        let short = |text: &str| text.chars().take(300).collect::<String>();
                        let errors = report.errors.iter();
                        let reasons = errors.map(|(encoder, error)| format!("{}：{}", encoder.label(), short(error)));
                        line.on_hover_text(reasons.collect::<Vec<_>>().join("\n\n"));
                    }
                    if let Some(version) = driver {
                        ui.label(format!("NVENC 需要 {version} 以上的 NVIDIA 驅動，目前的版本太舊；更新後會自動改用它。"));
                    } else if report.encoder.is_none() {
                        ui.weak("更新顯示卡驅動後可以再檢查一次。");
                    }
                }
            }
        });
        let outdated = driver.is_some();
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.probing && self.ffmpeg.is_some(), Button::new("重新檢查")).clicked() {
                self.encoders = None;
                self.probe_encoders();
            }
            let hint = "開啟 NVIDIA 官方下載頁。更新完重新開機，再按「重新檢查」";
            if outdated && ui.button("更新 NVIDIA 驅動…").on_hover_text(hint).clicked() {
                open_with_system(Path::new(NVIDIA_DRIVERS), false);
            }
        });
    }
}
