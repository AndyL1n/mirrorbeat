//! 選取片段視窗裡的波形：縮放、平移、選取、播放游標與試聽。

use super::{clock, Choice, Trim, BLOCK, SHORTEST};
use eframe::egui::{
    pos2, vec2, Align2, Button, Color32, Context, CursorIcon, FontId, Key, Modifiers, Painter, PointerButton, Rect,
    Response, Role, Sense, Stroke, Ui, WidgetInfo,
};
use mirrorbeat::onset::SAMPLE_RATE;

/// 放到最大時整個寬度是幾秒。
const FINEST: f64 = 0.25;
/// 上方時間刻度的高度。
const RULER: f32 = 18.0;
const CYAN: Color32 = Color32::from_rgb(0, 229, 255);
const AMBER: Color32 = Color32::from_rgb(255, 193, 7);
const YELLOW: Color32 = Color32::from_rgb(255, 235, 59);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Grab {
    Start,
    End,
    /// 移動整段；記住滑鼠與起點的距離。
    Move(f64),
    /// 從空白處拉出新的一段；記住起手的位置。
    New(f64),
    /// 左右平移波形；記住抓住的是哪個時間。
    Pan(f64),
}

impl Trim {
    // ------------------------------------------------------------ 試聽

    /// 播選取的這段：游標在裡面而且 resume 時從游標接著播，否則從頭。all 是從游標一路往下播。
    fn listen(&mut self, all: bool, resume: bool) {
        self.scanning = all;
        let (start, end) = if all {
            // 游標已經到底就從頭來。
            (if self.cursor > self.duration - 0.05 { 0.0 } else { self.cursor }, None)
        } else {
            let inside = resume && (self.range.0..self.range.1 - 0.05).contains(&self.cursor);
            (if inside { self.cursor } else { self.range.0 }, Some(self.range.1))
        };
        self.error = self.player.play(start, end).err().unwrap_or_default();
    }

    /// 正在這樣播。
    fn is_listening(&self, all: bool) -> bool {
        self.player.is_playing() && self.scanning == all
    }

    /// 按鈕與快捷鍵都用這裡：正在這樣播就停下，否則改成這樣播。
    fn toggle(&mut self, all: bool) {
        let stop = self.is_listening(all);
        self.player.stop();
        if !stop {
            return self.listen(all, false);
        }
        if !all {
            self.cursor = self.range.0; // 試聽全曲則留在停下的地方，方便接著設成起點或終點。
        }
    }

    /// 游標跟著播放的位置走，跑出畫面就捲過去。
    pub(super) fn follow_player(&mut self, context: &Context) {
        if self.player.settle() {
            self.cursor = if self.scanning { self.duration } else { self.range.0 };
        } else if self.player.is_playing() {
            context.request_repaint();
            self.cursor = self.player.position();
            let (start, end) = self.view;
            if self.grab.is_none() && !(start..=end).contains(&self.cursor) {
                self.look_from(self.cursor - (end - start) * 0.1, end - start);
            }
        }
    }

    /// 把游標的位置當成起點或終點。
    fn mark(&mut self, start: bool) {
        let at = self.cursor;
        if self.lock {
            return self.set_edge(start, at);
        }
        self.range = if start {
            // 已經越過終點的話，就一路選到最後。
            let at = at.min(self.duration - SHORTEST).max(0.0);
            (at, if self.range.1 < at + SHORTEST { self.duration } else { self.range.1 })
        } else {
            let at = at.max(SHORTEST).min(self.duration);
            (if self.range.0 > at - SHORTEST { 0.0 } else { self.range.0 }, at)
        };
    }

    pub(super) fn listen_buttons(&mut self, ui: &mut Ui) {
        for (all, text, hint) in [
            (false, "▶ 試聽選取", "只播選取的這段（空白鍵）"),
            (true, "▶ 試聽全曲", "從播放游標一路往下播，用來找起訖點（Shift＋空白鍵）"),
        ] {
            if ui.button(if self.is_listening(all) { "■ 停止" } else { text }).on_hover_text(hint).clicked() {
                self.toggle(all);
            }
        }
        ui.separator();
        let start = Button::new(format!("[ 設為起點 {}", clock(self.cursor)));
        if ui.add(start).on_hover_text("把播放游標的位置當成起點（I）").clicked() {
            self.mark(true);
        }
        let end = Button::new(format!("設為終點 {} ]", clock(self.cursor)));
        if ui.add(end).on_hover_text("把播放游標的位置當成終點（O）").clicked() {
            self.mark(false);
        }
    }

