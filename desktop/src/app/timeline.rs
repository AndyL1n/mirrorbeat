//! 下方的時間軸：播放列、尺規與多條軌道。
//!
//! 由上而下是文字、子畫面、主畫面與音樂。主畫面的片段一個接一個，其他的可以放在任何時刻。
//! 所有位置都以秒計算，畫的時候才換成螢幕座標。

mod edit;
mod paint;

pub(super) use self::edit::Dragged;
use self::edit::{Clip, Gesture, Part};
use super::App;
use crate::{
    icons::{self, Icon},
    model::{Document, Plan},
    theme,
    trim::clock,
};
use eframe::egui::{
    self, pos2, vec2, Align2, CursorIcon, FontId, Pos2, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo,
};
use mirrorbeat::planner::Span;
use std::time::Duration;

/// 軌道名稱那一欄的寬度。
const HEAD: f32 = 118.0;
const RULER: f32 = 24.0;
const GAP: f32 = 3.0;
/// 靠近多少點以內會吸住。
const SNAP: f32 = 8.0;
/// 最多放大到一秒幾點。
const CLOSEST: f32 = 800.0;

/// 一條軌道。數字大的疊在上面；音樂則是往下排。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    /// 文字沒有固定的軌道，同時出現的才分開排。
    Titles(u32),
    Cover(u32),
    Main,
    Music(u32),
}

#[derive(Clone, Copy, Debug)]
struct Row {
    lane: Lane,
    area: Rect,
    /// 還沒有東西，只留一小條讓人拖進來。
    empty: bool,
}

/// 時間與螢幕位置的換算。
#[derive(Clone, Copy, Debug)]
struct Scale {
    /// 第 left 秒畫在哪裡。
    origin: f32,
    left: f64,
    /// 一秒幾點寬。
    zoom: f32,
}

impl Scale {
    fn x(&self, time: f64) -> f32 {
        self.origin + ((time - self.left) * f64::from(self.zoom)).clamp(-1e6, 1e6) as f32
    }

    fn time(&self, x: f32) -> f64 {
        self.left + f64::from((x - self.origin) / self.zoom)
    }

    fn span(&self, start: f64, end: f64, row: Rect) -> Rect {
        Rect::from_x_y_ranges(self.x(start)..=self.x(end).max(self.x(start) + 1.0), row.y_range())
    }
}

pub(super) struct Timeline {
    zoom: f32,
    /// 縮到最小時一秒幾點，也就是整條剛好放滿。
    lowest: f32,
    left: f64,
    /// 整條剛好放滿。自己縮放過就不再自動調整。
    whole: bool,
    /// 軌道往上捲了幾點。
    top: f32,
    /// 全部的軌道一共多高。
    tall: f32,
    snap: bool,
    scrubbing: bool,
    /// 拉動播放頭之前正在播放，放開後要接著播。
    resume: bool,
    /// 播放頭由使用者停在影片結束之後，不要拉回選取的片段。
    pub(super) parked: bool,
    /// 播放中挑了別的片段來看，暫停後就留在那裡。
    pub(super) looking: bool,
    /// 播放鍵那一組上次畫出來多寬。
    middle: f32,
    gesture: Option<Gesture>,
    /// 吸住的時刻。
    line: Option<f64>,
    /// 播放頭換了位置，要捲到看得見。
    reveal: bool,
    /// 上次畫出來的軌道區。
    area: Rect,
    rows: Vec<Row>,
    scale: Option<Scale>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            zoom: 40.0,
            lowest: 0.05,
            left: 0.0,
            whole: true,
            top: 0.0,
            tall: 0.0,
            snap: true,
            scrubbing: false,
            resume: false,
            parked: false,
            looking: false,
            middle: 400.0,
            gesture: None,
            line: None,
            reveal: false,
            area: Rect::NOTHING,
            rows: Vec::new(),
            scale: None,
        }
    }
}

impl Timeline {
    /// 正在拉動播放頭；預覽要顯示加上效果的畫面。
    pub fn is_scrubbing(&self) -> bool {
        self.scrubbing
    }

    pub fn is_dragging(&self) -> bool {
        self.gesture.is_some() || self.scrubbing
    }

    /// 拖曳開始前的內容。背景工作更新資料時也要一起更新，才不會被拖曳蓋回去。
    pub fn documents_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.gesture.iter_mut().map(|gesture| &mut gesture.before)
    }

    fn row_at(&self, pointer: Pos2) -> Option<Row> {
        self.rows.iter().find(|row| row.area.expand2(vec2(0.0, GAP / 2.0)).y_range().contains(pointer.y)).copied()
    }

    /// 這個位置是不是音樂軌，包含左邊的名稱。
    pub fn is_music(&self, pointer: Pos2) -> bool {
        self.area.y_range().contains(pointer.y) && self.row_at(pointer).is_some_and(|row| matches!(row.lane, Lane::Music(_)))
    }

    /// 一秒 zoom 點，at 這個時刻留在原本的位置。
    fn zoom_to(&mut self, zoom: f32, at: f64) {
        let old = self.zoom;
        self.zoom = zoom.clamp(self.lowest, CLOSEST);
        self.left = (at - (at - self.left) * f64::from(old / self.zoom)).max(0.0);
        self.whole = self.zoom <= self.lowest * 1.0001; // 縮到最小就是整條放滿。
    }
}

