//! 上方的兩個預覽：左邊是原圖，用來調整主體圓；右邊是成品，跟著播放位置走。
//!
//! 停著的時候右邊是沒有效果的畫面，方便調整位置；播放或拉動播放頭時和輸出的一模一樣。

use super::{inspector::Tab, layout, wheel, App, Pick};
use crate::{
    frames::{self, Frames, View, Want},
    model::{Cover, Item, Media},
    reels::{self, Reels},
    tasks, theme,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, CursorIcon, FontId, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use mirrorbeat::{
    alignment::{Circle, Size},
    detect::{Found, Method},
    fx::Motion,
    overlay::{self, Kind},
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

const CYAN: Color32 = Color32::from_rgb(0, 229, 255);
const RED: Color32 = Color32::from_rgb(255, 77, 77);
const PINK: Color32 = Color32::from_rgb(255, 79, 163);
const GREEN: Color32 = Color32::from_rgb(50, 215, 75);
/// 靠近中線多少點以內會吸住。以螢幕上的距離計算，預覽放大縮小時手感才一樣。
const SNAP: f32 = 9.0;
/// 預覽用的影片畫格，長邊最多幾個像素。
const PROXY: u32 = 1280;
/// 播放時先準備好後面幾張照片。
const AHEAD: usize = 8;

const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    /// 記住滑鼠與圓心的距離（各自座標系的像素）。
    Subject(Vec2),
    SubjectSize,
    Target(Vec2),
    TargetSize,
    Text(Kind, Vec2),
    Cover(u64, Vec2),
    CoverSize(u64),
}

/// 影片解出來的一格，BGR24，與它的大小。
type Raw = (Arc<Vec<u8>>, Size);

/// 貼圖是照什麼畫的：想看的畫面，與影片解出來的那一格。
type Key = (Want, Option<Arc<Vec<u8>>>);

fn is_same(first: &Key, second: &Key) -> bool {
    first.0 == second.0 && first.1.as_ref().map(Arc::as_ptr) == second.1.as_ref().map(Arc::as_ptr)
}

struct Drawn {
    path: Arc<PathBuf>,
    /// None 是帶著效果的畫面，不能當成原本那格重用。
    key: Option<Key>,
    texture: TextureHandle,
}

/// 主畫面對齊好的一格。
#[derive(Clone)]
struct Aligned {
    key: Key,
    pixels: Arc<Vec<u8>>,
}

/// 畫好的文字，與貼圖佔成品畫面的哪一塊（比例）。
struct Words {
    key: (Vec<overlay::Item>, Size, Size),
    drawn: Option<(TextureHandle, Rect)>,
}

pub(super) struct Viewer {
    frames: Frames,
    reels: Reels,
    /// 這一格想看的照片與影片，依重要性排列。
    photos: Vec<Want>,
    clips: Vec<reels::Want>,
    source: Option<Drawn>,
    output: Option<Drawn>,
    covers: HashMap<u64, Drawn>,
    /// 最近對齊好的影片畫格。
    aligned: Vec<Aligned>,
    words: Option<Words>,
    grab: Option<Grab>,
    snapped: (bool, bool),
    /// 兩個預覽的分隔線；None 是依長寬比自動分配。
    split: Option<f32>,
    /// 等使用者點選主體的位置。
    pub picking: bool,
    #[cfg(test)]
    center: Pos2,
    #[cfg(test)]
    shown: Rect,
}

pub(super) fn fit(area: Rect, size: Size) -> (Rect, f32) {
    let scale = (area.width() / size.width as f32).min(area.height() / size.height as f32);
    let shown = vec2(size.width as f32, size.height as f32) * scale;
    (Rect::from_center_size(area.center(), shown), scale)
}

/// 在螢幕上 scale 倍時的實際像素；不超過原本的大小。
fn screen_size(size: Size, scale: f32, density: f32) -> Size {
    let scale = f64::from((scale * density).min(1.0));
    let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(2);
    Size {
        width: side(size.width),
        height: side(size.height),
    }
}

fn on_ring(pointer: Pos2, center: Pos2, radius: f32) -> bool {
    (pointer.distance(center) - radius).abs() <= (radius * 0.13).max(9.0)
}

fn ring_shapes(center: Pos2, radius: f32, color: Color32, dashed: bool, cross: Stroke) -> Vec<Shape> {
    let stroke = Stroke::new(2.0, color);
    let mut shapes = if dashed {
        let points: Vec<Pos2> =
            (0..=128).map(|step| center + radius * Vec2::angled(step as f32 / 128.0 * std::f32::consts::TAU)).collect();
        Shape::dashed_line(&points, stroke, 7.0, 5.0)
    } else {
        vec![Shape::circle_stroke(center, radius, stroke)]
    };
    for arm in [vec2(10.0, 0.0), vec2(0.0, 10.0)] {
        shapes.push(Shape::line_segment([center - arm, center + arm], cross));
    }
    for side in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
        shapes.push(Shape::circle_filled(center + side * radius, 3.5, color));
    }
    shapes
}