    /// 剪輯軟體習慣的快捷鍵；正在欄位裡輸入時不攔。
    pub(super) fn keys(&mut self, context: &Context) -> Option<Choice> {
        if context.egui_wants_keyboard_input() {
            return None;
        }
        let pressed = |modifiers, key| context.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::SHIFT, Key::Space) {
            self.toggle(true);
        } else if pressed(Modifiers::NONE, Key::Space) {
            self.toggle(false);
        }
        if pressed(Modifiers::NONE, Key::I) {
            self.mark(true);
        }
        if pressed(Modifiers::NONE, Key::O) {
            self.mark(false);
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            Some(Choice::Cancel)
        } else {
            pressed(Modifiers::NONE, Key::Enter).then_some(Choice::Use)
        }
    }

    // ------------------------------------------------------------ 看哪一段

    pub(super) fn zoom(&mut self, factor: f64, pivot: f64) {
        let (start, end) = self.view;
        let length = ((end - start) * factor).clamp(FINEST.min(self.duration), self.duration);
        let share = (pivot - start) / (end - start);
        self.look_from(pivot - share * length, length);
    }

    fn look_from(&mut self, start: f64, length: f64) {
        let start = start.clamp(0.0, (self.duration - length).max(0.0));
        self.view = (start, start + length);
    }

    /// 放大後左右捲動用的捲軸。
    pub(super) fn scroll_bar(&mut self, ui: &mut Ui) {
        let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "波形的捲軸"));
        let (start, end) = self.view;
        let span = end - start;
        if span > self.duration - 0.01 {
            return;
        }
        let time = |x: f32| f64::from((x - area.left()) / area.width()) * self.duration;
        if response.dragged() {
            let shift = time(area.left() + response.drag_delta().x);
            self.look_from(start + shift, span);
        } else if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.clicked()) {
            self.look_from(time(pointer.x) - span / 2.0, span);
        }
        let x = |time: f64| area.left() + (time / self.duration) as f32 * area.width();
        let handle = Rect::from_x_y_ranges(x(self.view.0)..=x(self.view.1).max(x(self.view.0) + 12.0), area.y_range());
        let visuals = &ui.visuals().widgets;
        let style = if response.dragged() || response.hovered() { &visuals.hovered } else { &visuals.inactive };
        ui.painter().rect_filled(area, 4.0, Color32::from_gray(20));
        ui.painter().rect_filled(handle.shrink2(vec2(0.0, 1.0)), 4.0, style.bg_fill);
        response.on_hover_text("放大後左右捲動；也可以按住 Shift 或滑鼠中鍵拖曳波形");
    }

    fn x(&self, rect: Rect, time: f64) -> f32 {
        let share = (time - self.view.0) / (self.view.1 - self.view.0);
        rect.left() + share as f32 * rect.width()
    }

    fn time(&self, rect: Rect, x: f32) -> f64 {
        let share = f64::from((x - rect.left()) / rect.width());
        self.view.0 + share * (self.view.1 - self.view.0)
    }

    // ------------------------------------------------------------ 波形

    pub(super) fn wave(&mut self, ui: &mut Ui) {
        let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "波形"));
        let rect = Rect::from_min_max(area.min + vec2(0.0, RULER), area.max);
        if let Some(pointer) = response.hover_pos() {
            let (ticks, shift) = crate::app::wheel(ui);
            let (start, end) = self.view;
            if ticks != 0.0 && shift {
                self.look_from(start - f64::from(ticks) * (end - start) * 0.1, end - start);
            } else if ticks != 0.0 {
                self.zoom(0.8_f64.powf(f64::from(ticks)), self.time(rect, pointer.x));
            }
        }
        self.drag(ui, rect, &response);

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 4.0, Color32::from_gray(18));
        let color = if self.lock { AMBER } else { CYAN };
        let selected = Rect::from_x_y_ranges(self.x(rect, self.range.0)..=self.x(rect, self.range.1), rect.y_range());
        painter.rect_filled(selected, 0.0, color.gamma_multiply(0.12));
        self.paint_wave(&painter, rect, selected, color.gamma_multiply(0.75));
        for (x, side) in [(selected.left(), 1.0), (selected.right(), -1.0)] {
            painter.vline(x, rect.y_range(), Stroke::new(2.0, color));
            for y in [rect.top(), rect.bottom() - 14.0] {
                if !self.lock {
                    // 兩端的把手，看得出這裡可以拖。
                    let handle = Rect::from_two_pos(pos2(x - side, y), pos2(x + side * 6.0, y + 14.0));
                    painter.rect_filled(handle, 1.0, color);
                }
            }
        }
        painter.vline(self.x(rect, self.cursor), rect.y_range(), Stroke::new(2.0, YELLOW));
        self.paint_ruler(&painter, area);
    }

    fn paint_wave(&self, painter: &Painter, rect: Rect, selected: Rect, color: Color32) {
        let step = 1.0 / painter.pixels_per_point();
        let block = |x| (self.time(rect, x) * f64::from(SAMPLE_RATE)) as usize / BLOCK;
        let mut x = rect.left();
        while x < rect.right() {
            let first = block(x).min(self.peaks.len().saturating_sub(1));
            let last = block(x + step).clamp(first + 1, self.peaks.len().max(first + 1));
            let peak = self.peaks.get(first..last).unwrap_or_default().iter().copied().fold(0.0, f32::max);
            let half = (peak.min(1.0) * rect.height() * 0.46).max(0.5);
            let color = if selected.x_range().contains(x) { color } else { Color32::from_gray(80) };
            let middle = rect.center().y;
            painter.vline(x, middle - half..=middle + half, Stroke::new(step, color));
            x += step;
        }
    }

    /// 上方的時間刻度，跟著縮放換單位；放大時在右下角標出倍率。
    fn paint_ruler(&self, painter: &Painter, area: Rect) {
        const STEPS: [f64; 13] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0];
        let (start, end) = self.view;
        let step = STEPS.into_iter().find(|step| (end - start) / step <= 12.0).unwrap_or(600.0);
        let (font, gray) = (FontId::proportional(11.0), Color32::from_gray(155));
        let mut index = (start / step).ceil();
        while index * step <= end {
            let time = index * step;
            let x = self.x(area, time);
            painter.vline(x, area.top() + 12.0..=area.top() + RULER, Stroke::new(1.0, gray));
            let (minutes, seconds) = ((time / 60.0) as u64, time % 60.0);
            let text = if step >= 1.0 { format!("{minutes}:{seconds:02.0}") } else { format!("{minutes}:{seconds:05.2}") };
            painter.text(pos2(x + 3.0, area.top() + 1.0), Align2::LEFT_TOP, text, font.clone(), gray);
            index += 1.0;
        }
        if end - start < self.duration - 0.01 {
            let text = format!("放大 {:.1}×", self.duration / (end - start));
            painter.text(area.right_bottom() - vec2(6.0, 4.0), Align2::RIGHT_BOTTOM, text, font, YELLOW);
        }
    }

    fn drag(&mut self, ui: &Ui, rect: Rect, response: &Response) {
        let span = self.view.1 - self.view.0;
        let hit = |x: f32| {
            let (start, end) = (self.x(rect, self.range.0), self.x(rect, self.range.1));
            if (x - start).abs() < 7.0 && !self.lock {
                Grab::Start
            } else if (x - end).abs() < 7.0 && !self.lock {
                Grab::End
            } else if (start..=end).contains(&x) && !self.is_full() {
                Grab::Move(self.time(rect, x) - self.range.0)
            } else {
                Grab::New(self.time(rect, x))
            }
        };
        if let Some(pointer) = response.hover_pos() {
            ui.set_cursor_icon(match self.grab.unwrap_or_else(|| hit(pointer.x)) {
                Grab::Start | Grab::End => CursorIcon::ResizeHorizontal,
                Grab::Move(_) if self.grab.is_none() => CursorIcon::Grab,
                Grab::Move(_) | Grab::Pan(_) => CursorIcon::Grabbing,
                Grab::New(_) => CursorIcon::Text,
            });
        }
        if response.drag_started() {
            if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                let pan = response.drag_started_by(PointerButton::Middle) || ui.input(|input| input.modifiers.shift);
                self.grab = Some(if pan { Grab::Pan(self.time(rect, origin.x)) } else { hit(origin.x) });
            }
        }
        let Some(pointer) = response.interact_pointer_pos() else {
            self.grab = None;
            return;
        };
        let time = self.time(rect, pointer.x).clamp(0.0, self.duration);
        let (start, end) = self.range;
        let length = end - start;
        self.range = match self.grab {
            Some(Grab::Start) => (time.min(end - SHORTEST).max(0.0), end),
            Some(Grab::End) => (start, time.max(start + SHORTEST).min(self.duration)),
            Some(Grab::Move(offset)) => self.moved_to(time - offset, length),
            Some(Grab::New(_)) if self.lock => self.moved_to(time, length),
            Some(Grab::New(origin)) if (time - origin).abs() >= SHORTEST => (time.min(origin), time.max(origin)),
            // 長度固定時，點在哪裡就從哪裡開始。
            None if self.lock && response.clicked() => self.moved_to(time, length),
            _ => self.range,
        };
        if let Some(Grab::Pan(anchor)) = self.grab {
            self.look_from(anchor - f64::from((pointer.x - rect.left()) / rect.width()) * span, span);
        }
        if response.clicked() {
            self.cursor = if self.lock { self.range.0 } else { time };
            if self.is_listening(false) && !(self.range.0..=self.range.1).contains(&self.cursor) {
                self.player.stop(); // 點在選取的外面是要看那裡，不能又跳回選取的這段。
            } else if self.player.is_playing() {
                self.listen(self.scanning, true); // 從點的地方接著播，試聽的方式不變。
            }
        }
        if response.drag_stopped() && !matches!(self.grab.take(), Some(Grab::Pan(_))) {
            self.cursor = self.range.0;
            if self.player.is_playing() {
                self.listen(self.scanning, false); // 邊聽邊調整時，從新的起點重播。
            }
        }
    }
}

#[cfg(test)]
impl Trim {
    /// 看得到的範圍與播放游標。
    pub fn sight(&self) -> ((f64, f64), f64) {
        (self.view, self.cursor)
    }
}