/// 每段標題排在第幾列；同時出現的才往上疊。
fn title_rows(document: &Document) -> Vec<u32> {
    let mut ends: Vec<Vec<(f64, f64)>> = Vec::new();
    let place = |title: &mirrorbeat::overlay::Title| {
        let (start, end) = (title.at, title.end());
        let free = |taken: &Vec<(f64, f64)>| taken.iter().all(|&(from, to)| end <= from + 1e-6 || start >= to - 1e-6);
        let row = ends.iter().position(free).unwrap_or(ends.len());
        if row == ends.len() {
            ends.push(Vec::new());
        }
        ends[row].push((start, end));
        row as u32
    };
    document.setup.texts.titles.iter().map(place).collect()
}

impl App {
    /// 整個面板：上面一列按鈕，下面是軌道。
    pub(super) fn timeline_panel(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        self.transport(ui);
        ui.add_space(2.0);
        let area = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(area);
        ui.painter().rect_filled(area, 6.0, theme::BASE);
        let area = area.shrink(2.0);
        let body = Rect::from_min_max(area.min + vec2(HEAD, RULER + 2.0), area.max);
        let ruler = Rect::from_min_max(pos2(body.left(), area.top()), pos2(body.right(), area.top() + RULER));
        self.timeline.area = body;

        let plan = self.plan();
        let extent = self.extent(&plan);
        self.move_view(ui, area, extent);
        let scale = Scale { origin: body.left() + 1.0, left: self.timeline.left, zoom: self.timeline.zoom };
        self.timeline.scale = Some(scale);
        self.lay_out(body);
        self.scrub(ui, ruler, body, scale);
        self.paint_ruler(ui, ruler, scale, &plan);
        let mut tracks = ui.new_child(UiBuilder::new().max_rect(body));
        tracks.set_clip_rect(body.intersect(ui.clip_rect()));
        self.tracks(&mut tracks, scale, &plan);
        self.drag_clip(&tracks, scale);
        self.drop_payload(&tracks, scale, &plan);
        self.paint_playhead(ui, ruler, body, scale);
        let heads = Rect::from_min_max(pos2(area.left(), body.top()), pos2(body.left() - 2.0, body.bottom()));
        let mut heads = ui.new_child(UiBuilder::new().max_rect(heads));
        heads.set_clip_rect(heads.max_rect().intersect(ui.clip_rect()));
        self.heads(&mut heads, frame);
        self.scroll_bar(ui, body, extent);
        self.track_bar(ui, body);
    }

    /// 時間軸要顯示到第幾秒：所有軌道最後面的那一端。
    fn extent(&self, plan: &Plan) -> f64 {
        let longest = self.longest(plan);
        if longest > 0.0 { longest } else { 30.0 }
    }

    /// 所有軌道最後面的那一端；什麼都沒有就是 0。
    fn longest(&self, plan: &Plan) -> f64 {
        let rest = plan.score.rest.last().map_or(0.0, |span| span.end);
        let songs = self.document.songs.iter().map(|song| song.sound.end());
        let covers = self.document.covers.iter().map(|cover| cover.end());
        let titles = self.document.setup.texts.titles.iter().map(|title| title.at + title.seconds);
        songs.chain(covers).chain(titles).fold(plan.total().max(rest), f64::max)
    }

    // ------------------------------------------------------------ 播放列

    fn transport(&mut self, ui: &mut Ui) {
        let row = ui.available_rect_before_wrap();
        let row = Rect::from_min_size(row.min, vec2(row.width(), 34.0));
        ui.advance_cursor_after_rect(row);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let part = |ui: &mut Ui, area: Rect, layout| ui.new_child(UiBuilder::new().max_rect(area).layout(layout));

        let mut left = part(ui, row, layout);
        left.spacing_mut().item_spacing.x = 3.0;
        self.edit_buttons(&mut left);
        let mut right = part(ui, row, egui::Layout::right_to_left(egui::Align::Center));
        right.spacing_mut().item_spacing.x = 3.0;
        self.zoom_buttons(&mut right);

        // 播放鍵放在正中央；視窗很窄時讓開，不和兩邊的按鈕疊在一起。
        let (start, end) = (left.min_rect().right() + 10.0, right.min_rect().left() - 10.0);
        let middle = (row.center().x - 60.0).clamp(start, (end - self.timeline.middle).max(start));
        let area = Rect::from_min_max(pos2(middle, row.top()), pos2(end.max(middle), row.bottom()));
        let mut center = part(ui, area, layout);
        center.set_clip_rect(area.expand2(vec2(2.0, 0.0)).intersect(ui.clip_rect()));
        center.spacing_mut().item_spacing.x = 3.0;
        self.play_buttons(&mut center);
        self.timeline.middle = center.min_rect().right() - middle;
    }