/// 寫在預覽角落的說明。回傳接著寫下一行的位置。
fn caption(painter: &Painter, corner: Pos2, text: impl ToString, color: Color32) -> Pos2 {
    let area = painter.text(corner + vec2(6.0, 4.0), Align2::LEFT_TOP, text, FontId::proportional(12.0), color);
    pos2(corner.x, area.bottom() - 2.0)
}

fn hint(ui: &Ui, area: Rect, text: &str) {
    let painter = ui.painter_at(area);
    let text = painter.layout(text.into(), FontId::proportional(14.0), theme::WEAK, area.width() - 24.0);
    painter.galley(Align2::CENTER_CENTER.anchor_size(area.center(), text.size()).min, text, theme::WEAK);
}

/// 縮放的百分比；1.0 是原始像素。
pub(super) fn percent(scale: f64) -> String {
    let note = if (scale - 1.0).abs() < 1e-3 { "（原始像素）" } else { "" };
    format!("此張 {:.0}%{note}", scale * 100.0)
}

/// 比原圖小就會損失細節；放大或剛好 100% 都不用提醒。
pub(super) fn is_reduced(scale: f64) -> bool {
    scale < 0.999
}

/// 子畫面在螢幕上的位置；shown 是整個成品畫面。
fn cover_area(cover: &Cover, shown: Rect) -> Rect {
    let Size { width, height } = cover.media.size;
    let wide = cover.layer.width as f32 * shown.width();
    let center = shown.min + vec2(cover.layer.x as f32, cover.layer.y as f32) * shown.size();
    Rect::from_center_size(center, vec2(wide, wide * height as f32 / width as f32))
}

fn upload(ui: &Ui, drawn: &mut Option<Drawn>, name: &str, image: ColorImage, path: Arc<PathBuf>, key: Option<Key>) {
    match drawn {
        Some(drawn) => {
            drawn.texture.set(image, TextureOptions::LINEAR);
            (drawn.path, drawn.key) = (path, key);
        }
        None => {
            let texture = ui.ctx().load_texture(name, image, TextureOptions::LINEAR);
            *drawn = Some(Drawn { path, key, texture });
        }
    }
}

impl Viewer {
    pub fn new(context: egui::Context) -> Self {
        Self {
            frames: Frames::new(context.clone()),
            reels: Reels::new(context),
            photos: Vec::new(),
            clips: Vec::new(),
            source: None,
            output: None,
            covers: HashMap::new(),
            aligned: Vec::new(),
            words: None,
            grab: None,
            snapped: (false, false),
            split: None,
            picking: false,
            #[cfg(test)]
            center: Pos2::ZERO,
            #[cfg(test)]
            shown: Rect::NOTHING,
        }
    }

    /// 影片第 time 秒的畫面與它的大小。還沒解出來是 None，讀不出來是 Err。
    fn footage(
        &mut self,
        media: &Media,
        time: f64,
        playing: bool,
        rate: u32,
    ) -> Option<Result<Raw, String>> {
        let info = media.video.clone()?;
        let Size { width, height } = info.size;
        let scale = (f64::from(PROXY) / f64::from(width.max(height))).min(1.0);
        let side = |length: u32| ((f64::from(length) * scale / 2.0).round() as u32 * 2).max(2);
        let size = if scale < 1.0 { Size { width: side(width), height: side(height) } } else { info.size };
        let time = time.clamp(0.0, (info.seconds - 1.0 / info.rate.max(1.0)).max(0.0));
        let want = reels::Want { path: media.path.clone(), info, time, playing, size, rate };
        let frame = self.reels.get(&want).map(|frame| Ok((frame, size)));
        let frame = frame.or_else(|| Some(Err(self.reels.problem(&want)?)));
        self.clips.push(want);
        frame
    }

    /// 主畫面的一格。time 是影片裡的秒數，照片用不到。
    fn aligned(
        &mut self,
        media: &Media,
        time: f64,
        want: Want,
        (playing, rate): (bool, u32),
    ) -> Option<Result<Aligned, String>> {
        if media.video.is_none() {
            let picture = self.frames.get(&want);
            self.photos.push(want.clone());
            return Some(picture?.map(|pixels| Aligned { key: (want, None), pixels }));
        }
        let (raw, from) = match self.footage(media, time, playing, rate)? {
            Ok(frame) => frame,
            Err(error) => return Some(Err(error)),
        };
        let key = (want, Some(raw));
        if let Some(known) = self.aligned.iter().find(|known| is_same(&known.key, &key)) {
            return Some(Ok(known.clone()));
        }
        let raw = key.1.as_ref().expect("剛剛放進去的");
        let pixels = key.0.view.draw(raw, from, media.size, key.0.size);
        Some(pixels.map(|pixels| {
            let aligned = Aligned { key, pixels: Arc::new(pixels) };
            if self.aligned.len() >= 4 {
                self.aligned.remove(0);
            }
            self.aligned.push(aligned.clone());
            aligned
        }))
    }
}

impl Viewer {
    /// 換專案時馬上放開影片檔。
    pub fn clear(&mut self) {
        self.reels.clear();
        self.aligned.clear();
    }
}

