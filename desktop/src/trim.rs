//! 選取音樂片段的視窗：在波形上拖曳選取，試聽後再採用。

mod wave;

use self::wave::Grab;
use crate::{
    player::Player,
    tasks::{Source, Track},
};
use eframe::egui;
use mirrorbeat::onset::SAMPLE_RATE;

const BLOCK: usize = 64;
const SHORTEST: f64 = 0.5;

pub enum Choice {
    /// 新增到時間軸，或換掉重新選取的那一段。
    Use,
    /// 只存到素材庫，專案的音樂不變。
    Store,
    Cancel,
}

pub struct Trim {
    pub source: Source,
    pub range: (f64, f64),
    /// 片段名稱，可以留空。
    pub name: String,
    /// 覆蓋正在編輯的片段，不另存一份。
    pub replace: bool,
    /// 不能播放的原因。
    error: String,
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
    pub fn new(track: Track, ends: Vec<f64>) -> Self {
        let Track { source, samples, stereo, .. } = track;
        let duration = samples.len() as f64 / f64::from(SAMPLE_RATE);
        let peak = |block: &[f32]| block.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        let mut player = Player::default();
        player.load(Some(stereo));
        let range = source
            .range
            .filter(|&(start, end)| start >= 0.0 && end > start && start < duration)
            .map_or((0.0, duration), |(start, end)| (start, end.min(duration)));
        let old = source.editing.as_ref().filter(|editing| editing.replace);
        Self {
            name: old.map(|editing| editing.name.clone()).unwrap_or_default(),
            replace: old.is_some(),
            error: String::new(),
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
            ui.heading(match (&self.source.target, &self.source.editing) {
                (Some(_), _) => "重新選取片段",
                (None, Some(_)) => "編輯片段",
                (None, None) => "選取音樂片段",
            });
            ui.label(format!("{}　—　長度 {}", self.source.title, clock(self.duration)));
            ui.weak(self.help());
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
                let all = ui.add_enabled(!self.lock, egui::Button::new("全選"));
                if all.on_disabled_hover_text("長度固定時不能全選，先取消「固定長度」").clicked() {
                    self.range = (0.0, self.duration);
                }
                ui.separator();
                for is_start in [true, false] {
                    let title = ui.label(if is_start { "起點" } else { "終點" }).id;
                    let mut value = if is_start { self.range.0 } else { self.range.1 };
                    let field = egui::DragValue::new(&mut value)
                        .speed(0.01)
                        .fixed_decimals(3)
                        .range(0.0..=self.duration)
                        .suffix(" 秒");
                    let field = ui.add(field).labelled_by(title);
                    if field.changed() {
                        self.set_edge(is_start, value);
                    }
                    if field.lost_focus() {
                        // 這個 Enter 是確認數字，不能接著採用這段。
                        ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                    }
                }
                ui.label(format!("長度 {}", clock(self.length())));
            });
            self.need_row(ui);
            let stored = self.source.track.is_some();
            if stored {
                self.name_row(ui);
            }
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                self.listen_buttons(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (action, hover) = match self.source.target {
                        Some(_) => ("換成這段", "換掉時間軸上的這一段，開始的時間、音量與淡入淡出不變（Enter）"),
                        None => ("加到時間軸", "從播放位置新增一段音樂，還沒有音樂時從頭開始（Enter）"),
                    };
                    if ui.button(egui::RichText::new(action).strong()).on_hover_text(hover).clicked() {
                        choice = Some(Choice::Use);
                    }
                    let store = egui::Button::new("只存到素材庫");
                    let hover = "把這段存起來以後用，目前專案的音樂不變";
                    if stored && ui.add(store).on_hover_text(hover).clicked() {
                        choice = Some(Choice::Store);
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
        if modal.backdrop_response.clicked() {
            choice = choice.or(Some(Choice::Cancel));
        }
        if choice.is_some() {
            self.player.stop();
        }
        choice
    }

    /// 現在用滑鼠會怎麼樣。長度固定或整段佔滿畫面時和平常不同。
    fn help(&self) -> &'static str {
        if self.lock {
            "長度固定：拖曳或點一下波形決定從哪裡開始。滾輪縮放波形，按住 Shift 左右移動。"
        } else if self.is_full() {
            "在波形上拖曳，拉出要用的一段；拖曳兩端調整起訖，點一下移動播放游標。滾輪縮放波形，按住 Shift 左右移動。"
        } else {
            "拖曳邊緣調整起訖，拖曳中間移動整段，空白處拉出新的一段，點一下移動播放游標。滾輪縮放波形，按住 Shift 左右移動。"
        }
    }