    fn edit_buttons(&mut self, ui: &mut Ui) {
        let undo = self.history.undo_name(&self.document);
        let button = icons::button(ui, Icon::Undo, "復原", undo.is_some());
        if button.on_hover_text(format!("復原：{}（Ctrl+Z）", undo.unwrap_or("沒有可以復原的"))).clicked() {
            self.undo(false);
        }
        let redo = self.history.redo_name(&self.document);
        let button = icons::button(ui, Icon::Redo, "重做", redo.is_some());
        if button.on_hover_text(format!("重做：{}（Ctrl+Y）", redo.unwrap_or("沒有可以重做的"))).clicked() {
            self.undo(true);
        }
        ui.add_space(6.0);
        let split = icons::button(ui, Icon::Split, "分割", self.can_split());
        if split.on_hover_text("把選取的片段從播放位置切成兩段（S）").clicked() {
            self.split();
        }
        let some = self.pick.is_some() || !self.selected.is_empty();
        if icons::button(ui, Icon::Trash, "移除片段", some).on_hover_text("移除選取的片段（Delete）").clicked() {
            self.remove_picked();
        }
        ui.add_space(6.0);
        let snap = icons::toggle(ui, Icon::Magnet, "吸附", &mut self.timeline.snap);
        snap.on_hover_text("拖曳時吸住拍點、切點、播放位置與其他片段的邊緣；按住 Alt 暫時不吸（N）");
    }

    fn play_buttons(&mut self, ui: &mut Ui) {
        let length = self.length();
        let (some, playing) = (length > 0.0, self.player.is_playing());
        if icons::button(ui, Icon::Start, "回到開頭", some).on_hover_text("回到開頭（Home）").clicked() {
            self.seek(0.0);
        }
        let (icon, name) = if playing { (Icon::Pause, "暫停") } else { (Icon::Play, "播放") };
        let hint = "跟著音樂播放成品的樣子（空白鍵）；\n暫停時會選到畫面上的那個片段，方便直接調整";
        if icons::large(ui, icon, name, some).on_hover_text(hint).clicked() {
            self.toggle_play();
        }
        let moved = playing || self.player.position() > 0.0;
        let stop = icons::button(ui, Icon::Stop, "停止", some && moved);
        if stop.on_hover_text("停止並回到開頭，下次播放從頭開始").clicked() {
            self.stop_play();
        }
        ui.add_space(4.0);
        let time = format!("{} / {}", clock(self.player.position()), clock(length));
        ui.add(egui::Label::new(egui::RichText::new(time).monospace().size(14.0)).selectable(false));
        self.beat_icon(ui);
    }

    /// 跟著拍子彈起再衰減的音波，旁邊是播放頭這裡的音樂的速度。沒在播放時以較小的灰色幅度示意，暫停就停在原地。
    fn beat_icon(&mut self, ui: &mut Ui) {
        const BARS: [f32; 6] = [0.40, 0.72, 1.0, 0.80, 0.55, 0.34];
        let Some(song) = self.document.song_at(self.player.position()) else {
            return;
        };
        let (hint, song) = (self.wanted_tempo(song), song.sound.clone());
        let Some(bpm) = song.pulse.as_ref().map(|pulse| if hint > 0.0 { hint } else { pulse.bpm }) else {
            if self.studio.is_analysing(&song.path) {
                ui.weak("分析拍點中…");
            }
            return;
        };
        let playing = self.player.is_playing();
        let idle = !playing && self.player.position() <= 0.0;
        let (mut beat, mut pulse) = (0, 0.0);
        if playing || idle {
            let known = song.pulse.as_ref().is_some_and(|pulse| (bpm - pulse.bpm).abs() < 0.06);
            let beats = if playing && known {
                self.plan().score.beats_until(self.player.position()).max(0.0)
            } else {
                let time = if playing { self.player.position() } else { ui.input(|input| input.time) };
                time * bpm / 60.0
            };
            beat = beats as usize;
            pulse = (-4.0 * beats.fract()).exp() as f32;
        }
        let strength = pulse * if playing { 0.78 } else { 0.34 };
        let color = if playing { theme::YELLOW } else { theme::WEAK.gamma_multiply(0.7) };
        let (area, response) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::hover());
        response.on_hover_text("跟著目前 BPM 跳動的拍子");
        let step = area.width() / BARS.len() as f32;
        for index in 0..BARS.len() {
            // 奇偶拍左右相反，連續的拍子看起來才有變化。
            let share = BARS[if beat % 2 == 0 { index } else { BARS.len() - 1 - index }];
            let height = (0.16 + (0.10 + strength) * share).min(1.0) * area.height();
            let center = pos2(area.left() + (index as f32 + 0.5) * step, area.center().y);
            ui.painter().rect_filled(Rect::from_center_size(center, vec2(3.6, height)), 1.8, color);
        }
        if idle {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        ui.add(egui::Label::new(format!("{bpm:.1} BPM")).selectable(false));
    }

