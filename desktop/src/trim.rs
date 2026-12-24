//! 選取音樂片段的視窗：在波形上拖曳選取，試聽後再採用。

use crate::player::Player;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Rect, Sense, Stroke};
use mirrorbeat::onset::SAMPLE_RATE;
use std::{path::PathBuf, sync::Arc};

const BLOCK: usize = 64;
const SHORTEST: f64 = 0.2;

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Start,
    End,
    /// 移動整段；記住滑鼠與起點的距離。
    Move(f64),
    /// 從空白處拉出新的一段；記住起手的位置。
    New(f64),
}

pub enum Choice {
    Use,
    Cancel,
}

pub struct Trim {
    pub title: String,
    pub source: PathBuf,
    pub range: (f64, f64),
    /// 放完所有照片需要的秒數；0 是不知道。
    need: f64,
    lock: bool,
    peaks: Vec<f32>,
    duration: f64,
    view: (f64, f64),
    grab: Option<Grab>,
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
        need: f64,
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
            need,
            lock: false,
            peaks: samples.chunks(BLOCK).map(peak).collect(),
            duration,
            view: (0.0, duration),
            grab: None,
            player,
        }
    }

    pub fn show(&mut self, context: &egui::Context) -> Option<Choice> {
        let mut choice = None;
        self.player.settle();
        if self.player.is_playing() {
            context.request_repaint();
        }
        let width = (context.content_rect().width() - 80.0).clamp(420.0, 1000.0);
        egui::Modal::new(egui::Id::unique("trim")).show(context, |ui| {
            ui.set_width(width);
            ui.heading("選取音樂片段");
            ui.label(format!("{}　—　長度 {}", self.title, clock(self.duration)));
            ui.weak("拖曳邊緣調整起訖，拖曳中間移動整段，空白處拉出新的一段；滾輪縮放波形，Shift＋滾輪左右移動。");
            self.wave(ui);
            ui.horizontal(|ui| {
                if ui.button("－").on_hover_text("縮小波形").clicked() {
                    self.zoom(1.5, self.middle());
                }
                if ui.button("＋").on_hover_text("放大波形").clicked() {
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
                        .speed(0.02)
                        .fixed_decimals(2)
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
            if self.need > 0.0 {
                ui.horizontal(|ui| {
                    let label = format!("固定長度 {:.2} 秒", self.need.min(self.duration));
                    if ui.checkbox(&mut self.lock, label).changed() && self.lock {
                        self.fix_length();
                    }
                    if self.length() + 0.01 < self.need {
                        let text = format!("⚠ 放完所有照片需要 {:.2} 秒", self.need);
                        ui.colored_label(ui.visuals().warn_fg_color, text);
                    } else {
                        ui.weak(format!("✓ 夠放完所有照片（需要 {:.2} 秒）", self.need));
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.player.is_playing() {
                    if ui.button("■ 停止").clicked() {
                        self.player.stop();
                    }
                } else if ui.button("▶ 試聽選取").clicked() {
                    if let Err(error) = self.player.play(self.range.0, Some(self.range.1)) {
                        self.title = error;
                    }
                }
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
        if choice.is_some() {
            self.player.stop();
        }
        choice
    }

    fn length(&self) -> f64 {
        self.range.1 - self.range.0
    }

    fn middle(&self) -> f64 {
        (self.view.0 + self.view.1) / 2.0
    }

    fn fix_length(&mut self) {
        let length = self.need.min(self.duration);
        let start = self.range.0.min(self.duration - length).max(0.0);
        self.range = (start, start + length);
    }

    fn zoom(&mut self, factor: f64, pivot: f64) {
        let (start, end) = self.view;
        let length = ((end - start) * factor).clamp(0.5_f64.min(self.duration), self.duration);
        let share = (pivot - start) / (end - start);
        self.look_from(pivot - share * length, length);
    }

    fn look_from(&mut self, start: f64, length: f64) {
        let start = start.clamp(0.0, (self.duration - length).max(0.0));
        self.view = (start, start + length);
    }

    fn wave(&mut self, ui: &mut egui::Ui) {
        let size = vec2(ui.available_width(), 180.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        if let Some(pointer) = response.hover_pos() {
            let (ticks, shift) = crate::app::wheel(ui);
            let (start, end) = self.view;
            if ticks != 0.0 && shift {
                self.look_from(start - f64::from(ticks) * (end - start) * 0.1, end - start);
            } else if ticks != 0.0 {
                self.zoom(1.25_f64.powf(-f64::from(ticks)), self.time(rect, pointer.x));
            }
        }
        self.drag(ui, rect, &response);

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_gray(20));
        let selected = Rect::from_x_y_ranges(self.x(rect, self.range.0)..=self.x(rect, self.range.1), rect.y_range());
        painter.rect_filled(selected, 0.0, Color32::from_rgb(28, 62, 88));
        let step = 1.0 / ui.pixels_per_point();
        let mut x = rect.left();
        while x < rect.right() {
            let index = |x| (self.time(rect, x) * f64::from(SAMPLE_RATE)) as usize / BLOCK;
            let first = index(x).min(self.peaks.len().saturating_sub(1));
            let last = index(x + step).clamp(first + 1, self.peaks.len().max(first + 1));
            let peak = self.peaks.get(first..last).unwrap_or_default().iter().copied().fold(0.0, f32::max);
            let half = (peak.min(1.0) * rect.height() * 0.46).max(0.5);
            let color = if selected.x_range().contains(x) {
                Color32::from_rgb(90, 200, 255)
            } else {
                Color32::from_gray(110)
            };
            let middle = rect.center().y;
            painter.vline(x, middle - half..=middle + half, Stroke::new(step, color));
            x += step;
        }
        for time in [self.range.0, self.range.1] {
            painter.vline(self.x(rect, time), rect.y_range(), Stroke::new(2.0, Color32::from_rgb(255, 196, 77)));
        }
        if self.player.is_playing() {
            let x = self.x(rect, self.player.position());
            painter.vline(x, rect.y_range(), Stroke::new(1.5, Color32::WHITE));
        }
        let font = FontId::proportional(12.0);
        let (start, end) = self.view;
        let corner = pos2(rect.right() - 6.0, rect.bottom() - 4.0);
        painter.text(rect.left_bottom() + vec2(6.0, -4.0), Align2::LEFT_BOTTOM, clock(start), font.clone(), Color32::GRAY);
        painter.text(corner, Align2::RIGHT_BOTTOM, clock(end), font, Color32::GRAY);
    }

    fn drag(&mut self, ui: &egui::Ui, rect: Rect, response: &egui::Response) {
        let hit = |x: f32| {
            let (start, end) = (self.x(rect, self.range.0), self.x(rect, self.range.1));
            let whole = self.length() >= self.duration - 0.01;
            if (x - start).abs() < 7.0 && !self.lock {
                Grab::Start
            } else if (x - end).abs() < 7.0 && !self.lock {
                Grab::End
            } else if (start..=end).contains(&x) && !whole {
                Grab::Move(self.time(rect, x) - self.range.0)
            } else {
                Grab::New(self.time(rect, x))
            }
        };
        if let Some(pointer) = response.hover_pos() {
            ui.set_cursor_icon(match self.grab.unwrap_or_else(|| hit(pointer.x)) {
                Grab::Start | Grab::End => CursorIcon::ResizeHorizontal,
                Grab::Move(_) => CursorIcon::Grab,
                Grab::New(_) => CursorIcon::Text,
            });
        }
        if response.drag_started() {
            if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                self.grab = Some(hit(origin.x));
            }
        }
        if response.drag_stopped() {
            self.grab = None;
        }
        let (Some(grab), Some(pointer)) = (self.grab, response.interact_pointer_pos()) else {
            return;
        };
        let time = self.time(rect, pointer.x).clamp(0.0, self.duration);
        let (start, end) = self.range;
        let length = end - start;
        self.range = match grab {
            Grab::Start => (time.min(end - SHORTEST).max(0.0), end),
            Grab::End => (start, time.max(start + SHORTEST).min(self.duration)),
            Grab::Move(offset) => {
                let start = (time - offset).clamp(0.0, self.duration - length);
                (start, start + length)
            }
            Grab::New(_) if self.lock => {
                let start = time.clamp(0.0, self.duration - length);
                (start, start + length)
            }
            Grab::New(origin) if (time - origin).abs() >= SHORTEST => (time.min(origin), time.max(origin)),
            Grab::New(_) => self.range,
        };
    }

    fn x(&self, rect: Rect, time: f64) -> f32 {
        let share = (time - self.view.0) / (self.view.1 - self.view.0);
        rect.left() + share as f32 * rect.width()
    }

    fn time(&self, rect: Rect, x: f32) -> f64 {
        let share = f64::from((x - rect.left()) / rect.width());
        self.view.0 + share * (self.view.1 - self.view.0)
    }
}