    /// 這段音樂放得下幾張照片，以及鎖住剛好夠用的長度。
    fn need_row(&mut self, ui: &mut egui::Ui) {
        let Some(&need) = self.ends.last() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            // 整首都不夠長的話，鎖住只會變成整首而且動不了。
            let possible = need <= self.duration + 0.01;
            let hint = "鎖住長度後，拖曳波形只會改變開始位置，長度維持剛好夠放所有照片";
            let field = egui::Checkbox::new(&mut self.lock, format!("固定長度 {need:.2} 秒"));
            let field = ui.add_enabled(possible, field).on_hover_text(hint);
            if field.on_disabled_hover_text("整首都不夠放完所有照片，沒有可以固定的長度").changed() && self.lock {
                self.fix_length(need);
            }
            let (length, photos) = (self.length(), self.ends.len());
            let fits = self.ends.partition_point(|&end| end <= length + 0.01);
            let warn = ui.visuals().warn_fg_color;
            if !possible {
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

    fn name_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let title = ui.label("片段名稱").id;
            let field = egui::TextEdit::singleline(&mut self.name).hint_text("留空會自動命名").char_limit(200).desired_width(260.0);
            ui.add(field).labelled_by(title);
            let Some(editing) = &self.source.editing else {
                return;
            };
            let hover = "不勾選就另外存成一個新片段，原本的保留";
            if ui.checkbox(&mut self.replace, "覆蓋原本的片段").on_hover_text(hover).changed() {
                // 另存新片段時不要沿用舊名字，免得兩個片段分不清楚。
                if self.replace && self.name.is_empty() {
                    self.name.clone_from(&editing.name);
                } else if !self.replace && self.name == editing.name {
                    self.name.clear();
                }
            }
        });
    }

    pub fn stop(&mut self) {
        self.player.stop();
    }

    /// 整首的長度。
    pub fn duration(&self) -> f64 {
        self.duration
    }

    fn length(&self) -> f64 {
        self.range.1 - self.range.0
    }

    fn middle(&self) -> f64 {
        (self.view.0 + self.view.1) / 2.0
    }

    fn fix_length(&mut self, need: f64) {
        self.range = self.moved_to(self.range.0, need.min(self.duration));
    }

    /// 從 start 開始、長度是 length 的一段；超出整首就往回移。
    fn moved_to(&self, start: f64, length: f64) -> (f64, f64) {
        let start = start.min(self.duration - length).max(0.0);
        (start, start + length)
    }

    /// 起點或終點改到 time。另一端留在原地，所以最多移到離它還有最短長度的地方；長度固定時整段一起移動。
    fn set_edge(&mut self, is_start: bool, time: f64) {
        let (start, end) = self.range;
        self.range = match (self.lock, is_start) {
            (true, true) => self.moved_to(time, end - start),
            (true, false) => self.moved_to(time - (end - start), end - start),
            (false, true) => (time.min(end - SHORTEST).max(0.0), end),
            (false, false) => (start, time.max(start + SHORTEST).min(self.duration)),
        };
    }

    /// 選取幾乎佔滿畫面。這時在裡面拖曳是重新框選，不然永遠拉不出新的一段。
    fn is_full(&self) -> bool {
        !self.lock && self.length() >= (self.view.1 - self.view.0) * 0.95
    }
}
