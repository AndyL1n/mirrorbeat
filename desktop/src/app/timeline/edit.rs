//! 在時間軸上動手剪輯：搬動、裁切、分割、移除，以及把素材拖進來。
//!
//! 拖曳時一律從按下那一刻的內容重算，不會一格一格累積誤差，放開才算完成一步。

use super::{Lane, Scale, SNAP};
use crate::{
    app::{
        inspector::{Tab, PINNED},
        photos::Moving,
        App, Pick,
    },
    model::{Cover, Document, Item, Media, Plan, Song},
    tasks, theme,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, DragAndDrop, FontId, Key, Modifiers, Rect, Stroke, StrokeKind, Ui};
use mirrorbeat::{
    audio::fade_lengths,
    overlay::Title,
    project::{Footage, Layer, Origin, Shot, Sound},
    score::SHORTEST,
};
use std::{ops::Range, sync::Arc};

/// 照片疊在主畫面上時預設放多久。
const PHOTO: f64 = 2.0;
/// 比這短的音樂多半是音效，照片不跟著它換。
const EFFECT: f64 = 10.0;

/// 時間軸上的一個片段。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Clip {
    /// 主畫面的片段。
    Shot(u64),
    Layer(u64),
    Sound(u64),
    Title(usize),
}

/// 抓著片段的哪裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Body,
    Start,
    End,
    FadeIn,
    FadeOut,
}

pub(super) struct Gesture {
    clip: Clip,
    pub part: Part,
    /// 按下時滑鼠指著第幾秒。
    from: f64,
    /// 開始拖曳前的內容與時間表。
    pub before: Document,
    plan: Arc<Plan>,
    /// 可以吸住的時刻。
    targets: Vec<f64>,
}

/// 滑鼠現在指著哪裡。
#[derive(Clone, Copy)]
struct Aim {
    time: f64,
    lane: Option<Lane>,
    /// 按著 Alt：不吸附、不對拍。
    free: bool,
    /// 離多少秒以內會吸住。
    reach: f64,
}

/// 可以放在任何時刻的片段佔了哪一段時間。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Block {
    at: f64,
    length: f64,
    /// 開頭與結尾各還能拉長幾秒。
    room: (f64, f64),
    /// 一直顯示到影片結尾的標題：畫出來的終點不是它自己的，不能拿來對齊。
    open: bool,
}

impl Block {
    fn of(document: &Document, clip: Clip) -> Option<Self> {
        const FREE: f64 = 86_400.0;
        match clip {
            Clip::Shot(_) => None,
            Clip::Layer(id) => {
                let layer = &document.cover(id)?.layer;
                let room = layer.footage.map_or((FREE, FREE), |footage| (footage.start, footage.rest() - layer.length));
                Some(Self { at: layer.at, length: layer.length, room, open: false })
            }
            Clip::Sound(id) => {
                let sound = &document.song(id)?.sound;
                let whole = sound.length.unwrap_or(sound.range.1).max(sound.range.1);
                let room = (sound.range.0, whole - sound.range.1);
                Some(Self { at: sound.at, length: sound.seconds(), room, open: false })
            }
            Clip::Title(index) => {
                let title = document.setup.texts.titles.get(index)?;
                let total = document.plan().total().max(title.at + 1.0);
                let open = title.seconds <= 0.0;
                let length = if open { total - title.at } else { title.seconds };
                Some(Self { at: title.at, length, room: (FREE, FREE), open })
            }
        }
    }

    fn end(&self) -> f64 {
        self.at + self.length
    }

    /// 可以拿來對齊的邊緣。
    fn edges(&self) -> Vec<f64> {
        if self.open { vec![self.at] } else { vec![self.at, self.end()] }
    }

    /// 開頭移到 at，結尾不動。
    fn start_at(self, at: f64) -> Self {
        let at = at.max(self.at - self.room.0).max(0.0).min(self.end() - SHORTEST);
        Self { at, length: self.end() - at, ..self }
    }

    /// 結尾移到 end，開頭不動。
    fn end_at(self, end: f64) -> Self {
        let length = (end - self.at).min(self.length + self.room.1).max(SHORTEST);
        Self { length, ..self }
    }
}

/// 從素材庫拖過來的一首歌或一個片段。
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Dragged {
    pub track: String,
    pub clip: Option<String>,
    pub title: String,
    pub length: f64,
}

