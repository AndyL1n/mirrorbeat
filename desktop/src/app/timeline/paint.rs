//! 畫出尺規、播放頭與每條軌道上的片段。

use super::{title_rows, Clip, Lane, Part, Row, Scale};
use crate::{
    app::{inspector::Tab, photos::Moving, viewer::fit, App, Pick},
    icons::Icon,
    model::{Media, Plan},
    theme,
    trim::clock,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, DragAndDrop, FontId, Galley, Mesh, Painter, PointerButton, Rangef,
    Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, TextureId, Ui, WidgetInfo,
};
use mirrorbeat::{peaks::Peaks, project::Sound};
use std::sync::Arc;

/// 尺規上兩個時間至少隔多少點。
const LABEL: f32 = 74.0;
/// 拍點靠得比這近就只畫一部分。
const BEAT: f32 = 5.0;

const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

/// 片段的外觀。
struct Look<'a> {
    name: &'a str,
    /// 給報讀軟體唸的名稱。
    label: String,
    color: Color32,
    chosen: bool,
    /// 不會輸出，畫淡一點。
    faint: bool,
    /// 拖曳開頭會怎麼樣；None 是開頭不能拖。
    start: Option<&'static str>,
}

/// 開頭的把手會做什麼。主畫面的照片與影片不一樣，游標和說明都要分得出來。
const TRIM: &str = "拖曳調整開頭";
const CUT: &str = "拖曳移動和前一段之間的切點，後面的片段不動";
const SKIP: &str = "拖曳改成從影片的別處開始放，後面的片段跟著往前或往後";

/// 排好的一行字；放不下就截斷並加上「…」。
fn line(painter: &Painter, text: &str, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
}

/// 寫在片段左上角的名稱，底下墊一塊暗色才看得清楚。
fn tag(painter: &Painter, area: Rect, icon: Option<Icon>, text: &str, color: Color32) {
    let lead = if icon.is_some() { 15.0 } else { 0.0 };
    let room = area.width() - 14.0 - lead;
    if room < 14.0 {
        return;
    }
    let text = line(painter, text, 11.0, color, room);
    let back = Rect::from_min_size(area.min + vec2(4.0, 3.0), text.size() + vec2(8.0 + lead, 2.0));
    painter.rect_filled(back, 4.0, Color32::from_black_alpha(150));
    if let Some(icon) = icon {
        let place = Rect::from_center_size(pos2(back.left() + 10.0, back.center().y), vec2(12.0, 12.0));
        icon.paint(painter, place, color);
    }
    painter.galley(back.min + vec2(4.0 + lead, 1.0), text, color);
}

/// 排成底片的樣子。picture_at 是螢幕上那個位置的影片畫面；照片沒有，重複用縮圖。
fn paint_film(painter: &Painter, area: Rect, media: &Media, picture_at: impl Fn(f32) -> Option<TextureId>) {
    let size = media.size;
    let width = (area.height() * size.width as f32 / size.height as f32).max(6.0);
    let visible = area.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let painter = painter.with_clip_rect(visible);
    if area.width() < 6.0 {
        return;
    }
    let first = ((visible.left() - area.left()) / width).floor().max(0.0) as usize;
    let last = ((visible.right() - area.left()) / width).ceil() as usize;
    for step in first..last.min(first + 400) {
        let left = area.left() + step as f32 * width;
        let picture = Rect::from_min_size(pos2(left, area.top()), vec2(width, area.height()));
        let film = picture_at(picture.center().x.min(area.right()));
        painter.image(film.unwrap_or(media.thumbnail.id()), picture, WHOLE, Color32::WHITE);
    }
}