    /// 由右往左排。
    fn zoom_buttons(&mut self, ui: &mut Ui) {
        if icons::button(ui, Icon::Fit, "顯示整條時間軸", true).on_hover_text("顯示整條時間軸（\\）").clicked() {
            self.timeline.whole = true;
        }
        if icons::button(ui, Icon::Plus, "放大時間軸", true).on_hover_text("放大時間軸（＋，也可以在軌道上滾動滾輪）").clicked() {
            self.zoom_timeline(1.5);
        }
        let lowest = self.timeline.lowest;
        let mut level = (self.timeline.zoom.max(lowest)).ln();
        ui.spacing_mut().slider_width = 90.0;
        let slider = egui::Slider::new(&mut level, lowest.ln()..=CLOSEST.ln()).show_value(false);
        let slider = ui.add(slider);
        slider.widget_info(|| WidgetInfo::slider(true, f64::from(level), "時間軸的縮放"));
        if slider.changed() {
            self.zoom_timeline(level.exp() / self.timeline.zoom);
        }
        if icons::button(ui, Icon::Minus, "縮小時間軸", true).on_hover_text("縮小時間軸（－）").clicked() {
            self.zoom_timeline(1.0 / 1.5);
        }
    }

    /// 以播放頭為中心縮放；播放頭不在畫面上就以正中央為準。
    pub(super) fn zoom_timeline(&mut self, times: f32) {
        let timeline = &mut self.timeline;
        let end = timeline.left + f64::from(timeline.area.width() / timeline.zoom);
        let playhead = self.player.position();
        let at = if (timeline.left..=end).contains(&playhead) { playhead } else { (timeline.left + end) / 2.0 };
        timeline.zoom_to(timeline.zoom * times, at);
    }

    // ------------------------------------------------------------ 捲動與縮放

    /// 滾輪與中鍵，並讓播放頭留在畫面裡。
    fn move_view(&mut self, ui: &Ui, area: Rect, extent: f64) {
        let body = self.timeline.area;
        let playing = self.player.is_playing();
        let playhead = self.player.position();
        let timeline = &mut self.timeline;
        let whole = (body.width() - 14.0) / (extent * 1.03) as f32;
        timeline.lowest = whole.min(CLOSEST);
        if timeline.whole && timeline.gesture.is_none() {
            (timeline.zoom, timeline.left) = (timeline.lowest, 0.0);
        }
        let pointer = ui.input(|input| input.pointer.latest_pos()).filter(|_| ui.rect_contains_pointer(area));
        if let Some(pointer) = pointer {
            let scroll = scroll(ui);
            if pointer.x < body.left() {
                timeline.top -= scroll.y * 40.0;
            } else {
                if scroll.y != 0.0 {
                    let at = timeline.left + f64::from((pointer.x - body.left()) / timeline.zoom);
                    timeline.zoom_to(timeline.zoom * 1.25_f32.powf(scroll.y), at);
                }
                if scroll.x != 0.0 {
                    timeline.left -= f64::from(scroll.x * 80.0 / timeline.zoom);
                    timeline.whole = false;
                }
            }
            let (middle, delta) = ui.input(|input| (input.pointer.middle_down(), input.pointer.delta()));
            if middle {
                ui.set_cursor_icon(CursorIcon::Grabbing);
                timeline.left -= f64::from(delta.x / timeline.zoom);
                timeline.top -= delta.y;
                timeline.whole &= delta.x == 0.0;
            }
        }
        let shown = f64::from(body.width() / timeline.zoom);
        let inside = (timeline.left..=timeline.left + shown * 0.97).contains(&playhead);
        if (playing || std::mem::take(&mut timeline.reveal)) && !inside && !timeline.whole {
            // 播到右邊就翻到下一頁，不會一直捲動。
            timeline.left = playhead - shown * 0.04;
        }
        timeline.left = timeline.left.clamp(0.0, (extent * 1.03 - shown * 0.5).max(0.0));
    }