impl App {
    /// 兩個預覽，中間可以左右拖曳。原圖可以收起來，成品就會放大。還沒有照片時，左邊告訴人從哪裡開始。
    pub(super) fn previews(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let area = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(area);
        let mut right = area;
        let empty = self.document.items.is_empty();
        if self.settings.source_open || empty {
            let divider = area.left() + area.width() * self.preview_split(area.size());
            let handle = Rect::from_center_size(pos2(divider, area.center().y), vec2(9.0, area.height()));
            right.min.x = handle.right();
            let grip = layout::grip(ui, handle, "兩個預覽的分隔");
            let grip = grip.on_hover_text("左右拖曳可調整兩邊的大小，雙擊恢復自動分配");
            if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
                self.viewer.split = Some(((pointer.x - area.left()) / area.width()).clamp(0.2, 0.8));
            }
            if grip.double_clicked() {
                self.viewer.split = None;
            }
            let left = Rect::from_min_max(area.min, pos2(handle.left(), area.bottom()));
            if empty {
                self.start_page(ui, left, frame);
            } else {
                self.source_side(ui, left);
            }
        }
        if self.is_moving() {
            self.live_side(ui, right);
        } else {
            self.output_side(ui, right);
        }
        let viewer = &mut self.viewer;
        viewer.frames.want(std::mem::take(&mut viewer.photos));
        viewer.reels.want(self.ffmpeg.as_deref(), std::mem::take(&mut viewer.clips));
    }

    /// 分隔線的位置（左邊佔的比例）；拖過就以使用者的為準，否則成品先放到最大，剩下的給原圖。
    fn preview_split(&self, room: Vec2) -> f32 {
        let Size { width, height } = self.document.setup.canvas;
        let output = room.y * width as f32 / height as f32 + 8.0;
        self.viewer.split.unwrap_or((1.0 - output / room.x).max(0.4)).clamp(0.2, 0.8)
    }

    /// 還沒有照片與影片時的開始畫面。
    fn start_page(&mut self, ui: &mut Ui, area: Rect, frame: &eframe::Frame) {
        ui.painter().rect_filled(area, 4.0, theme::BASE);
        let content = Rect::from_center_size(area.center(), vec2(area.width().min(300.0), 190.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content));
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new("開始一支新的影片").size(18.0).strong());
            ui.weak("把照片、影片或音樂拖進視窗，或從這裡加入");
            ui.add_space(8.0);
            let wide = |button: egui::Button<'static>| button.min_size(vec2(240.0, 32.0));
            if ui.add(wide(theme::primary("選擇照片與影片…"))).clicked() {
                self.pick_photos(frame);
            }
            if ui.add(wide(egui::Button::new("選擇音樂…"))).clicked() {
                self.pick_music(frame);
            }
            if ui.add(wide(egui::Button::new("從 YouTube 匯入音樂…"))).clicked() {
                self.ask_youtube();
            }
        });
    }

    /// 正在播放或拉動播放頭，要看的是加上效果的畫面。
    pub(super) fn is_moving(&mut self) -> bool {
        (self.player.is_playing() || self.timeline.is_scrubbing()) && !self.plan().score.spans.is_empty()
    }

    /// 播放頭在第 index 個片段裡的第幾秒；照片用不到。不在這個片段上就是它的開頭。
    pub(super) fn moment_of(&mut self, index: usize) -> f64 {
        let span = self.plan().span(index);
        let inside = span.map_or(0.0, |(span, _)| {
            let passed = self.player.position() - span.start;
            if (0.0..span.end - span.start).contains(&passed) { passed } else { 0.0 }
        });
        let start = self.document.items.get(index).and_then(|item| item.shot.footage).map_or(0.0, |footage| footage.start);
        start + inside
    }

    // ------------------------------------------------------------ 原圖

    fn source_side(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 4.0, theme::BASE);
        let Some(item) = self.document.items.get(self.current).cloned() else {
            hint(ui, area, "選一張照片以預覽主體偵測結果");
            return;
        };
        let media = &item.media;
        let (shown, scale) = fit(area.shrink(4.0), media.size);
        let time = self.moment_of(self.current);
        let playing = self.player.is_playing();
        let rate = self.document.setup.fps;
        let size = screen_size(media.size, scale, ui.pixels_per_point());
        let mut want = Want { path: media.path.clone(), view: View::Source, size };
        let viewer = &mut self.viewer;
        let picture = if media.video.is_some() {
            viewer.footage(media, time, playing, rate).map(|frame| {
                let (raw, from) = frame?;
                want.size = from;
                Ok((raw.clone(), Some(raw)))
            })
        } else {
            viewer.photos.push(want.clone());
            viewer.frames.get(&want).map(|picture| picture.map(|pixels| (pixels, None)))
        };
        match picture {
            Some(Ok((pixels, raw))) => {
                let key = (want.clone(), raw);
                let known = viewer.source.as_ref().and_then(|drawn| drawn.key.as_ref());
                if !known.is_some_and(|known| is_same(known, &key)) {
                    let image = frames::image(&pixels, want.size);
                    upload(ui, &mut viewer.source, "source", image, want.path, Some(key));
                }
            }
            Some(Err(error)) => hint(ui, area, &error),
            None => {}
        }
        // 原圖還沒算好時先放縮圖，換照片才不會閃黑。
        let texture = match &viewer.source {
            Some(drawn) if drawn.path == media.path => drawn.texture.id(),
            _ => media.thumbnail.id(),
        };
        ui.painter().image(texture, shown, WHOLE, Color32::WHITE);
        let response = ui.interact(area, ui.scope_id().with("source"), Sense::click_and_drag());
        self.edit_subject(ui, area, &response, &item, (shown, scale), time);
    }

    /// 在原圖上調整主體圓。
    fn edit_subject(
        &mut self,
        ui: &Ui,
        area: Rect,
        response: &Response,
        item: &Item,
        (shown, scale): (Rect, f32),
        time: f64,
    ) {
        let to_photo = |pointer: Pos2| (pointer - shown.min) / scale;
        let picking = self.viewer.picking;
        if picking {
            if response.hovered() {
                ui.set_cursor_icon(CursorIcon::Crosshair);
            }
            caption(&ui.painter_at(area), shown.min, "點一下主體中心（自動吸附）", Color32::from_white_alpha(215));
            if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.clicked()) {
                let point = to_photo(pointer);
                self.viewer.picking = false;
                self.status = "依點選位置定位中…".into();
                let point = (f64::from(point.x), f64::from(point.y));
                let clip = (item.id, item.media.path.clone(), time);
                let usual = self.document.usual_radius();
                tasks::detect_near(self.outbox.clone(), self.ffmpeg.clone(), clip, point, usual);
            }
        }
        if item.shot.whole {
            caption(&ui.painter_at(area), shown.min, "整張放進畫面，不對齊主體", theme::WEAK);
            return;
        }
        let Some(found) = item.shot.found else {
            hint(ui, area, "找不到主體。請按右邊的「點選主體位置」指定，或勾選「整張放進畫面」");
            return;
        };
        let mut circle = found.circle;
        let screen = |circle: Circle| {
            let center = shown.min + vec2(circle.x as f32, circle.y as f32) * scale;
            (center, circle.radius as f32 * scale)
        };
        let (center, radius) = screen(circle);
        if !picking {
            if let Some(pointer) = response.hover_pos() {
                ui.set_cursor_icon(match self.viewer.grab {
                    Some(Grab::SubjectSize) => CursorIcon::ResizeNwSe,
                    Some(_) => CursorIcon::Grabbing,
                    None if on_ring(pointer, center, radius) => CursorIcon::ResizeNwSe,
                    None => CursorIcon::Grab,
                });
                circle.radius *= 1.06_f64.powf(f64::from(wheel(ui).0));
            }
            if response.drag_started() {
                if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                    self.viewer.grab = Some(if on_ring(origin, center, radius) {
                        Grab::SubjectSize
                    } else {
                        Grab::Subject((center - origin) / scale)
                    });
                }
            }
            if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
                let point = to_photo(pointer);
                match self.viewer.grab {
                    Some(Grab::Subject(offset)) => {
                        circle.x = f64::from(point.x + offset.x).clamp(0.0, f64::from(item.media.size.width));
                        circle.y = f64::from(point.y + offset.y).clamp(0.0, f64::from(item.media.size.height));
                    }
                    Some(Grab::SubjectSize) => circle.radius = f64::from(pointer.distance(center) / scale),
                    _ => {}
                }
            }
            if response.drag_stopped() {
                self.viewer.grab = None;
            }
        }
        circle.radius = circle.radius.max(4.0);
        if circle != found.circle {
            self.document.items[self.current].shot.found = Some(Found {
                circle,
                method: Method::Manual,
                confidence: 1.0,
            });
        }
        let (center, radius) = screen(circle);
        ui.painter_at(area).extend(ring_shapes(center, radius, RED, false, Stroke::new(2.0, GREEN)));
    }

    // ------------------------------------------------------------ 成品

    /// 這個片段對齊後的樣子。
    fn output_want(&self, item: &Item, size: Size) -> Want {
        let setup = &self.document.setup;
        Want {
            path: item.media.path.clone(),
            view: View::Output {
                subject: item.subject(),
                target: self.document.target_pixels(),
                canvas: setup.canvas,
                fill: setup.fill,
            },
            size,
        }
    }

    /// 停著時的成品：目前這個片段，沒有效果，可以直接在上面調整。
    fn output_side(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 4.0, theme::BASE);
        let canvas = self.document.setup.canvas;
        let (shown, scale) = fit(area.shrink(4.0), canvas);
        ui.painter().rect_filled(shown, 0.0, Color32::BLACK);
        #[cfg(test)]
        (self.viewer.shown = shown);
        let size = screen_size(canvas, scale, ui.pixels_per_point());
        let item = self.document.items.get(self.current).cloned();
        if let Some(item) = &item {
            let time = self.moment_of(self.current);
            let want = self.output_want(item, size);
            let viewer = &mut self.viewer;
            let picture = match viewer.aligned(&item.media, time, want, (false, self.document.setup.fps)) {
                Some(Err(error)) => {
                    hint(ui, area, &error);
                    None
                }
                Some(Ok(aligned)) => Some(aligned),
                // 拖曳中先放最近算好的，才跟得上滑鼠。
                None => {
                    let latest = viewer.frames.latest(&item.media.path);
                    latest.map(|(want, pixels)| Aligned { key: (want, None), pixels })
                }
            };
            if let Some(Aligned { key, pixels }) = picture {
                let known = viewer.output.as_ref().and_then(|drawn| drawn.key.as_ref());
                if !known.is_some_and(|known| is_same(known, &key)) {
                    let image = frames::image(&pixels, key.0.size);
                    upload(ui, &mut viewer.output, "output", image, key.0.path.clone(), Some(key));
                }
            }
            if let Some(drawn) = viewer.output.as_ref().filter(|drawn| drawn.path == item.media.path) {
                ui.painter().image(drawn.texture.id(), shown, WHOLE, Color32::WHITE);
            }
        }
        let time = self.player.position();
        let covers = self.paint_covers(ui, shown, time, false);
        let date = item.as_ref().map_or(String::new(), |item| self.document.date_text(item));
        let texts = self.document.setup.texts.visible(&date, time);
        self.paint_texts(ui, shown, size, &texts);
        ui.painter().rect_stroke(shown, 0.0, Stroke::new(1.0, Color32::from_white_alpha(50)), StrokeKind::Inside);
        match item {
            None if covers.is_empty() && texts.is_empty() => {
                hint(ui, shown, "加入照片或影片後，在這裡拖曳調整主體的位置與大小");
            }
            item => self.edit_output(ui, area, (shown, scale), item.as_ref(), &covers, &texts),
        }
    }

    /// 播放或拉動播放頭時的畫面，和輸出的一模一樣。
    fn live_side(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 4.0, theme::BASE);
        let plan = self.plan();
        let setup = self.document.setup.clone();
        let (shown, scale) = fit(area.shrink(4.0), setup.canvas);
        ui.painter().rect_filled(shown, 0.0, Color32::BLACK);
        let size = screen_size(setup.canvas, scale, ui.pixels_per_point());
        let spans = &plan.score.spans;
        let Ok(motion) = Motion::new(spans, &plan.score.beats, setup.effects) else {
            return;
        };
        let time = self.player.position();
        let moment = motion.at(time.min(motion.duration() - 1e-3));
        let playing = self.player.is_playing();
        let clip = |place: usize| plan.item(place).and_then(|index| self.document.items.get(index)).cloned();
        let Some(item) = clip(moment.photo) else {
            return;
        };
        let begin = |item: &Item| item.shot.footage.map_or(0.0, |footage| footage.start);
        let inside = begin(&item) + time - spans[moment.photo].start;
        let want = self.output_want(&item, size);
        // 後面的先準備好，換片段時才不會停頓。
        let ahead: Vec<Item> = (moment.photo + 1..spans.len().min(moment.photo + AHEAD)).filter_map(clip).collect();
        let next: Vec<Want> =
            ahead.iter().filter(|item| item.media.video.is_none()).map(|item| self.output_want(item, size)).collect();
        let before = moment.previous.and_then(|(place, _)| clip(place));
        let before = before.map(|item| (self.output_want(&item, size), item));
        let viewer = &mut self.viewer;
        let current = viewer.aligned(&item.media, inside, want, (playing, setup.fps)).and_then(Result::ok);
        let previous = before.and_then(|(want, item)| match item.media.video {
            // 影片停在最後放過的那一格。
            Some(_) => viewer.aligned.iter().rev().find(|known| known.key.0 == want).cloned(),
            None => viewer.aligned(&item.media, 0.0, want, (playing, setup.fps)).and_then(Result::ok),
        });
        viewer.photos.extend(next);
        if let Some(item) = ahead.first().filter(|item| playing && item.media.video.is_some()) {
            viewer.footage(&item.media, begin(item), false, setup.fps);
        }
        if let Some(Aligned { key, pixels }) = current {
            let mut moment = moment;
            if previous.is_none() {
                moment.previous = None; // 前一張還沒算好就先不做轉場。
            }
            let known = viewer.output.as_ref().and_then(|drawn| drawn.key.as_ref());
            if !moment.is_plain() {
                let small = f64::from(size.width) / f64::from(setup.canvas.width);
                let target = self.document.target_pixels();
                let previous = previous.as_ref().map(|previous| &previous.pixels[..]);
                let center = (target.x * small, target.y * small);
                let frame = motion.compose(&moment, &pixels, previous, size, center);
                upload(ui, &mut viewer.output, "output", frames::image(&frame, size), key.0.path, None);
            } else if !known.is_some_and(|known| is_same(known, &key)) {
                let image = frames::image(&pixels, size);
                upload(ui, &mut viewer.output, "output", image, key.0.path.clone(), Some(key));
            }
        }
        if let Some(drawn) = &viewer.output {
            ui.painter().image(drawn.texture.id(), shown, WHOLE, Color32::WHITE);
        }
        self.paint_covers(ui, shown, time, playing);
        let texts = setup.texts.visible(&self.document.date_text(&item), time);
        self.paint_texts(ui, shown, size, &texts);
        if playing {
            let response = ui.interact(area, ui.scope_id().with("live"), Sense::click());
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            if response.on_hover_text("點一下暫停").clicked() {
                self.toggle_play();
            }
        }
    }

    /// 疊上這時候的子畫面。回傳各自的代號與位置，後面的在上面。
    fn paint_covers(&mut self, ui: &Ui, shown: Rect, time: f64, playing: bool) -> Vec<(u64, Rect)> {
        let mut covers: Vec<Cover> =
            self.document.covers.iter().filter(|cover| (cover.layer.at..cover.end()).contains(&time)).cloned().collect();
        covers.sort_by_key(|cover| cover.layer.track);
        let rate = self.document.setup.fps;
        let painter = ui.painter_at(shown);
        let viewer = &mut self.viewer;
        viewer.covers.retain(|id, _| covers.iter().any(|cover| cover.id == *id));
        let mut placed = Vec::new();
        for cover in covers {
            let (media, area) = (&cover.media, cover_area(&cover, shown));
            let picture = if media.video.is_some() {
                let start = cover.layer.footage.map_or(0.0, |footage| footage.start);
                viewer.footage(media, start + time - cover.layer.at, playing, rate).and_then(Result::ok).map(|(raw, size)| {
                    let want = Want { path: media.path.clone(), view: View::Source, size };
                    ((want, Some(raw.clone())), raw)
                })
            } else {
                // 大小分成幾級，拖曳縮放時才不必一直重算。
                let wide = area.width() * ui.pixels_per_point();
                let wide = 1.3_f32.powf(wide.max(1.0).log(1.3).ceil());
                let size = screen_size(media.size, wide / media.size.width as f32, 1.0);
                let want = Want { path: media.path.clone(), view: View::Source, size };
                viewer.photos.push(want.clone());
                viewer.frames.get(&want).and_then(Result::ok).map(|pixels| ((want, None), pixels))
            };
            let mut drawn = viewer.covers.remove(&cover.id);
            if let Some((key, pixels)) = picture {
                let known = drawn.as_ref().and_then(|drawn| drawn.key.as_ref());
                if !known.is_some_and(|known| is_same(known, &key)) {
                    let image = frames::image(&pixels, key.0.size);
                    upload(ui, &mut drawn, "cover", image, key.0.path.clone(), Some(key));
                }
            }
            let texture = drawn.as_ref().map_or(media.thumbnail.id(), |drawn| drawn.texture.id());
            painter.image(texture, area, WHOLE, Color32::WHITE);
            viewer.covers.extend(drawn.map(|drawn| (cover.id, drawn)));
            placed.push((cover.id, area));
        }
        placed
    }

    fn paint_texts(&mut self, ui: &Ui, shown: Rect, size: Size, texts: &[overlay::Item]) {
        if texts.is_empty() {
            return;
        }
        let key = (texts.to_vec(), self.document.setup.canvas, size);
        if self.viewer.words.as_ref().is_none_or(|words| words.key != key) {
            let drawn = overlay::render(texts, key.1, size).map(|layer| {
                let ([x, y], [width, height], pixels) = layer.picture();
                let image = ColorImage::from_rgba_premultiplied([width, height], pixels);
                let whole = vec2(size.width as f32, size.height as f32);
                let area = Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32));
                let area = Rect::from_min_max((area.min.to_vec2() / whole).to_pos2(), (area.max.to_vec2() / whole).to_pos2());
                (ui.ctx().load_texture("texts", image, TextureOptions::LINEAR), area)
            });
            self.viewer.words = Some(Words { key, drawn });
        }
        if let Some((texture, area)) = self.viewer.words.as_ref().and_then(|words| words.drawn.as_ref()) {
            let place = |point: Pos2| shown.min + point.to_vec2() * shown.size();
            ui.painter().image(texture.id(), Rect::from_min_max(place(area.min), place(area.max)), WHOLE, Color32::WHITE);
        }
    }

    // ------------------------------------------------------------ 在成品上調整

    fn edit_output(
        &mut self,
        ui: &Ui,
        area: Rect,
        (shown, scale): (Rect, f32),
        item: Option<&Item>,
        covers: &[(u64, Rect)],
        texts: &[overlay::Item],
    ) {
        let canvas = self.document.setup.canvas;
        let response = ui.interact(area, ui.scope_id().with("output"), Sense::click_and_drag());
        let painter = ui.painter_at(area);
        let boxes: Vec<(Kind, Rect)> = texts
            .iter()
            .map(|item| {
                let [x, y, width, height] = overlay::bounds(item, canvas).map(|value| value as f32 * scale);
                (item.kind, Rect::from_min_size(shown.min + vec2(x, y), vec2(width, height)))
            })
            .collect();
        let chosen = match self.pick {
            Some(Pick::Layer(id)) => covers.iter().find(|(known, _)| *known == id).map(|(_, area)| *area),
            _ => None,
        };
        // 看得到又點得到的東西：選取的子畫面的角、文字、子畫面，最後才是主體。
        let subject = item.and_then(Item::subject);
        let ring = subject.filter(|_| !matches!(self.pick, Some(Pick::Layer(_) | Pick::Title(_))));
        let target = self.document.target_pixels();
        let center = shown.min + vec2(target.x as f32, target.y as f32) * scale;
        let radius = target.radius as f32 * scale;
        let pick = self.pick;
        let find = |pointer: Pos2| -> Option<Grab> {
            if let (Some(area), Some(Pick::Layer(id))) = (chosen, pick) {
                if corners(area).iter().any(|corner| corner.distance(pointer) <= 10.0) {
                    return Some(Grab::CoverSize(id));
                }
            }
            if let Some((kind, area)) = boxes.iter().rev().find(|(_, area)| area.contains(pointer)) {
                return Some(Grab::Text(*kind, area.center() - pointer));
            }
            if let Some((id, area)) = covers.iter().rev().find(|(_, area)| area.contains(pointer)) {
                return Some(Grab::Cover(*id, area.center() - pointer));
            }
            subject.map(|_| {
                if ring.is_some() && on_ring(pointer, center, radius) { Grab::TargetSize } else { Grab::Target(center - pointer) }
            })
        };
        if let Some(pointer) = response.hover_pos() {
            let under = self.viewer.grab.or_else(|| find(pointer));
            if let (None, Some(Grab::Text(kind, _))) = (self.viewer.grab, under) {
                if let Some((_, area)) = boxes.iter().find(|(known, _)| *known == kind) {
                    dashed(&painter, *area, theme::YELLOW);
                }
            }
            ui.set_cursor_icon(match under {
                Some(Grab::TargetSize | Grab::CoverSize(_)) => CursorIcon::ResizeNwSe,
                Some(Grab::Text(..) | Grab::Cover(..)) => CursorIcon::Move,
                Some(_) if self.viewer.grab.is_some() => CursorIcon::Grabbing,
                Some(_) => CursorIcon::Grab,
                None => CursorIcon::Default,
            });
            let (ticks, _) = wheel(ui);
            if ticks != 0.0 {
                self.zoom_output(f64::from(ticks), under, subject);
            }
        }
        if response.clicked() || response.drag_started() {
            if let Some(origin) = ui.input(|input| input.pointer.press_origin().or(input.pointer.interact_pos())) {
                let grab = find(origin);
                let before = self.pick;
                self.pick = match grab {
                    Some(Grab::Cover(id, _) | Grab::CoverSize(id)) => Some(Pick::Layer(id)),
                    Some(Grab::Text(Kind::Title(index), _)) => Some(Pick::Title(index)),
                    _ => None,
                };
                if self.pick.is_some() || self.pick != before {
                    self.follow_pick(); // 本來就沒有選取時不換頁，才能一邊調主體一邊看「畫面」分頁。
                }
                if matches!(grab, Some(Grab::Text(Kind::Date, _))) {
                    self.tab = Tab::Text;
                }
                self.viewer.grab = grab.filter(|_| response.drag_started());
            }
        }
        self.viewer.snapped = (false, false);
        if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            self.drag_output(ui, pointer, (shown, scale), covers, subject);
        }
        let moving = matches!(self.viewer.grab, Some(Grab::Target(_) | Grab::Text(..) | Grab::Cover(..)));
        if response.drag_stopped() {
            self.viewer.grab = None;
        }
        if moving {
            let faint = Stroke::new(1.0, Color32::from_white_alpha(60));
            let hot = Stroke::new(1.5, PINK);
            let snapped = self.viewer.snapped;
            painter.vline(shown.center().x, shown.y_range(), if snapped.0 { hot } else { faint });
            painter.hline(shown.x_range(), shown.center().y, if snapped.1 { hot } else { faint });
        }
        self.paint_handles(&painter, shown, scale, subject, &boxes);
    }

    /// 滾輪縮放游標指著的東西。
    fn zoom_output(&mut self, ticks: f64, under: Option<Grab>, subject: Option<Circle>) {
        match under {
            Some(Grab::Cover(id, _) | Grab::CoverSize(id)) => {
                if let Some(cover) = self.document.cover_mut(id) {
                    cover.layer.width = (cover.layer.width * 1.06_f64.powf(ticks)).clamp(0.02, 4.0);
                }
            }
            Some(Grab::Target(_) | Grab::TargetSize) => {
                let Some(native) = subject.map(|subject| subject.radius) else {
                    return;
                };
                let old = self.document.target_pixels();
                let mut radius = (old.radius * 1.1_f64.powf(ticks)).max(8.0);
                // 滾過原始大小時先停在 100%，再滾一格才繼續。
                if (old.radius - native) * (radius - native) < 0.0 {
                    radius = native;
                }
                self.document.set_target_pixels(Circle { radius, ..old });
            }
            _ => {}
        }
    }

    fn drag_output(
        &mut self,
        ui: &Ui,
        pointer: Pos2,
        (shown, scale): (Rect, f32),
        covers: &[(u64, Rect)],
        subject: Option<Circle>,
    ) {
        let free = ui.input(|input| input.modifiers.alt);
        // 中心靠近中線就吸住，回傳佔畫面的比例。
        let mut snapped = (false, false);
        let mut snap = |offset: Vec2| {
            let mut point = pointer + offset;
            snapped = (
                !free && (point.x - shown.center().x).abs() < SNAP,
                !free && (point.y - shown.center().y).abs() < SNAP,
            );
            if snapped.0 {
                point.x = shown.center().x;
            }
            if snapped.1 {
                point.y = shown.center().y;
            }
            let share = (point - shown.min) / shown.size();
            (f64::from(share.x), f64::from(share.y))
        };
        match self.viewer.grab {
            Some(Grab::Target(offset)) => {
                let target = &mut self.document.setup.target;
                (target.x, target.y) = snap(offset);
            }
            Some(Grab::TargetSize) => {
                let target = self.document.target_pixels();
                let center = shown.min + vec2(target.x as f32, target.y as f32) * scale;
                let mut radius = f64::from(pointer.distance(center) / scale).max(8.0);
                if let Some(native) = subject.map(|subject| subject.radius) {
                    if (radius - native).abs() <= native * 0.015 {
                        radius = native; // 拖到原始大小附近就吸住。
                    }
                }
                self.document.set_target_pixels(Circle { radius, ..target });
            }
            Some(Grab::Text(kind, offset)) => {
                let (x, y) = snap(offset);
                let texts = &mut self.document.setup.texts;
                let style = match kind {
                    Kind::Title(index) => texts.titles.get_mut(index).map(|title| &mut title.style),
                    Kind::Date => Some(&mut texts.date),
                };
                if let Some(style) = style {
                    (style.x, style.y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
                }
            }
            Some(Grab::Cover(id, offset)) => {
                let (x, y) = snap(offset);
                if let Some(cover) = self.document.cover_mut(id) {
                    (cover.layer.x, cover.layer.y) = (x.clamp(-1.0, 2.0), y.clamp(-1.0, 2.0));
                }
            }
            Some(Grab::CoverSize(id)) => {
                let area = covers.iter().find(|(known, _)| *known == id).map(|(_, area)| *area);
                if let (Some(area), Some(cover)) = (area, self.document.cover_mut(id)) {
                    let away = (pointer - area.center()).abs() / (area.size() / 2.0).max(Vec2::splat(1.0));
                    let width = (cover.layer.width * f64::from(away.x.max(away.y))).clamp(0.02, 4.0);
                    // 剛好和畫面一樣寬時吸住。
                    let full = !free && (width - 1.0).abs() < f64::from(SNAP / shown.width());
                    cover.layer.width = if full { 1.0 } else { width };
                }
            }
            _ => {}
        }
        self.viewer.snapped = snapped;
    }

    /// 選取的東西的外框，或是主體的圓與大小。
    fn paint_handles(
        &mut self,
        painter: &Painter,
        shown: Rect,
        scale: f32,
        subject: Option<Circle>,
        boxes: &[(Kind, Rect)],
    ) {
        match self.pick {
            Some(Pick::Layer(id)) => {
                if let Some(cover) = self.document.cover(id).filter(|_| self.viewer.covers.contains_key(&id)) {
                    let area = cover_area(cover, shown);
                    painter.rect_stroke(area, 0.0, Stroke::new(2.0, theme::YELLOW), StrokeKind::Middle);
                    for corner in corners(area) {
                        painter.circle(corner, 5.0, Color32::WHITE, Stroke::new(2.0, theme::YELLOW));
                    }
                }
                return;
            }
            Some(Pick::Title(index)) => {
                if let Some((_, area)) = boxes.iter().find(|(kind, _)| *kind == Kind::Title(index)) {
                    dashed(painter, area.expand(4.0), theme::YELLOW);
                }
                return;
            }
            _ => {}
        }
        let target = self.document.target_pixels();
        let center = shown.min + vec2(target.x as f32, target.y as f32) * scale;
        #[cfg(test)]
        (self.viewer.center = center);
        let Some(native) = subject.map(|subject| subject.radius) else {
            return;
        };
        let radius = target.radius as f32 * scale;
        painter.extend(ring_shapes(center, radius, CYAN, true, Stroke::new(1.0, CYAN)));
        let Size { width, height } = self.document.setup.canvas;
        let Circle { x, y, radius } = target;
        let space = if shown.width() > 260.0 { "　" } else { "\n" }; // 直式的預覽放不下一整行。
        let place = format!("{width}×{height}{space}圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px");
        let below = caption(painter, shown.min, place, Color32::from_white_alpha(200));
        let color = if is_reduced(radius / native) { theme::WARN } else { Color32::from_rgb(139, 195, 74) };
        caption(painter, below, percent(radius / native), color);
    }
}

fn corners(area: Rect) -> [Pos2; 4] {
    [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom()]
}

fn dashed(painter: &Painter, area: Rect, color: Color32) {
    let [a, b, c, d] = corners(area);
    painter.extend(Shape::dashed_line(&[a, b, c, d, a], Stroke::new(1.2, color), 5.0, 4.0));
}

#[cfg(test)]
impl App {
    /// 成品預覽裡主體圓心的螢幕位置。
    pub fn output_center(&self) -> Pos2 {
        self.viewer.center
    }

    /// 成品畫面在螢幕上的位置。
    pub fn output_area(&self) -> Rect {
        self.viewer.shown
    }
}