/// 波形。source 把影片的時刻換成檔案裡的秒數，gain 是那一刻的音量。
fn paint_wave(
    painter: &Painter,
    area: Rect,
    scale: Scale,
    peaks: &Peaks,
    source: impl Fn(f64) -> f64,
    gain: impl Fn(f64) -> f64,
    color: Color32,
) {
    const STEP: f32 = 2.0;
    let visible = area.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let mut mesh = Mesh::default();
    // 對齊到固定的格子，捲動時波形才不會閃動。
    let first = (visible.left() / STEP).floor() as i32;
    for step in first..=(visible.right() / STEP) as i32 {
        let x = step as f32 * STEP;
        let time = scale.time(x);
        let level = f64::from(peaks.range(source(time), source(scale.time(x + STEP)))) * gain(time);
        let half = (level.min(1.0) as f32 * area.height() / 2.0).max(0.5);
        let bar = Rect::from_x_y_ranges(x..=x + STEP - 0.6, area.center().y - half..=area.center().y + half);
        mesh.add_colored_rect(bar.intersect(visible), color);
    }
    painter.add(Shape::mesh(mesh));
}

impl App {
    // ------------------------------------------------------------ 尺規與播放頭

    pub(super) fn paint_ruler(&mut self, ui: &Ui, area: Rect, scale: Scale, plan: &Plan) {
        const STEPS: [f64; 17] = [
            0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
        ];
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 4.0, theme::PANEL);
        let wide = |step: &&f64| **step as f32 * scale.zoom >= LABEL;
        let step = STEPS.iter().find(wide).copied().unwrap_or(7200.0);
        let small = step / 5.0;
        let first = (scale.left / small).floor().max(0.0) as u64;
        let end = scale.time(area.right());
        let faint = Stroke::new(1.0, theme::WEAK.gamma_multiply(0.45));
        for index in first..first + 2000 {
            let time = index as f64 * small;
            if time > end {
                break;
            }
            let x = scale.x(time);
            if index % 5 != 0 {
                painter.vline(x, Rangef::new(area.top() + 3.0, area.top() + 6.0), faint);
                continue;
            }
            painter.vline(x, Rangef::new(area.top() + 2.0, area.top() + 10.0), faint);
            let whole = time.round() as u64;
            let text = if step < 1.0 { clock(time) } else { format!("{}:{:02}", whole / 60, whole % 60) };
            let corner = pos2(x + 4.0, area.top() + 1.0);
            painter.text(corner, Align2::LEFT_TOP, text, FontId::proportional(11.0), theme::WEAK);
        }
        self.paint_beats(&painter, area.bottom() - 6.0..=area.bottom() - 1.0, scale, &plan.score.beats);
    }

    /// 拍點的刻度。太密就每隔 2、4、8 拍畫一個。
    fn paint_beats(&self, painter: &Painter, rows: std::ops::RangeInclusive<f32>, scale: Scale, beats: &[f64]) {
        let Some((first, last)) = beats.first().zip(beats.last()).filter(|_| beats.len() > 1) else {
            return;
        };
        let gap = ((last - first) / (beats.len() - 1) as f64) as f32 * scale.zoom;
        let every = (0..8).map(|power| 1_usize << power).find(|&every| gap * every as f32 >= BEAT).unwrap_or(256);
        let shown = painter.clip_rect().x_range();
        let rows = Rangef::new(*rows.start(), *rows.end());
        for (index, &beat) in beats.iter().enumerate().step_by(every) {
            let x = scale.x(beat);
            if shown.contains(x) {
                let color = theme::YELLOW.gamma_multiply(if index % (every * 4) == 0 { 0.95 } else { 0.5 });
                painter.vline(x, rows, Stroke::new(1.0, color));
            }
        }
    }

    pub(super) fn paint_playhead(&mut self, ui: &Ui, ruler: Rect, body: Rect, scale: Scale) {
        let x = scale.x(self.player.position());
        if !ruler.x_range().contains(x) {
            return;
        }
        let painter = ui.painter_at(ruler.union(body).expand(6.0));
        painter.vline(x, Rangef::new(ruler.top() + 6.0, body.bottom()), Stroke::new(1.6, Color32::WHITE));
        let top = pos2(x, ruler.top());
        let points = [(-6.0, 0.0), (6.0, 0.0), (6.0, 7.0), (0.0, 13.0), (-6.0, 7.0)];
        let points = points.iter().map(|&(x, y)| top + vec2(x, y)).collect();
        painter.add(Shape::convex_polygon(points, Color32::WHITE, Stroke::NONE));
        if let Some(time) = self.timeline.line.filter(|_| self.timeline.is_scrubbing()) {
            painter.vline(scale.x(time), body.y_range(), Stroke::new(1.5, theme::YELLOW));
        }
        if self.timeline.is_scrubbing() || self.player.is_playing() {
            ui.ctx().request_repaint();
        }
    }

    // ------------------------------------------------------------ 片段

    /// 片段的底色、外框、點選與拖曳。回傳本體的反應；完全不在畫面上就是 None。
    fn clip(&mut self, ui: &Ui, clip: Clip, area: Rect, scale: Scale, look: &Look) -> Option<Response> {
        let shown = area.intersect(ui.clip_rect());
        if !shown.is_positive() {
            return None;
        }
        let dragging = self.timeline.gesture.is_some() || DragAndDrop::has_any_payload(ui.ctx());
        let id = ui.scope_id().with(clip);
        let response = ui.interact(shown, id, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, look.chosen, &look.label));
        let time = |response: &Response| response.interact_pointer_pos().map(|pointer| scale.time(pointer.x));
        let (pressed, modifiers) = ui.input(|input| (input.pointer.any_pressed(), input.modifiers));
        if pressed && response.is_pointer_button_down_on() {
            self.press_clip(clip, modifiers);
        }
        if response.clicked() {
            if let Clip::Shot(id) = clip {
                if let Some(index) = self.document.items.iter().position(|item| item.id == id) {
                    self.click_item(index, modifiers);
                }
            }
            let plain = !modifiers.command && !modifiers.shift;
            if let Some(time) = time(&response).filter(|_| plain) {
                self.seek(time);
            }
        }
        let start = |response: &Response| response.drag_started_by(PointerButton::Primary);
        let origin = ui.input(|input| input.pointer.press_origin()).map(|pointer| scale.time(pointer.x));
        if start(&response) {
            match (clip, origin) {
                (Clip::Shot(id), _) => {
                    if let Some(index) = self.document.items.iter().position(|item| item.id == id) {
                        self.lift_item(index);
                    }
                    DragAndDrop::set_payload(ui.ctx(), Moving);
                }
                (_, Some(from)) => self.begin(clip, Part::Body, from),
                _ => {}
            }
        }
        // 兩端的把手。片段很短時放到外側，才抓得到。
        let width = if look.chosen { 8.0 } else { 6.0 };
        let narrow = area.width() < width * 3.5;
        if !narrow || look.chosen {
            let out = if narrow { width } else { 0.0 };
            let left = Rect::from_x_y_ranges(area.left() - out..=area.left() - out + width, area.y_range());
            let right = Rect::from_x_y_ranges(area.right() + out - width..=area.right() + out, area.y_range());
            let ends = [(Part::Start, left, "開頭", look.start), (Part::End, right, "結尾", Some("拖曳調整結尾"))];
            for (part, grip, name, hint) in ends {
                let grip = grip.intersect(ui.clip_rect());
                let Some(hint) = hint.filter(|_| grip.is_positive()) else {
                    continue;
                };
                let handle = ui.interact(grip, id.with(part), Sense::click_and_drag());
                handle.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, format!("{}的{name}", look.label)));
                if handle.hovered() && !dragging {
                    ui.set_cursor_icon(if hint == CUT { CursorIcon::ResizeColumn } else { CursorIcon::ResizeHorizontal });
                }
                if pressed && handle.is_pointer_button_down_on() {
                    self.press_clip(clip, egui::Modifiers::NONE);
                }
                if let Some(from) = origin.filter(|_| start(&handle)) {
                    self.begin(clip, part, from);
                }
                if !dragging {
                    handle.on_hover_text(hint);
                }
            }
        }
        if let Some(gesture) = &self.timeline.gesture {
            let body = gesture.part == Part::Body;
            ui.set_cursor_icon(if body { CursorIcon::Grabbing } else { CursorIcon::ResizeHorizontal });
        }
        let radius = 5.0_f32.min(area.width() / 3.0);
        ui.painter().rect_filled(area, radius, look.color.gamma_multiply(if look.faint { 0.35 } else { 1.0 }));
        Some(response)
    }

    /// 選取框畫在內容上面，所以最後才畫。
    fn frame_clip(&self, ui: &Ui, area: Rect, look: &Look, hovered: bool) {
        let radius = 5.0_f32.min(area.width() / 3.0);
        let painter = ui.painter();
        if look.faint {
            painter.rect_filled(area, radius, theme::BASE.gamma_multiply(0.62));
        }
        if !look.chosen {
            let color = if hovered { Color32::from_white_alpha(120) } else { Color32::from_black_alpha(160) };
            painter.rect_stroke(area, radius, Stroke::new(1.0, color), StrokeKind::Inside);
            return;
        }
        painter.rect_stroke(area, radius, Stroke::new(2.0, theme::YELLOW), StrokeKind::Inside);
        if area.width() < 28.0 {
            return;
        }
        let ends = [(area.left(), 1.0, look.start.is_some()), (area.right(), -1.0, true)];
        for (x, sign, _) in ends.into_iter().filter(|(.., can_drag)| *can_drag) {
            let bar = Rect::from_two_pos(pos2(x, area.top()), pos2(x + sign * 7.0, area.bottom()));
            painter.rect_filled(bar, radius, theme::YELLOW);
            let middle = pos2(x + sign * 3.5, area.center().y);
            painter.vline(middle.x, Rangef::new(middle.y - 6.0, middle.y + 6.0), Stroke::new(1.5, theme::BASE));
        }
    }

    fn press_clip(&mut self, clip: Clip, modifiers: egui::Modifiers) {
        let pick = match clip {
            Clip::Shot(id) => {
                self.pick = None;
                if let Some(index) = self.document.items.iter().position(|item| item.id == id) {
                    self.press_item(index, modifiers);
                }
                self.follow_pick();
                return;
            }
            Clip::Layer(id) => Pick::Layer(id),
            Clip::Sound(id) => Pick::Sound(id),
            Clip::Title(index) => Pick::Title(index),
        };
        self.pick = Some(pick);
        self.follow_pick();
    }

    /// 所有軌道上的片段。
    pub(super) fn tracks(&mut self, ui: &mut Ui, scale: Scale, plan: &Plan) {
        let body = ui.max_rect();
        let rows = self.timeline.rows.clone();
        for row in &rows {
            let color = theme::RAISED.gamma_multiply(if row.empty { 0.3 } else { 0.55 });
            ui.painter().rect_filled(row.area, 4.0, color);
            if row.empty {
                self.paint_empty(ui, *row);
            }
        }
        let row = |lane: Lane| rows.iter().find(|row| row.lane == lane).map(|row| row.area);
        if let Some(area) = row(Lane::Main) {
            self.main_track(ui, area, scale, plan);
        }
        for cover in self.document.covers.clone() {
            if let Some(area) = row(Lane::Cover(cover.layer.track)) {
                self.cover_clip(ui, area, scale, &cover);
            }
        }
        let rows_of_titles = title_rows(&self.document);
        for (index, lane) in rows_of_titles.into_iter().enumerate() {
            if let Some(area) = row(Lane::Titles(lane)) {
                self.title_clip(ui, area, scale, index, plan);
            }
        }
        for song in self.document.songs.clone() {
            if let Some(area) = row(Lane::Music(song.sound.track)) {
                self.song_clip(ui, area, scale, song.id, &song.sound);
            }
        }
        // 影片結束之後的都不會輸出。
        let end = scale.x(plan.total());
        if plan.total() > 0.0 && end < body.right() {
            let after = Rect::from_min_max(pos2(end.max(body.left()), body.top()), body.max);
            ui.painter().rect_filled(after, 0.0, Color32::from_black_alpha(95));
            ui.painter().vline(end, body.y_range(), Stroke::new(1.0, theme::CORAL.gamma_multiply(0.8)));
        }
    }

    /// 空的軌道寫上可以放什麼。
    fn paint_empty(&mut self, ui: &Ui, row: Row) {
        let first = !self.timeline.rows.iter().any(|other| {
            !other.empty && std::mem::discriminant(&other.lane) == std::mem::discriminant(&row.lane)
        });
        let text = match row.lane {
            _ if !first => return,
            Lane::Titles(_) => "按左邊的＋加入標題",
            Lane::Cover(_) => "把照片或影片拖到這裡，疊在主畫面上",
            Lane::Main => "把照片或影片拖進視窗，會依序排在這裡",
            Lane::Music(_) => "從音樂素材庫把歌曲拖到這裡，或把音樂檔拖進視窗",
        };
        let place = row.area.left_center() + vec2(12.0, 0.0);
        let color = theme::WEAK.gamma_multiply(0.75);
        ui.painter().text(place, Align2::LEFT_CENTER, text, FontId::proportional(12.0), color);
    }

    fn main_track(&mut self, ui: &mut Ui, row: Rect, scale: Scale, plan: &Plan) {
        let holds = plan.score.holds();
        let clip_area = ui.clip_rect();
        for (place, (index, span, used)) in plan.places().enumerate() {
            let area = scale.span(span.start, span.end, row).shrink2(vec2(0.5, 0.0));
            if area.right() < clip_area.left() - 10.0 {
                continue;
            }
            if area.left() > clip_area.right() + 10.0 {
                break;
            }
            let Some(item) = self.document.items.get(index).cloned() else {
                break;
            };
            let chosen = self.pick.is_none() && self.selected.contains(&index);
            let name = format!("{}. {}", index + 1, item.media.name);
            let label = format!("主畫面 {name}");
            // 第一張照片前面沒有切點可以移。
            let start = if item.shot.footage.is_some() { Some(SKIP) } else { (place > 0).then_some(CUT) };
            let look = Look { name: &name, label, color: theme::SHOT, chosen, faint: !used, start };
            let Some(response) = self.clip(ui, Clip::Shot(item.id), area, scale, &look) else {
                continue;
            };
            let painter = ui.painter();
            paint_film(painter, area.shrink2(vec2(0.0, 2.0)), &item.media, |x| {
                let footage = item.shot.footage?;
                self.films.get(&item.media.path, footage.start + scale.time(x) - span.start)
            });
            let loud = item.shot.footage.filter(|footage| footage.loudness() > 0.0);
            if let (Some(footage), Some(peaks)) = (loud, self.studio.peaks(&item.shot.path)) {
                let wave = Rect::from_min_max(pos2(area.left(), area.bottom() - 20.0), area.max);
                painter.rect_filled(wave, 0.0, Color32::from_black_alpha(120));
                let source = |time: f64| footage.start + time - span.start;
                paint_wave(painter, wave.shrink(2.0), scale, peaks, source, |_| footage.volume, theme::WAVE);
            }
            let review = item.needs_review();
            if area.width() > 44.0 {
                let color = if review { theme::WARN } else { Color32::WHITE };
                let text = if review { format!("⚠ {name}") } else { name.clone() };
                tag(painter, area, None, &text, color);
                // 沒有音樂或固定節奏時不對拍，寫幾拍沒有意義。
                let on_beats = plan.score.follows && !self.document.setup.uniform;
                let length = match (item.shot.seconds, holds.get(place)) {
                    (None, Some(hold)) if on_beats => format!("{hold} 拍"),
                    _ => format!("{:.2} 秒", span.end - span.start),
                };
                let text = line(painter, &length, 10.5, Color32::WHITE, area.width() - 12.0);
                let corner = area.right_bottom() - text.size() - vec2(if chosen { 11.0 } else { 6.0 }, 4.0);
                painter.rect_filled(Rect::from_min_size(corner, text.size()).expand2(vec2(3.0, 1.0)), 3.0, Color32::from_black_alpha(150));
                painter.galley(corner, text, Color32::WHITE);
            } else if review {
                painter.circle_filled(area.center_top() + vec2(0.0, 7.0), 3.5, theme::WARN);
            }
            self.frame_clip(ui, area, &look, response.hovered());
            let when = format!("{} → {}（{:.2} 秒）", clock(span.start), clock(span.end), span.end - span.start);
            let about = format!("{name}\n{}", if used { when } else { "音樂不夠長，這一段不會輸出".into() });
            self.about_clip(ui, response, about, Clip::Shot(item.id));
        }
    }

    fn cover_clip(&mut self, ui: &mut Ui, row: Rect, scale: Scale, cover: &crate::model::Cover) {
        let layer = &cover.layer;
        let area = scale.span(layer.at, cover.end(), row).shrink2(vec2(0.5, 0.0));
        let look = Look {
            name: &cover.media.name,
            label: format!("子畫面 {}", cover.media.name),
            color: theme::COVER,
            chosen: self.pick == Some(Pick::Layer(cover.id)),
            faint: false,
            start: Some(TRIM),
        };
        let Some(response) = self.clip(ui, Clip::Layer(cover.id), area, scale, &look) else {
            return;
        };
        let painter = ui.painter();
        let first = layer.footage.and_then(|footage| self.films.get(&cover.media.path, footage.start));
        // 縮圖只放開頭一張，其餘留著紫色，一眼就看得出和主畫面不同。
        let (picture, _) = fit(Rect::from_min_size(area.min + vec2(2.0, 2.0), egui::Vec2::splat(area.height() - 4.0)), cover.media.size);
        painter.with_clip_rect(area.intersect(painter.clip_rect())).image(first.unwrap_or(cover.media.thumbnail.id()), picture, WHOLE, Color32::WHITE);
        let loud = layer.footage.filter(|footage| footage.loudness() > 0.0);
        if let (Some(footage), Some(peaks)) = (loud, self.studio.peaks(&layer.path)) {
            let wave = Rect::from_min_max(pos2(area.left() + area.height(), area.top() + 4.0), area.max - vec2(2.0, 4.0));
            let source = |time: f64| footage.start + time - layer.at;
            paint_wave(painter, wave, scale, peaks, source, |_| footage.volume, theme::WAVE);
        }
        let text = Rect::from_min_max(pos2(area.left() + area.height() - 2.0, area.top()), area.max);
        tag(painter, text, None, look.name, Color32::WHITE);
        self.frame_clip(ui, area, &look, response.hovered());
        let about = format!("{}\n{} → {}（{:.2} 秒）", look.name, clock(layer.at), clock(cover.end()), layer.length);
        self.about_clip(ui, response, about, Clip::Layer(cover.id));
    }

    fn title_clip(&mut self, ui: &mut Ui, row: Rect, scale: Scale, index: usize, plan: &Plan) {
        let Some(title) = self.document.setup.texts.titles.get(index).cloned() else {
            return;
        };
        let end = if title.seconds > 0.0 { title.end() } else { plan.total().max(title.at + 1.0) };
        let area = scale.span(title.at, end, row).shrink2(vec2(0.5, 0.0));
        let text = title.text.lines().next().unwrap_or_default().trim();
        let name = if text.is_empty() { "（空白標題）" } else { text };
        let look = Look {
            name,
            label: format!("標題 {name}"),
            color: theme::TITLE,
            chosen: self.pick == Some(Pick::Title(index)),
            faint: !title.style.on,
            start: Some(TRIM),
        };
        let Some(response) = self.clip(ui, Clip::Title(index), area, scale, &look) else {
            return;
        };
        let painter = ui.painter();
        let text = line(painter, name, 12.0, Color32::WHITE, area.width() - 20.0);
        painter.galley(pos2(area.left() + 10.0, area.center().y - text.size().y / 2.0), text, Color32::WHITE);
        self.frame_clip(ui, area, &look, response.hovered());
        if response.double_clicked() {
            (self.tab, self.settings.inspector_open) = (Tab::Text, true);
            self.focus_title = true;
        }
        let about = format!("{name}\n{} → {}", clock(title.at), clock(end));
        self.about_clip(ui, response, about, Clip::Title(index));
    }

    fn song_clip(&mut self, ui: &mut Ui, row: Rect, scale: Scale, id: u64, sound: &Sound) {
        let area = scale.span(sound.at, sound.end(), row).shrink2(vec2(0.5, 0.0));
        let look = Look {
            name: &sound.title,
            label: format!("音樂 {}", sound.title),
            color: theme::MUSIC,
            chosen: self.pick == Some(Pick::Sound(id)),
            faint: sound.mute,
            start: Some(TRIM),
        };
        let Some(response) = self.clip(ui, Clip::Sound(id), area, scale, &look) else {
            return;
        };
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let wave = area.shrink2(vec2(1.0, 4.0));
        match self.studio.peaks(&sound.path) {
            Some(peaks) => {
                let source = |time: f64| sound.range.0 + time - sound.at;
                let (at, fade, length) = (sound.at, sound.fading(), sound.seconds());
                let gain = |time: f64| sound.volume * mirrorbeat::audio::fade_gain(time - at, fade, length);
                paint_wave(&painter, wave, scale, peaks, source, gain, theme::WAVE);
            }
            None => {
                let text = if self.ffmpeg.is_some() { "讀取波形中…" } else { "安裝 FFmpeg 之後才能播放" };
                let place = pos2(area.left().max(ui.clip_rect().left()) + 12.0, area.bottom() - 6.0);
                painter.text(place, Align2::LEFT_BOTTOM, text, FontId::proportional(11.0), theme::WEAK);
            }
        }
        // 只畫照片真的會跟的，一眼就看得出節拍來自哪一首。
        if self.document.setup.guides(sound) {
            self.paint_beats(&painter, area.bottom() - 6.0..=area.bottom() - 1.0, scale, &sound.beats());
        }
        // 淡入與淡出的斜邊。加起來比整段長時會等比縮短，和播放、輸出一樣。
        let fade = mirrorbeat::audio::fade_lengths(sound.fading(), sound.seconds());
        let shade = Color32::from_black_alpha(130);
        let x = |time: f64| scale.x(time).clamp(area.left(), area.right());
        let (fade_in, fade_out) = (x(sound.at + fade.0), x(sound.end() - fade.1));
        for (edge, inner, seconds) in [(area.left(), fade_in, fade.0), (area.right(), fade_out, fade.1)] {
            if seconds > 0.0 {
                let corner = [pos2(edge, area.top()), pos2(inner, area.top()), pos2(edge, area.bottom())];
                painter.add(Shape::convex_polygon(corner.to_vec(), shade, Stroke::NONE));
                painter.line_segment([corner[2], corner[1]], Stroke::new(1.2, Color32::from_white_alpha(150)));
            }
        }
        // 名稱跟著捲動，很長的歌捲到中間也看得到是哪一首。
        let left = area.left().max(ui.clip_rect().left());
        let state = if self.studio.is_analysing(&sound.path) { "　分析拍點中…" } else { "" };
        let handles = look.chosen && area.width() > 60.0;
        // 上緣留給淡入淡出的圓點，才不會蓋住字。
        let inset = vec2(if look.chosen { 5.0 } else { 0.0 }, if handles { 12.0 } else { 0.0 });
        let name = Rect::from_min_max(pos2(left, area.top()) + inset, area.max);
        tag(&painter, name, Some(Icon::Music), &format!("{}{state}", sound.title), Color32::WHITE);
        self.frame_clip(ui, area, &look, response.hovered());
        if handles {
            for (part, x, name) in [(Part::FadeIn, fade_in, "淡入"), (Part::FadeOut, fade_out, "淡出")] {
                let inside = x.clamp(area.left() + 13.0, area.right() - 13.0);
                let place = Rect::from_center_size(pos2(inside, area.top() + 6.0), vec2(14.0, 12.0));
                let handle = ui.interact(place, ui.scope_id().with((id, part)), Sense::click_and_drag());
                handle.widget_info(|| WidgetInfo::labeled(Role::Slider, true, format!("{}的{name}", look.label)));
                let color = if handle.hovered() { Color32::WHITE } else { theme::YELLOW };
                ui.painter().circle(place.center(), 4.5, color, Stroke::new(1.2, theme::BASE));
                let origin = ui.input(|input| input.pointer.press_origin()).map(|pointer| scale.time(pointer.x));
                if let Some(from) = origin.filter(|_| handle.drag_started_by(PointerButton::Primary)) {
                    self.begin(Clip::Sound(id), part, from);
                }
                handle.on_hover_cursor(CursorIcon::ResizeHorizontal).on_hover_text(format!("左右拖曳調整{name}"));
            }
        }
        if response.double_clicked() {
            self.trim_again(id);
        }
        let (start, end) = sound.range;
        let about = format!(
            "{}\n影片 {} → {}\n原曲 {} → {}（{:.2} 秒）\n雙擊可以在整首的波形上重新框選",
            sound.title, clock(sound.at), clock(sound.end()), clock(start), clock(end), end - start,
        );
        self.about_clip(ui, response, about, Clip::Sound(id));
    }

    /// 提示與右鍵選單。
    fn about_clip(&mut self, ui: &Ui, response: Response, about: String, clip: Clip) {
        let busy = self.timeline.is_dragging() || DragAndDrop::has_any_payload(ui.ctx());
        let response = if busy { response } else { response.on_hover_text_at_pointer(about) };
        response.context_menu(|ui| self.clip_menu(ui, clip));
    }

    fn clip_menu(&mut self, ui: &mut Ui, clip: Clip) {
        let split = egui::Button::new("從播放位置分割").shortcut_text("S");
        if ui.add_enabled(self.can_split(), split).clicked() {
            self.split();
        }
        match clip {
            Clip::Shot(_) => {
                ui.separator();
                if ui.button("疊在主畫面上").on_hover_text("移到子畫面軌").clicked() {
                    let (plan, index) = (self.plan(), self.current);
                    let at = plan.span(index).map_or(0.0, |(span, _)| span.start);
                    self.selected_to_covers(at, 0, false);
                }
                ui.separator();
                self.photo_menu(ui);
                return;
            }
            Clip::Layer(id) => {
                if ui.button("移到主畫面").clicked() {
                    self.cover_to_main(id, None);
                }
            }
            Clip::Sound(id) => {
                if ui.button("重新選取片段…").clicked() {
                    self.trim_again(id);
                }
                if let Some(song) = self.document.song_mut(id) {
                    ui.checkbox(&mut song.sound.mute, "靜音");
                    ui.checkbox(&mut song.sound.leads, "畫面跟著這首的節拍");
                }
            }
            Clip::Title(_) => {}
        }
        ui.separator();
        if ui.add(egui::Button::new("移除").shortcut_text("Delete")).clicked() {
            self.remove_picked();
        }
    }
}