    /// 右下角的水平捲軸。
    fn scroll_bar(&mut self, ui: &Ui, body: Rect, extent: f64) {
        let timeline = &mut self.timeline;
        let shown = f64::from(body.width() / timeline.zoom);
        let longest = (extent * 1.03).max(timeline.left + shown);
        if shown >= extent * 1.02 {
            return;
        }
        let track = Rect::from_min_max(pos2(body.left(), body.bottom() - 9.0), body.max);
        let x = |time: f64| track.left() + (time / longest) as f32 * track.width();
        let handle = Rect::from_x_y_ranges(x(timeline.left)..=x(timeline.left + shown).max(x(timeline.left) + 24.0), track.y_range());
        let response = ui.interact(track, ui.scope_id().with("timeline-scroll"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "時間軸的捲軸"));
        if response.dragged() {
            timeline.left += f64::from(response.drag_delta().x / track.width()) * longest;
            timeline.whole = false;
        } else if let Some(pointer) = response.interact_pointer_pos().filter(|pos| response.clicked() && !handle.contains(*pos)) {
            timeline.left = f64::from((pointer.x - track.left()) / track.width()) * longest - shown / 2.0;
        }
        let color = if response.hovered() || response.dragged() { theme::WEAK } else { theme::HOVER };
        ui.painter().rect_filled(handle.shrink2(vec2(0.0, 2.0)), 3.0, color);
    }

    /// 軌道多到放不下時，右邊的垂直捲軸。
    fn track_bar(&mut self, ui: &Ui, body: Rect) {
        let timeline = &mut self.timeline;
        if timeline.tall <= body.height() {
            return;
        }
        // 右下角留給水平的捲軸。
        let track = Rect::from_min_max(pos2(body.right() - 9.0, body.top()), body.max - vec2(0.0, 10.0));
        let share = track.height() / timeline.tall;
        let top = track.top() + timeline.top * share;
        let handle = Rect::from_x_y_ranges(track.x_range(), top..=top + body.height() * share);
        let response = ui.interact(track, ui.scope_id().with("timeline-tracks"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "軌道的捲軸"));
        if response.dragged() {
            timeline.top += response.drag_delta().y / share;
        } else if let Some(pointer) = response.interact_pointer_pos().filter(|pos| response.clicked() && !handle.contains(*pos)) {
            timeline.top = (pointer.y - track.top()) / share - body.height() / 2.0;
        }
        let color = if response.hovered() || response.dragged() { theme::WEAK } else { theme::HOVER };
        ui.painter().rect_filled(handle.shrink2(vec2(2.0, 0.0)), 3.0, color);
    }

    // ------------------------------------------------------------ 軌道

    /// 決定每條軌道畫在哪裡。最上面與最下面各留一條空的，隨時可以把東西拖到新的一軌。
    fn lay_out(&mut self, body: Rect) {
        let texts = title_rows(&self.document).into_iter().max().map_or(0, |row| row + 1);
        let covers = self.document.covers.iter().map(|cover| cover.layer.track + 1).max().unwrap_or(0);
        let songs = self.document.music_tracks();
        let mut lanes: Vec<(Lane, bool, f32)> = Vec::new();
        lanes.extend((0..texts.max(1)).rev().map(|row| (Lane::Titles(row), texts == 0, 22.0)));
        lanes.push((Lane::Cover(covers), true, 22.0));
        lanes.extend((0..covers).rev().map(|track| (Lane::Cover(track), false, 38.0)));
        lanes.push((Lane::Main, self.document.items.is_empty(), 64.0));
        lanes.extend((0..songs).map(|track| (Lane::Music(track), false, 48.0)));
        lanes.push((Lane::Music(songs), true, if songs == 0 { 34.0 } else { 22.0 }));
        let total: f32 = lanes.iter().map(|(.., height)| height + GAP).sum();
        // 下面留一點給捲軸。
        self.timeline.tall = total + 10.0;
        self.timeline.top = self.timeline.top.clamp(0.0, (self.timeline.tall - body.height()).max(0.0));
        let mut top = body.top() - self.timeline.top;
        let place = |(lane, empty, height)| {
            let area = Rect::from_min_size(pos2(body.left(), top), vec2(body.width(), height));
            top += height + GAP;
            Row { lane, area, empty }
        };
        self.timeline.rows = lanes.into_iter().map(place).collect();
    }