/// 離 edges 最近的吸附點：要移動多少，以及吸在哪一刻。
pub(super) fn snap(targets: &[f64], edges: &[f64], reach: f64) -> Option<(f64, f64)> {
    let pairs = targets.iter().flat_map(|&target| edges.iter().map(move |&edge| (target - edge, target)));
    pairs.filter(|(shift, _)| shift.abs() <= reach).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// 疊在主畫面上時的位置與大小：放在正中央，最多佔畫面的六成。
fn new_layer(document: &Document, media: &Media, footage: Option<Footage>, at: f64, length: f64) -> Layer {
    let (canvas, size) = (document.setup.canvas, media.size);
    let shape = f64::from(size.width) / f64::from(size.height);
    let frame = f64::from(canvas.width) / f64::from(canvas.height);
    Layer {
        path: media.path.to_path_buf(),
        name: media.name.clone(),
        footage,
        track: 0,
        at,
        length,
        x: 0.5,
        y: 0.5,
        width: 0.6 * (shape / frame).min(1.0),
        origin: None,
    }
}

impl App {
    // ------------------------------------------------------------ 拖曳

    pub(super) fn begin(&mut self, clip: Clip, part: Part, from: f64) {
        let plan = self.plan();
        let targets = self.targets(Some(clip), &plan, true);
        self.timeline.gesture = Some(Gesture { clip, part, from, before: self.document.clone(), plan, targets });
    }

    /// 拖曳 moving 時可以吸住的時刻：開頭、播放頭、切點、拍點與其他片段的邊緣。
    fn targets(&self, moving: Option<Clip>, plan: &Plan, beats: bool) -> Vec<f64> {
        let mut targets = self.cuts(moving, plan, beats);
        targets.push(self.player.position());
        targets
    }

    /// 同上，但不含播放頭；拉動播放頭時也用它。
    pub(super) fn cuts(&self, moving: Option<Clip>, plan: &Plan, beats: bool) -> Vec<f64> {
        let mut targets = vec![0.0];
        let leads = matches!(moving, Some(Clip::Sound(id)) if self.document.song(id).is_some_and(|song| self.document.guides(song)));
        if !leads {
            // 照片跟著它換的音樂一搬動，切點和拍點就跟著動，不能拿來對齊。
            targets.extend(plan.score.spans.iter().map(|span| span.end));
            targets.extend(plan.score.beats.iter().filter(|_| beats));
        }
        let songs = self.document.songs.iter().map(|song| Clip::Sound(song.id));
        let covers = self.document.covers.iter().map(|cover| Clip::Layer(cover.id));
        let titles = (0..self.document.setup.texts.titles.len()).map(Clip::Title);
        for clip in songs.chain(covers).chain(titles).filter(|clip| Some(*clip) != moving) {
            if let Some(block) = Block::of(&self.document, clip) {
                targets.extend(block.edges());
            }
        }
        targets
    }

    fn aim(&mut self, ui: &Ui, scale: Scale) -> Option<Aim> {
        let (pointer, free) = ui.input(|input| (input.pointer.latest_pos(), input.modifiers.alt));
        let pointer = pointer?;
        let area = self.timeline.area;
        if area.expand(40.0).contains(pointer) {
            // 拖到左右邊緣就跟著捲；正在顯示整條的話，放開之後會再縮放到剛好放滿。
            let pull = (pointer.x - area.right() + 24.0).max(0.0) + (pointer.x - area.left() - 24.0).min(0.0);
            if pull != 0.0 {
                self.timeline.left = (self.timeline.left + f64::from(pull * 0.25 / scale.zoom)).max(0.0);
                ui.ctx().request_repaint();
            }
        }
        Some(Aim {
            time: scale.time(pointer.x),
            lane: self.timeline.row_at(pointer).map(|row| row.lane),
            free,
            reach: if self.timeline.snap && !free { f64::from(SNAP / scale.zoom) } else { 0.0 },
        })
    }

    /// 正在拖曳片段或它的兩端。
    pub(super) fn drag_clip(&mut self, ui: &Ui, scale: Scale) {
        let Some(gesture) = self.timeline.gesture.take() else {
            return;
        };
        self.timeline.line = None;
        let (down, cancel, copy) =
            ui.input(|input| (input.pointer.primary_down(), input.key_pressed(Key::Escape), input.modifiers.command));
        if cancel {
            self.document = gesture.before;
            return;
        }
        let mut slot = None;
        if let Some(aim) = self.aim(ui, scale) {
            if let Clip::Shot(id) = gesture.clip {
                self.trim_shot(&gesture, id, aim);
            } else if let (Clip::Layer(id), Part::Body, Some(Lane::Main)) = (gesture.clip, gesture.part, aim.lane) {
                // 拖到主畫面上：先標出會插到哪裡，放開才真的搬過去。
                let original = gesture.before.cover(id).map(|cover| cover.layer.clone());
                if let (Some(cover), Some(original)) = (self.document.cover_mut(id), original) {
                    cover.layer = original;
                }
                slot = Some((id, self.slot_at(aim.time)));
            } else {
                self.move_block(&gesture, aim);
            }
        }
        if let Some((_, slot)) = slot {
            self.paint_slot(ui, scale, slot, if copy { "放回主畫面（保留子畫面）" } else { "放回主畫面（按住 Ctrl 可以保留子畫面）" });
        }
        if let Some(time) = self.timeline.line {
            ui.painter().vline(scale.x(time), ui.max_rect().y_range(), Stroke::new(1.5, theme::YELLOW));
        }
        if down {
            self.timeline.gesture = Some(gesture);
            return;
        }
        if let Some((id, slot)) = slot {
            self.return_cover(id, Some(slot), copy);
        }
        if gesture.before.setup.fit && !self.document.setup.fit {
            self.say(PINNED); // 放開才算數，拖到一半還可以取消。
        }
        self.document.close_gaps();
        self.timeline.line = None;
    }

    /// 裁切主畫面的片段。預設以拍為單位；按住 Alt 就是自訂秒數。
    fn trim_shot(&mut self, gesture: &Gesture, id: u64, aim: Aim) -> Option<()> {
        self.document.items.clone_from(&gesture.before.items);
        self.document.setup.fit = gesture.before.setup.fit;
        let places: Vec<_> = gesture.plan.places().collect();
        let index = gesture.before.items.iter().position(|item| item.id == id)?;
        let place = places.iter().position(|(known, ..)| *known == index)?;
        let (span, score) = (places[place].1, &gesture.plan.score);
        let shift = aim.time - gesture.from;
        let beat = |time: f64| score.beats_until(time).round() as i64;
        let from = |place: usize| if place == 0 { score.first } else { beat(places[place].1.start) };
        // 從 start 開始放的影片，在哪一拍之前一定還有畫面。
        let last_beat = |start: f64, footage: Footage| score.beats_until(start + footage.rest()) + 1e-6;
        let tidy = |seconds: f64| (seconds * 100.0).round() / 100.0;
        let old = &gesture.before.items[index].shot;
        let mut changes: Vec<(usize, Shot)> = Vec::new();
        let footage = old.footage.filter(|_| gesture.part == Part::Start);
        if let Some(footage) = footage {
            // 影片的開頭：換成從影片的別的地方開始，後面的片段跟著往前或往後。
            let start = (footage.start + shift).max(0.0).min(footage.length - SHORTEST);
            let moved = start - footage.start;
            let mut shot = Shot { footage: Some(Footage { start, ..footage }), ..old.clone() };
            if let Some(seconds) = shot.seconds {
                shot.seconds = Some(tidy((seconds - moved).max(SHORTEST)));
            } else if shot.hold > 0 {
                let beats = score.beats_until(span.start + moved) - score.beats_until(span.start);
                shot.hold = (i64::from(shot.hold) - beats.round() as i64).max(1) as u32;
            }
            changes.push((index, shot));
        } else if gesture.part == Part::Start {
            // 照片的開頭：移動和前一段之間的切點，後面的都不動。
            let before = place.checked_sub(1)?;
            let (previous, first) = (places[before].0, places[before].1);
            let cut = span.start + shift;
            let mut pair = [gesture.before.items[previous].shot.clone(), old.clone()];
            // 前一段是影片時，播完就沒有畫面了，切點不能再往後。
            let film = pair[0].footage;
            if aim.free {
                let latest = film.map_or(f64::MAX, |footage| first.start + footage.rest());
                let cut = cut.max(first.start + SHORTEST).min(span.end - SHORTEST).min(latest);
                pair[0].seconds = Some(tidy(cut - first.start));
                pair[1].seconds = Some(tidy(span.end - first.start) - tidy(cut - first.start));
            } else {
                let latest = film.map_or(i64::MAX, |footage| last_beat(first.start, footage).floor() as i64);
                let (low, high) = (from(before) + 1, (beat(span.end) - 1).min(latest));
                if low > high {
                    return None;
                }
                let cut = beat(cut).max(low).min(high);
                let holds = [cut - from(before), beat(span.end) - cut];
                for (shot, hold) in pair.iter_mut().zip(holds) {
                    (shot.hold, shot.seconds) = (hold as u32, None);
                }
            }
            changes.extend([previous, index].into_iter().zip(pair));
        } else if aim.free {
            let longest = old.footage.map_or(3600.0, |footage| footage.rest());
            let seconds = tidy((span.end + shift - span.start).max(SHORTEST).min(longest));
            changes.push((index, Shot { seconds: Some(seconds), ..old.clone() }));
        } else {
            // 影片拉到播完為止。固定節奏的最後一拍可以只放一部分，拍點對齊的切點一定要在拍點上。
            let longest = old.footage.map_or(i64::MAX, |footage| {
                let last = last_beat(span.start, footage);
                let last = if gesture.before.setup.uniform { (last - 2e-6).ceil() } else { last.floor() };
                last as i64 - from(place)
            });
            let hold = (beat(span.end + shift) - from(place)).min(longest).max(1);
            changes.push((index, Shot { hold: hold as u32, seconds: None, ..old.clone() }));
        }
        if shift.abs() < 1e-9 {
            return None;
        }
        // 鋪滿整首時先把其他片段固定在現在的長度，只有正在拖的這個會變。
        self.document.fix_holds(&gesture.plan);
        for (index, shot) in changes {
            self.document.items[index].shot = shot;
        }
        Some(())
    }

    /// 搬動或裁切音樂、子畫面與標題。
    fn move_block(&mut self, gesture: &Gesture, aim: Aim) -> Option<()> {
        let old = Block::of(&gesture.before, gesture.clip)?;
        let shift = aim.time - gesture.from;
        let new = match gesture.part {
            Part::Body => {
                let at = (old.at + shift).max(0.0);
                let snapped = snap(&gesture.targets, &Block { at, ..old }.edges(), aim.reach);
                self.timeline.line = snapped.map(|(_, line)| line);
                Block { at: (at + snapped.map_or(0.0, |(shift, _)| shift)).max(0.0), ..old }
            }
            Part::Start | Part::End => {
                let start = gesture.part == Part::Start;
                let edge = if start { old.at } else { old.end() } + shift;
                let snapped = snap(&gesture.targets, &[edge], aim.reach);
                let edge = edge + snapped.map_or(0.0, |(shift, _)| shift);
                let new = if start { old.start_at(edge) } else { old.end_at(edge) };
                let reached = if start { new.at } else { new.end() };
                self.timeline.line = snapped.map(|(_, line)| line).filter(|line| (line - reached).abs() < 1e-6);
                new
            }
            Part::FadeIn | Part::FadeOut => {
                let Clip::Sound(id) = gesture.clip else {
                    return None;
                };
                // 把手畫在實際淡化的位置；原本關閉的話就從 0 開始，不會連另一邊留著的秒數一起打開。
                // 淡入和淡出不能重疊，碰到對方就停。
                let (fade_in, fade_out) = fade_lengths(gesture.before.song(id)?.sound.fading(), old.length);
                let sound = &mut self.document.song_mut(id)?.sound;
                let most = |other: f64| (old.length - other).clamp(0.0, 60.0);
                sound.fade = if gesture.part == Part::FadeIn {
                    ((fade_in + shift).max(0.0).min(most(fade_out)), fade_out)
                } else {
                    (fade_in, (fade_out - shift).max(0.0).min(most(fade_in)))
                };
                sound.fade_on = sound.fade != (0.0, 0.0);
                return Some(());
            }
        };
        let times = (new.at, new.end());
        let moved = new.at - old.at;
        let trimmed = if gesture.part == Part::Start { moved } else { 0.0 };
        match gesture.clip {
            Clip::Sound(id) => {
                let mut sound = gesture.before.song(id)?.sound.clone();
                sound.at = new.at;
                sound.range.0 += trimmed;
                sound.range.1 = sound.range.0 + new.length;
                sound.fade = fade_lengths(sound.fade, new.length); // 裁得比淡入淡出還短時跟著縮短。
                let wanted = match aim.lane {
                    Some(Lane::Music(track)) if gesture.part == Part::Body => track,
                    _ => sound.track,
                };
                sound.track = self.document.free_music_track(wanted, times, Some(id));
                let from = gesture.before.song(id)?.sound.track;
                self.document.place_song(id, sound, from, gesture.before.setup.beat_track);
            }
            Clip::Layer(id) => {
                let mut layer = gesture.before.cover(id)?.layer.clone();
                (layer.at, layer.length) = (new.at, new.length);
                if let Some(footage) = &mut layer.footage {
                    footage.start += trimmed;
                }
                let wanted = match aim.lane {
                    Some(Lane::Cover(track)) if gesture.part == Part::Body => track,
                    _ => layer.track,
                };
                layer.track = self.document.free_cover_track(wanted, times, Some(id));
                self.document.cover_mut(id)?.layer = layer;
            }
            Clip::Title(index) => {
                let original = gesture.before.setup.texts.titles.get(index)?;
                let title = self.document.titles_mut().get_mut(index)?;
                title.at = new.at;
                // 一直顯示到結尾的標題，只有拖了結尾才變成固定的長度。
                let open = original.seconds <= 0.0 && gesture.part != Part::End;
                title.seconds = if open { 0.0 } else { new.length };
            }
            Clip::Shot(_) => {}
        }
        Some(())
    }

    // ------------------------------------------------------------ 拖進來

    /// 放在主畫面的 time 這裡時，會排在第幾個片段前面。
    fn slot_at(&mut self, time: f64) -> usize {
        let plan = self.plan();
        let mut places = plan.places();
        let next = places.find(|(_, span, _)| (span.start + span.end) / 2.0 > time).map(|(index, ..)| index);
        next.or_else(|| plan.places().last().map(|(index, ..)| index + 1)).unwrap_or(self.document.items.len())
    }

    /// 插到第 slot 個片段前面的指示線。
    fn paint_slot(&mut self, ui: &Ui, scale: Scale, slot: usize, text: &str) {
        let plan = self.plan();
        let ahead = plan.places().find(|(index, ..)| *index >= slot).map(|(_, span, _)| span.start);
        let time = ahead.or_else(|| plan.places().last().map(|(_, span, _)| span.end)).unwrap_or(0.0);
        if let Some(row) = self.timeline.rows.iter().find(|row| row.lane == Lane::Main) {
            let (x, rows) = (scale.x(time), row.area.expand2(vec2(0.0, 2.0)).y_range());
            ui.painter().vline(x, rows, Stroke::new(3.0, theme::YELLOW));
            ui.painter().circle_filled(pos2(x, rows.min), 4.0, theme::YELLOW);
            if !text.is_empty() {
                let painter = ui.painter();
                let text = painter.layout_no_wrap(text.into(), FontId::proportional(12.0), Color32::WHITE);
                // 靠近右緣時寫在線的左邊。
                let left = if x + text.size().x + 16.0 > ui.clip_rect().right() { x - text.size().x - 14.0 } else { x + 8.0 };
                let area = Rect::from_min_size(pos2(left, rows.min + 4.0), text.size() + vec2(8.0, 4.0));
                painter.rect_filled(area, 4.0, Color32::from_black_alpha(190));
                painter.galley(area.min + vec2(4.0, 2.0), text, Color32::WHITE);
            }
        }
    }

    fn paint_ghost(ui: &Ui, area: Rect, color: Color32, text: &str) {
        let painter = ui.painter();
        painter.rect_filled(area, 5.0, color.gamma_multiply(0.6));
        painter.rect_stroke(area, 5.0, Stroke::new(1.5, theme::YELLOW), StrokeKind::Inside);
        let corner = area.left_center() + vec2(6.0, 0.0);
        painter.text(corner, Align2::LEFT_CENTER, text, FontId::proportional(12.0), Color32::WHITE);
    }

    /// 從照片清單、主畫面或音樂素材庫拖到軌道上。
    pub(super) fn drop_payload(&mut self, ui: &Ui, scale: Scale, plan: &Plan) {
        let context = ui.ctx();
        let music = DragAndDrop::payload::<Dragged>(context);
        let moving = DragAndDrop::has_payload_of_type::<Moving>(context);
        if music.is_none() && !moving {
            return;
        }
        let inside = ui.input(|input| input.pointer.latest_pos()).is_some_and(|pos| ui.clip_rect().contains(pos));
        let Some(aim) = self.aim(ui, scale).filter(|_| inside) else {
            return;
        };
        let (released, copy) = ui.input(|input| (input.pointer.any_released(), input.modifiers.command));
        self.materials &= !released; // 放在時間軸上，接下來的按鍵就是給時間軸的。
        let targets = self.targets(None, plan, true);
        let settle = |length: f64| {
            let snapped = snap(&targets, &[aim.time, aim.time + length], aim.reach);
            (aim.time + snapped.map_or(0.0, |(shift, _)| shift)).max(0.0)
        };
        let row = |app: &Self, lane: Lane| app.timeline.rows.iter().find(|row| row.lane == lane).map(|row| row.area);
        if let Some(music) = music {
            // 拖到哪裡都放進音樂軌；指著其他軌道就放在最上面那條。
            let wanted = if let Some(Lane::Music(track)) = aim.lane { track } else { 0 };
            let at = settle(music.length);
            let track = self.document.free_music_track(wanted, (at, at + music.length), None);
            if let Some(area) = row(self, Lane::Music(track)) {
                Self::paint_ghost(ui, scale.span(at, at + music.length, area), theme::WAVE, &music.title);
            }
            if released {
                self.drop_music(&music, at, track);
            }
            return;
        }
        if let Some(Lane::Cover(track)) = aim.lane {
            let length: f64 = self.selected.iter().map(|&index| self.cover_length(index, plan)).sum();
            let at = settle(length);
            // 時間重疊的會放到上面的軌道，先畫在真正會去的地方。
            let mut text = if copy { "疊在主畫面上（保留原本的）" } else { "疊在主畫面上（按住 Ctrl 可以保留原本的）" };
            for (_, at, length, track) in self.cover_places(at, track, plan) {
                if let Some(area) = row(self, Lane::Cover(track)) {
                    Self::paint_ghost(ui, scale.span(at, at + length, area), theme::COVER, std::mem::take(&mut text));
                }
            }
            if released {
                self.selected_to_covers(at, track, copy);
            }
        } else if aim.lane == Some(Lane::Main) {
            let slot = self.slot_at(aim.time);
            self.paint_slot(ui, scale, slot, "");
            if released {
                self.drop_selected(slot);
            }
        }
    }

    /// 主畫面的片段移到子畫面時放多久：和原本一樣長。標了不輸出的沒有排時間，就看它自己的設定。
    fn cover_length(&self, index: usize, plan: &Plan) -> f64 {
        let planned = plan.span(index).map(|(span, _)| span.end - span.start);
        let Some(shot) = self.document.items.get(index).map(|item| &item.shot) else {
            return PHOTO;
        };
        let rest = shot.footage.map(|footage| footage.rest());
        let length = planned.or(shot.seconds).or(rest).unwrap_or(PHOTO);
        length.min(rest.unwrap_or(f64::MAX)).max(SHORTEST)
    }

    /// 選取的片段從 at 秒開始一個接一個疊上去時，每個是第幾個、從第幾秒開始、放多久、在哪一條軌道。
    fn cover_places(&self, at: f64, track: u32, plan: &Plan) -> Vec<(usize, f64, f64, u32)> {
        let mut next = at;
        let known = self.selected.iter().filter(|&&index| index < self.document.items.len());
        let place = |&index: &usize| {
            let (at, length) = (next, self.cover_length(index, plan));
            next += length;
            (index, at, length, self.document.free_cover_track(track, (at, next), None))
        };
        known.map(place).collect()
    }

    /// 選取的片段疊到主畫面上，從 at 秒開始一個接一個。copy 是主畫面也留著。
    pub(super) fn selected_to_covers(&mut self, at: f64, track: u32, copy: bool) {
        let plan = self.plan();
        let mut last = None;
        for (index, at, length, track) in self.cover_places(at, track, &plan) {
            let item = &self.document.items[index];
            let Shot { found, whole, hold, seconds, footage, .. } = item.shot;
            let origin = Some(Origin { found, whole, hold, seconds, length });
            let layer = Layer { track, origin, ..new_layer(&self.document, &item.media, footage, at, length) };
            let cover = Cover::new(item.media.clone(), layer);
            last = Some(cover.id);
            self.document.covers.push(cover);
        }
        if !copy {
            self.remove_selected();
        }
        self.document.close_gaps();
        if let Some(id) = last {
            self.pick = Some(Pick::Layer(id));
            self.tab = Tab::Clip;
        }
    }

    /// 子畫面放回主畫面第 slot 個片段前面；None 是接在播放位置那一段的後面。
    pub(in crate::app) fn cover_to_main(&mut self, id: u64, slot: Option<usize>) {
        self.return_cover(id, slot, false);
    }

    /// copy 是子畫面也留著。
    fn return_cover(&mut self, id: u64, slot: Option<usize>, copy: bool) {
        let Some(cover) = self.document.cover(id).cloned() else {
            return;
        };
        if !copy {
            self.document.covers.retain(|cover| cover.id != id);
        }
        let slot = slot.unwrap_or(self.current + 1).min(self.document.items.len());
        // 主體圓與長度照它原本在主畫面上的樣子；一開始就是子畫面的，借用同一個素材的主體圓。
        let same = self.document.items.iter().find(|item| Arc::ptr_eq(&item.media, &cover.media)).map(|item| &item.shot);
        let Layer { path, name, footage, length, origin, .. } = cover.layer;
        let known = origin.map(|origin| (origin.found, origin.whole));
        let (found, whole) = known.or(same.map(|shot| (shot.found, shot.whole))).unwrap_or_default();
        let (hold, seconds) = origin.map_or((0, None), |origin| (origin.hold, origin.seconds));
        let mut shot = Shot { name, footage, found, whole, hold, seconds, ..Shot::new(path) };
        // 影片裁成多長就放多長。照片在子畫面放幾秒和主畫面的節奏無關，仍然照原本的拍數。
        let untouched = origin.is_some_and(|origin| (origin.length - length).abs() < 1e-3);
        if let Some(footage) = footage.filter(|footage| !untouched && length < footage.rest() - 1e-3) {
            (shot.hold, shot.seconds) = (0, Some(length.min(footage.rest())));
        }
        self.document.items.insert(slot, Item::new(cover.media, shot));
        self.document.close_gaps();
        self.select(slot);
        if found.is_none() && !whole {
            self.detect_again(&std::collections::BTreeSet::from([slot]));
        }
    }

    fn drop_music(&mut self, music: &Dragged, at: f64, track: u32) {
        let Some(library) = self.shelf.library.clone() else {
            return;
        };
        match tasks::stored_sound(&library, &music.track, music.clip.as_deref()) {
            Ok(sound) => {
                let place = music.clip.clone().map(|clip| (music.track.clone(), clip));
                self.add_song(sound, place, at, track);
            }
            Err(error) => self.warn("加入音樂", error),
        }
    }

    /// 音樂放上時間軸。短的多半是音效，只有還沒有音樂時照片才跟著它換。
    pub(in crate::app) fn add_song(&mut self, mut sound: Sound, library: Option<(String, String)>, at: f64, track: u32) {
        sound.at = at;
        sound.leads &= sound.seconds() >= EFFECT || !self.document.songs.iter().any(|song| song.sound.leads);
        sound.track = self.document.free_music_track(track, (at, sound.end()), None);
        self.say(format!("已加到時間軸：{}", sound.title));
        let song = Song::new(sound, library);
        self.pick = Some(Pick::Sound(song.id));
        self.tab = Tab::Music;
        let first = self.document.bpm().is_none();
        self.document.songs.push(song);
        if first {
            self.document.sync_step();
        }
    }

    // ------------------------------------------------------------ 分割、移除與加入

    /// 現在按「分割」會切開哪個片段。選了別的軌道就切那一個，否則切播放位置上的主畫面。
    fn splittable(&mut self) -> Option<Clip> {
        let time = self.player.position();
        let (clip, span): (Clip, Range<f64>) = match self.pick {
            Some(pick) => {
                let clip = pick.into();
                let block = Block::of(&self.document, clip)?;
                (clip, block.at..block.end())
            }
            None => {
                let plan = self.plan();
                let index = plan.item_at(time)?;
                // 選到的片段不輸出時，播放頭在別的片段上，不能切到那一個。
                if index != self.current && !self.player.is_playing() {
                    return None;
                }
                let (span, _) = plan.span(index)?;
                (Clip::Shot(self.document.items.get(index)?.id), span.start..span.end)
            }
        };
        (time > span.start + SHORTEST && time < span.end - SHORTEST).then_some(clip)
    }

    pub(in crate::app) fn can_split(&mut self) -> bool {
        self.length() > 0.0 && self.splittable().is_some()
    }

    /// 從播放位置切成兩段。
    pub(in crate::app) fn split(&mut self) {
        let time = self.player.position();
        let Some(clip) = self.splittable() else {
            let plan = self.plan();
            let left_out = self.pick.is_none() && !plan.span(self.current).is_some_and(|(_, used)| used);
            let text = if left_out { "選取的片段不會輸出，不能分割" } else { "播放頭要在片段中間才能分割" };
            self.status = text.into();
            return;
        };
        match clip {
            Clip::Shot(id) => self.split_shot(id, time),
            Clip::Layer(id) => {
                let Some(cover) = self.document.cover_mut(id) else {
                    return;
                };
                let mut second = Cover::new(cover.media.clone(), cover.layer.clone());
                let first = time - cover.layer.at;
                cover.layer.length = first;
                second.layer.at = time;
                second.layer.length -= first;
                if let Some(footage) = &mut second.layer.footage {
                    footage.start += first;
                }
                self.pick = Some(Pick::Layer(second.id));
                self.document.covers.push(second);
            }
            Clip::Sound(id) => {
                let Some(song) = self.document.song_mut(id) else {
                    return;
                };
                let mut second = Song::new(song.sound.clone(), song.library.clone());
                let cut = song.sound.range.0 + time - song.sound.at;
                (song.sound.range.1, song.sound.fade.1) = (cut, 0.0);
                (second.sound.range.0, second.sound.fade.0, second.sound.at) = (cut, 0.0, time);
                for sound in [&mut song.sound, &mut second.sound] {
                    sound.fade = fade_lengths(sound.fade, sound.seconds());
                }
                self.pick = Some(Pick::Sound(second.id));
                self.document.songs.push(second);
            }
            Clip::Title(index) => {
                let titles = self.document.titles_mut();
                let mut second = titles[index].clone();
                let first = time - second.at;
                titles[index].seconds = first;
                second.at = time;
                if second.seconds > 0.0 {
                    second.seconds -= first;
                }
                titles.insert(index + 1, second);
                self.pick = Some(Pick::Title(index + 1));
            }
        }
    }

    /// 主畫面的片段切在最近的拍點上；關掉吸附，或中間沒有拍點，就照播放位置切，兩段都用自訂的秒數。
    fn split_shot(&mut self, id: u64, time: f64) {
        let plan = self.plan();
        let Some(index) = self.document.items.iter().position(|item| item.id == id) else {
            return;
        };
        let Some(place) = plan.places().position(|(known, ..)| known == index) else {
            return;
        };
        let Some((span, _)) = plan.span(index) else {
            return;
        };
        self.pin_lengths(&plan);
        let score = &plan.score;
        let beat = |time: f64| score.beats_until(time).round() as i64;
        let from = if place == 0 { score.first } else { beat(span.start) };
        let (cut, end) = (beat(time), beat(span.end));
        let item = &mut self.document.items[index];
        let mut second = Item::new(item.media.clone(), item.shot.clone());
        let on_beat = self.timeline.snap && item.shot.seconds.is_none() && cut > from && cut < end;
        let at = match usize::try_from(cut).ok().and_then(|cut| score.beats.get(cut)).filter(|_| on_beat) {
            Some(&at) => {
                (item.shot.hold, second.shot.hold) = ((cut - from) as u32, (end - cut) as u32);
                at
            }
            None => {
                (item.shot.seconds, second.shot.seconds) = (Some(time - span.start), Some(span.end - time));
                time
            }
        };
        if let Some(footage) = &mut second.shot.footage {
            footage.start += at - span.start;
        }
        self.document.items.insert(index + 1, second);
        self.select(index + 1);
    }

    /// 移除選取的片段，不管在哪一條軌道。
    pub(in crate::app) fn remove_picked(&mut self) {
        match self.pick.take() {
            Some(Pick::Layer(id)) => self.document.covers.retain(|cover| cover.id != id),
            Some(Pick::Sound(id)) => self.document.songs.retain(|song| song.id != id),
            Some(Pick::Title(index)) => {
                let titles = self.document.titles_mut();
                if index < titles.len() {
                    titles.remove(index);
                }
            }
            None => self.remove_selected(),
        }
        self.document.close_gaps();
    }

    /// 在播放位置加一段標題，並把游標放進文字欄位。
    pub(in crate::app) fn add_title(&mut self) {
        let at = self.player.position();
        let titles = self.document.titles_mut();
        titles.push(Title { text: "標題".into(), at, ..Title::default() });
        self.pick = Some(Pick::Title(titles.len() - 1));
        self.tab = Tab::Text;
        self.settings.inspector_open = true;
        self.focus_title = true;
        self.materials = false;
    }

    /// 選取的片段在復原或刪除之後不見了就取消選取。
    pub(in crate::app) fn check_pick(&mut self) {
        let known = match self.pick {
            None => true,
            Some(Pick::Layer(id)) => self.document.cover(id).is_some(),
            Some(Pick::Sound(id)) => self.document.song(id).is_some(),
            Some(Pick::Title(index)) => index < self.document.setup.texts.titles.len(),
        };
        if !known {
            self.pick = None;
        }
    }

    // ------------------------------------------------------------ 快捷鍵

    /// 不在輸入文字時才會呼叫。
    pub(in crate::app) fn timeline_shortcuts(&mut self, ui: &Ui) {
        let pressed = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::NONE, Key::S) {
            self.step(Self::split);
        }
        if pressed(Modifiers::NONE, Key::T) {
            self.step(Self::add_title);
            // 這個按鍵不能又打進剛出現的文字欄位。
            ui.input_mut(|input| input.events.retain(|event| !matches!(event, egui::Event::Text(_))));
        }
        if pressed(Modifiers::NONE, Key::N) {
            self.timeline.snap = !self.timeline.snap;
        }
        if pressed(Modifiers::NONE, Key::Backslash) {
            self.timeline.whole = true;
        }
        for (key, times) in [(Key::Plus, 1.5), (Key::Equals, 1.5), (Key::Minus, 1.0 / 1.5)] {
            if pressed(Modifiers::NONE, key) {
                self.zoom_timeline(times);
            }
        }
    }

    /// 方向鍵移動播放頭：一次一格，按住 Shift 一次一拍。素材清單在用方向鍵時不會呼叫。
    pub(in crate::app) fn playhead_shortcuts(&mut self, ui: &Ui) {
        let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        let shift = ui.input(|input| input.modifiers.shift);
        let (time, length) = (self.player.position(), self.length());
        for (key, step) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
            if !pressed(key) {
                continue;
            }
            if shift {
                let plan = self.plan();
                let beats = &plan.score.beats;
                let next = if step > 0.0 {
                    beats.iter().copied().find(|&beat| beat > time + 1e-3)
                } else {
                    beats.iter().rev().copied().find(|&beat| beat < time - 1e-3)
                };
                self.seek(next.unwrap_or(if step > 0.0 { length } else { 0.0 }));
            } else {
                self.seek(time + step / f64::from(self.document.setup.fps.max(1)));
            }
        }
        if pressed(Key::Home) {
            self.seek(0.0);
        }
        if pressed(Key::End) {
            self.seek(length);
        }
    }
}

impl From<Pick> for Clip {
    fn from(pick: Pick) -> Self {
        match pick {
            Pick::Layer(id) => Self::Layer(id),
            Pick::Sound(id) => Self::Sound(id),
            Pick::Title(index) => Self::Title(index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_snap_to_the_nearest_target_only() {
        assert_eq!(snap(&[1.0, 2.0], &[1.9, 5.0], 0.2).map(|(_, line)| line), Some(2.0));
        assert_eq!(snap(&[1.0, 2.0], &[1.5], 0.2), None);
        assert_eq!(snap(&[1.0], &[1.0], 0.0), Some((0.0, 1.0)));
    }

    #[test]
    fn blocks_cannot_be_longer_than_the_original() {
        let block = Block { at: 5.0, length: 4.0, room: (2.0, 3.0), open: false };
        assert_eq!(block.start_at(1.0), Block { at: 3.0, length: 6.0, ..block });
        assert_eq!(block.end_at(100.0).length, 7.0);
        assert!((block.start_at(100.0).length - SHORTEST).abs() < 1e-9);
        assert!((block.end_at(0.0).length - SHORTEST).abs() < 1e-9);
    }
}
