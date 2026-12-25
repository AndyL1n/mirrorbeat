//! 選取音樂片段的視窗：在波形上拖曳選取，試聽後再採用。

mod wave;

use self::wave::Grab;
use crate::player::Player;
use eframe::egui;
use mirrorbeat::onset::SAMPLE_RATE;
use std::{path::PathBuf, sync::Arc};

const BLOCK: usize = 64;
const SHORTEST: f64 = 0.5;

pub enum Choice {
    Use,
    Cancel,
}

pub struct Trim {
    pub title: String,
    pub source: PathBuf,
    pub range: (f64, f64),
    /// 每張照片放完的時刻，從選取的起點算起；空的是還不知道節奏。
    ends: Vec<f64>,
    lock: bool,
    peaks: Vec<f32>,
    duration: f64,
    view: (f64, f64),
    grab: Option<Grab>,
    /// 播放游標；點一下波形就會移過去。
    cursor: f64,
    /// 正在從游標一路往下播，不是只播選取的這段。
    scanning: bool,
    player: Player,
}

pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    format!("{}:{:05.2}", (seconds / 60.0) as u64, seconds % 60.0)
}

impl Trim {
    pub fn new(
        title: String,
        source: PathBuf,
        samples: &[f32],
        stereo: Arc<Vec<i16>>,
        range: Option<(f64, f64)>,
        ends: Vec<f64>,
    ) -> Self {
        let duration = samples.len() as f64 / f64::from(SAMPLE_RATE);
        let peak = |block: &[f32]| block.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        let mut player = Player::default();
        player.load(Some(stereo));
        let range = range
            .filter(|&(start, end)| start >= 0.0 && end > start && start < duration)
            .map_or((0.0, duration), |(start, end)| (start, end.min(duration)));
        Self {
            title,
            source,
            range,
            ends,
            lock: false,
            peaks: samples.chunks(BLOCK).map(peak).collect(),
            duration,
            view: (0.0, duration),
            grab: None,
            cursor: range.0,
            scanning: false,
            player,
        }
    }

    pub fn show(&mut self, context: &egui::Context) -> Option<Choice> {
        let mut choice = None;
        self.follow_player(context);
        let width = (context.content_rect().width() - 80.0).clamp(420.0, 1000.0);
        let modal = egui::Modal::new(egui::Id::unique("trim")).show(context, |ui| {
            ui.set_width(width);
            ui.heading("選取音樂片段");
            ui.label(format!("{}　—　長度 {}", self.title, clock(self.duration)));
            ui.weak("拖曳邊緣調整起訖，拖曳中間移動整段，空白處拉出新的一段，點一下移動播放游標；滾輪縮放波形，按住 Shift 左右移動。");
            self.wave(ui);
            self.scroll_bar(ui);
            ui.horizontal(|ui| {
                if ui.button("－").on_hover_text("縮小時間軸").clicked() {
                    self.zoom(1.5, self.middle());
                }
                if ui.button("＋").on_hover_text("放大時間軸（也可以直接用滑鼠滾輪）").clicked() {
                    self.zoom(1.0 / 1.5, self.middle());
                }
                if ui.button("全部顯示").clicked() {
                    self.view = (0.0, self.duration);
                }
                if ui.button("全選").clicked() {
                    self.lock = false;
                    self.range = (0.0, self.duration);
                }
                ui.separator();
                let (mut start, mut end) = self.range;
                let mut changed = false;
                for (name, value) in [("起點", &mut start), ("終點", &mut end)] {
                    let title = ui.label(name).id;
                    let field = egui::DragValue::new(value)
                        .speed(0.01)
                        .fixed_decimals(3)
                        .range(0.0..=self.duration)
                        .suffix(" 秒");
                    changed |= ui.add(field).labelled_by(title).changed();
                }
                if changed {
                    self.lock = false;
                    self.range = (start.min(end - SHORTEST).max(0.0), end.max(start + SHORTEST).min(self.duration));
                }
                ui.label(format!("長度 {}", clock(self.length())));
            });
            self.need_row(ui);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                self.listen_buttons(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(egui::RichText::new("使用這段").strong()).clicked() {
                        choice = Some(Choice::Use);
                    }
                    if ui.button("取消").clicked() {
                        choice = Some(Choice::Cancel);
                    }
                });
            });
        });
        if modal.is_top_modal {
            choice = choice.or_else(|| self.keys(context));
        }
        if choice.is_some() {
            self.player.stop();
        }
        choice
    }

    /// 這段音樂放得下幾張照片，以及鎖住剛好夠用的長度。
    fn need_row(&mut self, ui: &mut egui::Ui) {
        let Some(&need) = self.ends.last() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let label = format!("固定長度 {:.2} 秒", need.min(self.duration));
            let hint = "鎖住長度後，拖曳波形只會改變開始位置，長度維持剛好夠放所有照片";
            if ui.checkbox(&mut self.lock, label).on_hover_text(hint).changed() && self.lock {
                self.fix_length(need);
            }
            let (length, photos) = (self.length(), self.ends.len());
            let fits = self.ends.partition_point(|&end| end <= length + 0.01);
            let warn = ui.visuals().warn_fg_color;
            if need > self.duration + 0.01 {
                let whole = self.duration;
                let text = format!("⚠ 整首只有 {whole:.2} 秒，放完 {photos} 張需要 {need:.2} 秒。請減少照片、調快節奏，或換一首長一點的音樂。");
                ui.colored_label(warn, text);
            } else if fits < photos {
                let rest = photos - fits;
                let text = format!("⚠ 這段只有 {length:.2} 秒，放得下 {fits} 張，剩下 {rest} 張會用不到。建議長度 {need:.2} 秒。");
                ui.colored_label(warn, text);
            } else {
                let rest = if length > need + 0.05 { format!("，多出 {:.2} 秒", length - need) } else { String::new() };
                ui.weak(format!("✓ 這段 {length:.2} 秒夠放完 {photos} 張{rest}。建議長度 {need:.2} 秒。"));
            }
        });
    }

    fn length(&self) -> f64 {
        self.range.1 - self.range.0
    }

    fn middle(&self) -> f64 {
        (self.view.0 + self.view.1) / 2.0
    }

    fn fix_length(&mut self, need: f64) {
        let length = need.min(self.duration);
        let start = self.range.0.min(self.duration - length).max(0.0);
        self.range = (start, start + length);
    }
}