    /// 在尺規或軌道空白的地方點一下、拖曳，就移動播放頭。
    fn scrub(&mut self, ui: &Ui, ruler: Rect, body: Rect, scale: Scale) {
        let area = ruler.union(body);
        let response = ui.interact(area, ui.scope_id().with("timeline"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, "時間軸"));
        let pressed = response.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_pressed());
        if pressed && self.length() > 0.0 {
            self.timeline.scrubbing = true;
            // 一邊播一邊跳會有雜音，拉動時先停下來。
            self.timeline.resume = self.player.is_playing();
            self.player.pause();
            // 點空白處是取消選取。點尺規不會，選好的片段才能移動播放頭再分割。
            if response.interact_pointer_pos().is_some_and(|pointer| !ruler.contains(pointer)) {
                self.pick = None;
            }
        }
        if !self.timeline.scrubbing {
            return;
        }
        let (down, pointer) = ui.input(|input| (input.pointer.primary_down(), input.pointer.latest_pos()));
        if let Some(pointer) = pointer {
            let pull = if pointer.x > area.right() { pointer.x - area.right() } else { (pointer.x - area.left()).min(0.0) };
            if pull != 0.0 && down {
                // 拖到邊緣外面就跟著捲。
                self.timeline.left = (self.timeline.left + f64::from(pull * 0.15 / scale.zoom)).max(0.0);
                ui.ctx().request_repaint();
            }
            let time = scale.time(pointer.x);
            self.timeline.line = None;
            if self.timeline.snap && !ui.input(|input| input.modifiers.alt) {
                let plan = self.plan();
                let reach = f64::from(SNAP * 0.6 / scale.zoom);
                // 拍點畫得太密時不吸，不然每一處都會被吸走。
                let sparse = plan.score.beats.get(1).is_some_and(|next| next - plan.score.beats[0] > reach * 4.0);
                self.timeline.line = edit::snap(&self.cuts(None, &plan, sparse), &[time], reach).map(|(_, line)| line);
            }
            self.seek(self.timeline.line.unwrap_or(time));
            self.timeline.reveal = false;
        }
        if !down {
            (self.timeline.scrubbing, self.timeline.line) = (false, None);
            let ended = self.is_at_end();
            if std::mem::take(&mut self.timeline.resume) && !ended {
                self.toggle_play();
            }
        }
    }

    /// 一格畫面放多久。
    fn frame_time(&self) -> f64 {
        1.0 / f64::from(self.document.setup.fps.max(1))
    }

    /// 播放頭在最後一格或更後面，再播就是從頭開始。
    fn is_at_end(&mut self) -> bool {
        self.player.position() >= self.length() - self.frame_time() - 1e-6
    }

    /// 移動播放頭，並選到那時候畫面上的片段。其他軌道比影片長時，也可以停到影片結束之後。
    pub(super) fn seek(&mut self, time: f64) {
        let length = self.length();
        let plan = self.plan();
        let furthest = self.longest(&plan);
        let after = |time: f64| time > length + 1e-6;
        self.timeline.looking = false;
        self.timeline.parked = after(time) && after(furthest) && length > 0.0;
        self.player.reach = furthest;
        let time = if self.timeline.parked {
            self.player.pause(); // 後面沒有東西可以播。
            time.min(furthest)
        } else {
            // 結尾那一刻已經沒有畫面，停在最後一格。
            time.clamp(0.0, (length - self.frame_time()).max(0.0))
        };
        self.player.seek(time);
        self.timeline.reveal = true;
        if !self.player.is_playing() {
            self.adopt_playhead();
        }
    }

    /// 目前的片段換成播放頭指著的那一個。
    pub(super) fn adopt_playhead(&mut self) {
        let (position, plan, parked) = (self.player.position(), self.plan(), self.timeline.parked);
        let index = if parked { plan.left_over_at(position) } else { plan.item_at(position) };
        if let Some(index) = index.filter(|&index| index != self.current) {
            self.show_item(index);
            self.timeline.parked = parked;
        }
    }

    pub(super) fn toggle_play(&mut self) {
        if self.player.is_playing() {
            self.player.pause();
            if !std::mem::take(&mut self.timeline.looking) {
                self.adopt_playhead();
            }
            return;
        }
        let length = self.length();
        if length <= 0.0 {
            return;
        }
        if self.is_at_end() {
            self.player.seek(0.0);
        }
        (self.timeline.parked, self.timeline.looking) = (false, false);
        self.stop_audition();
        if let Err(error) = self.player.play() {
            self.say(format!("沒有聲音，只播放畫面：{error}"));
        }
    }

    pub(super) fn stop_play(&mut self) {
        self.player.stop();
        self.seek(0.0);
    }

    /// 編輯之後播放頭要留在目前的片段上，預覽才會是正在改的那一個。
    pub(super) fn keep_playhead(&mut self) {
        let plan = self.plan();
        self.player.reach = self.longest(&plan);
        if self.player.settle() {
            // 播完就回到開頭；播放中挑了別的片段來看的話，就到那裡。
            if std::mem::take(&mut self.timeline.looking) { self.player.stop() } else { self.stop_play() }
        }
        if self.player.is_playing() || self.timeline.is_dragging() {
            return;
        }
        let position = self.player.position();
        let length = self.length();
        self.timeline.parked &= position > length + 1e-6;
        if self.timeline.parked {
            return;
        }
        if let Some((span, used)) = plan.span(self.current).filter(|_| self.pick.is_none()) {
            if !(span.start - 1e-6..span.end).contains(&position) {
                let entering = if used { self.entrance(&span) } else { 0.0 };
                self.player.seek(span.start + entering);
                self.timeline.reveal = true;
            }
        } else if position > length {
            self.seek(length);
        }
    }

    /// 片段開頭的轉場要多久才結束。剛開始時看到的還是前一張，挑了片段要跳到看得見它的地方。
    fn entrance(&self, span: &Span) -> f64 {
        let effects = &self.document.setup.effects;
        if !effects.has_transition() || span.start <= 0.0 {
            return 0.0;
        }
        effects.transition_seconds.min((span.end - span.start) / 2.0) + 1e-3
    }

    // ------------------------------------------------------------ 軌道名稱

    /// 設定哪一條音樂軌是節拍來源的按鈕。只有一條時沒有得選，就不顯示。
    fn beat_button(&mut self, ui: &Ui, head: Rect, track: u32) {
        let source = self.document.setup.beat_track;
        if self.document.music_tracks() < 2 && source.is_none() {
            return;
        }
        let chosen = source == Some(track);
        let used = self.document.songs.iter().any(|song| song.sound.track == track && self.document.guides(song));
        let (label, hint, color) = match (chosen, used) {
            (true, _) => ("改回全部音樂的節拍".to_owned(), "照片現在只跟著這一軌的節拍換", theme::YELLOW),
            (false, true) => (format!("只用音樂 {} 的節拍", track + 1), "現在是全部音樂的節拍，重疊時聽先開始的那一首", theme::TEXT),
            (false, false) => (format!("只用音樂 {} 的節拍", track + 1), "照片現在沒有跟著這一軌的節拍換", theme::WEAK.gamma_multiply(0.7)),
        };
        if chosen {
            let bar = Rect::from_min_max(head.min, pos2(head.left() + 3.0, head.bottom()));
            ui.painter().rect_filled(bar, 1.5, theme::YELLOW);
            let place = head.left_bottom() + vec2(8.0, -2.0);
            ui.painter().text(place, Align2::LEFT_BOTTOM, "節拍來源", FontId::proportional(10.0), theme::YELLOW);
        }
        let area = Rect::from_center_size(pos2(head.right() - 34.0, head.center().y), vec2(20.0, 20.0));
        let button = icons::small(ui, area, ("beat-source", track), Icon::Beat, &label, color);
        if button.on_hover_text(format!("{label}\n{hint}")).clicked() {
            self.document.set_beat_track(if chosen { None } else { Some(track) });
        }
    }

    fn heads(&mut self, ui: &mut Ui, _frame: &eframe::Frame) {
        let rows = self.timeline.rows.clone();
        let own_sound = |media: &crate::model::Media| media.video.as_ref().is_some_and(|video| video.sound);
        for row in rows {
            let area = Rect::from_x_y_ranges(ui.max_rect().x_range(), row.area.y_range());
            if !area.intersects(ui.max_rect()) {
                continue;
            }
            ui.painter().rect_filled(area, 4.0, theme::RAISED.gamma_multiply(if row.empty { 0.45 } else { 1.0 }));
            let (icon, name, hint) = match row.lane {
                Lane::Titles(_) => (Icon::Text, "文字".to_owned(), "標題與字卡，可以拖到任何時刻"),
                Lane::Cover(_) if row.empty => (Icon::Inset, "子畫面".into(), "疊在主畫面上的照片或影片"),
                Lane::Cover(track) => (Icon::Inset, format!("子畫面 {}", track + 1), "疊在主畫面上，數字大的在上面"),
                Lane::Main => (Icon::Film, "主畫面".into(), "依序播放的照片與影片，跟著音樂的拍子換"),
                Lane::Music(_) if row.empty => (Icon::Music, "音樂".into(), "音樂與音效"),
                Lane::Music(track) => (Icon::Music, format!("音樂 {}", track + 1), "拖曳移動，拖兩端裁短或拉長"),
            };
            let color = if row.empty { theme::WEAK.gamma_multiply(0.8) } else { theme::TEXT };
            let line = Rect::from_min_max(area.min + vec2(7.0, 0.0), area.max);
            let text = icons::lead(ui.painter(), line, icon, color);
            ui.painter().text(text, Align2::LEFT_CENTER, &name, FontId::proportional(12.5), color);
            let head = ui.interact(area, ui.scope_id().with(("head", &name, row.empty)), Sense::hover());
            head.on_hover_text(hint);
            let corner = Rect::from_center_size(pos2(area.right() - 13.0, area.center().y), vec2(20.0, 20.0));
            match row.lane {
                Lane::Titles(0) => {
                    let add = icons::small(ui, corner, "add-title", Icon::Plus, "加入標題", theme::WEAK);
                    if add.on_hover_text("在播放位置加入標題（T）").clicked() {
                        self.add_title();
                    }
                }
                Lane::Music(_) if row.empty => {
                    let add = icons::small(ui, corner, "add-music", Icon::Plus, "加入音樂", theme::WEAK);
                    if add.on_hover_text("打開音樂素材庫，把歌曲拖到這裡（Ctrl+M）").clicked() {
                        self.show_library(true);
                    }
                }
                // 不輸出的影片聽不到，不能讓喇叭看起來是開著的。
                Lane::Main if self.document.active().any(|item| own_sound(&item.media)) => {
                    let mut items: Vec<_> =
                        self.document.items.iter_mut().filter(|item| !item.shot.skip && own_sound(&item.media)).collect();
                    let loud = items.iter().any(|item| is_loud(item.shot.footage));
                    if mute_button(ui, corner, "main-sound", !loud, "主畫面影片的原聲") {
                        items.iter_mut().for_each(|item| set_loud(&mut item.shot.footage, !loud));
                    }
                }
                Lane::Cover(track) if !row.empty => {
                    let here = |cover: &&mut crate::model::Cover| cover.layer.track == track && own_sound(&cover.media);
                    let loud = self.document.covers.iter().any(|cover| cover.layer.track == track && is_loud(cover.layer.footage));
                    let mut covers: Vec<_> = self.document.covers.iter_mut().filter(here).collect();
                    let label = format!("{name}影片的原聲");
                    if !covers.is_empty() && mute_button(ui, corner, &label, !loud, &label) {
                        covers.iter_mut().for_each(|cover| set_loud(&mut cover.layer.footage, !loud));
                    }
                }
                Lane::Music(track) => {
                    let mut songs: Vec<_> = self.document.songs.iter_mut().filter(|song| song.sound.track == track).collect();
                    let muted = songs.iter().all(|song| song.sound.mute);
                    let label = format!("{name}的聲音");
                    if mute_button(ui, corner, &label, muted, &label) {
                        songs.iter_mut().for_each(|song| song.sound.mute = !muted);
                    }
                    self.beat_button(ui, area, track);
                }
                _ => {}
            }
        }
    }
}

fn is_loud(footage: Option<mirrorbeat::project::Footage>) -> bool {
    footage.is_some_and(|footage| footage.loudness() > 0.0)
}

fn set_loud(footage: &mut Option<mirrorbeat::project::Footage>, loud: bool) {
    if let Some(footage) = footage {
        footage.mute = !loud;
        if loud && footage.volume <= 0.0 {
            footage.volume = 1.0; // 音量是 0 的話，打開了還是聽不到。
        }
    }
}

/// 軌道名稱旁邊的喇叭。回傳有沒有按下。
fn mute_button(ui: &Ui, area: Rect, id: &str, muted: bool, label: &str) -> bool {
    let (icon, color) = if muted { (Icon::Muted, theme::WARN) } else { (Icon::Sound, theme::TEXT) };
    let label = format!("{}{label}", if muted { "打開" } else { "關閉" });
    icons::small(ui, area, id, icon, &label, color).on_hover_text(&label).clicked()
}

/// 滾輪這一格往左右與上下捲了幾格。按住 Shift 就是左右。
fn scroll(ui: &Ui) -> egui::Vec2 {
    ui.input(|input| {
        let ticks = input.events.iter().filter_map(|event| match event {
            egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                egui::MouseWheelUnit::Point => *delta / 50.0,
                egui::MouseWheelUnit::Line => *delta,
                egui::MouseWheelUnit::Page => *delta * 5.0,
            }),
            _ => None,
        });
        let sum = ticks.fold(egui::Vec2::ZERO, |sum, delta| sum + delta);
        if input.modifiers.shift { vec2(sum.x + sum.y, 0.0) } else { sum }
    })
}

#[cfg(test)]
impl App {
    pub fn position(&self) -> f64 {
        self.player.position()
    }

    pub fn current(&self) -> usize {
        self.current
    }

    /// 時間軸放大到一秒幾點，與縮到最小時是幾點。
    pub fn zoom(&self) -> (f32, f32) {
        (self.timeline.zoom, self.timeline.lowest)
    }

    /// 播放頭吸在哪一刻。
    pub fn snapped(&self) -> Option<f64> {
        self.timeline.line
    }

    /// 時間軸上某一秒、某條軌道中間的螢幕位置。
    pub fn spot(&self, lane: &str, time: f64) -> Pos2 {
        let wanted = |row: &&Row| match (lane, row.lane) {
            ("主畫面", Lane::Main) => true,
            ("子畫面", Lane::Cover(0)) => true,
            ("新的子畫面", Lane::Cover(_)) | ("新的音樂", Lane::Music(_)) => row.empty,
            ("音樂", Lane::Music(0)) => true,
            ("文字", Lane::Titles(0)) => true,
            _ => false,
        };
        let row = self.timeline.rows.iter().find(wanted).expect("沒有這條軌道");
        pos2(self.timeline.scale.expect("還沒畫過").x(time), row.area.center().y)
    }
}
