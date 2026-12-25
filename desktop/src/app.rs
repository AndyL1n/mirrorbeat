//! 主視窗：左邊照片，右上釘住的雙預覽，右下可捲動的設定。

mod layout;
mod menus;
mod photos;
mod preferences;
mod project;
mod youtube;

use self::{
    photos::List,
    project::{is_project, Next, Storage},
    youtube::Import,
};
use crate::{
    frames::{self, Frames, View, Want},
    model::{Document, History, Item, Music, Photo},
    player::Player,
    settings::Settings,
    tasks::{self, Message, Outbox},
    trim::{clock, Choice, Trim},
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Modifiers, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use mirrorbeat::{
    alignment::{Circle, Fill, Size},
    audio::{self, fade_gain},
    detect::{Found, Method},
    encode::Quality,
    encoders::{Encoder, Report},
    export::{Clip, Job},
    fx::{Motion, Transition, Trigger},
    overlay::{self, Kind, Layers},
    photo::{self, is_photo, TimeSource},
    planner::Span,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{channel, Receiver},
        Arc,
    },
    time::{Duration, Instant},
};

pub const NAME: &str = "MirrorBeat 對拍剪輯器";
const PRESETS: [(u32, u32, &str); 6] = [
    (1080, 1920, "直式"),
    (1440, 2560, "2K 直式"),
    (1920, 1080, "橫式"),
    (1080, 1080, "方形"),
    (720, 1280, "直式"),
    (2160, 3840, "4K 直式"),
];
const CYAN: Color32 = Color32::from_rgb(0, 229, 255);
const RED: Color32 = Color32::from_rgb(255, 77, 77);
const PINK: Color32 = Color32::from_rgb(255, 79, 163);
const GREEN: Color32 = Color32::from_rgb(50, 215, 75);
const AMBER: Color32 = Color32::from_rgb(255, 196, 77);
/// 靠近中線多少點以內會吸住。以螢幕上的距離計算，預覽放大縮小時手感才一樣。
const SNAP: f32 = 9.0;

/// 這一格的滾輪刻度（往上為正）與是否按著 Shift。
pub fn wheel(ui: &Ui) -> (f32, bool) {
    ui.input(|input| {
        let ticks = input
            .events
            .iter()
            .map(|event| match event {
                egui::Event::MouseWheel { unit, delta, .. } => {
                    let delta = if delta.y == 0.0 { delta.x } else { delta.y };
                    match unit {
                        egui::MouseWheelUnit::Point => delta / 50.0,
                        egui::MouseWheelUnit::Line => delta,
                        egui::MouseWheelUnit::Page => delta * 5.0,
                    }
                }
                _ => 0.0,
            })
            .sum();
        (ticks, input.modifiers.shift)
    })
}

struct Busy {
    title: &'static str,
    /// 正在處理的東西，例如輸出的檔名與尺寸。
    about: String,
    stage: String,
    progress: f32,
    started: Instant,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    /// 記住滑鼠與圓心的距離（各自座標系的像素）。
    Subject(Vec2),
    SubjectSize,
    Target(Vec2),
    TargetSize,
    Text(Kind, Vec2),
}

/// 播放中固定下來的排程；設定改了會重排。
struct Live {
    document: Document,
    spans: Vec<Span>,
    items: Vec<Item>,
    beats: Vec<f64>,
    photo: usize,
}

struct Drawn {
    want: Want,
    texts: Vec<overlay::Item>,
    texture: TextureHandle,
}

pub struct App {
    context: egui::Context,
    outbox: Outbox,
    inbox: Receiver<Message>,
    settings: Settings,
    ffmpeg: Option<PathBuf>,
    encoders: Option<Report>,
    probing: bool,
    document: Document,
    history: History,
    storage: Storage,
    current: usize,
    selected: BTreeSet<usize>,
    list: List,
    autosort: bool,
    review_only: bool,
    picking: bool,
    grab: Option<Grab>,
    snapped: (bool, bool),
    frames: Frames,
    source_view: Option<Drawn>,
    output_view: Option<Drawn>,
    layers: Option<(Size, Size, Layers)>,
    fonts: Option<Vec<String>>,
    /// 雙預覽的分隔線；None 是依長寬比自動分配。
    split: Option<f32>,
    /// 設定區上次畫出來的高度，自動決定預覽高度時要用。
    page_height: f32,
    player: Player,
    /// 已經送去解碼、準備播放的片段。
    sound: Option<Arc<PathBuf>>,
    live: Option<Live>,
    trim: Option<Trim>,
    youtube: Import,
    /// 正在擷取的片段：名稱、來源與範圍。
    pending: Option<(String, PathBuf, (f64, f64))>,
    busy: Option<Busy>,
    notice: Option<(String, String)>,
    exported: Option<PathBuf>,
    show_settings: bool,
    status: String,
    log: Vec<String>,
    session: PathBuf,
    clips: usize,
    #[cfg(test)]
    output_center: Pos2,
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

fn fit(area: Rect, size: Size) -> (Rect, f32) {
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

/// 這個視窗專用的暫存資料夾。
fn session_folder() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("mirrorbeat_rs_{}_{count}", std::process::id()))
}

fn on_ring(pointer: Pos2, center: Pos2, radius: f32) -> bool {
    (pointer.distance(center) - radius).abs() <= (radius * 0.13).max(9.0)
}

/// 寫在預覽角落的說明。回傳接著寫下一行的位置。
fn caption(painter: &egui::Painter, corner: Pos2, text: impl ToString, color: Color32) -> Pos2 {
    let area = painter.text(corner + vec2(6.0, 4.0), Align2::LEFT_TOP, text, FontId::proportional(12.0), color);
    pos2(corner.x, area.bottom() - 2.0)
}

/// 縮放的百分比；1.0 是原始像素。
fn percent(scale: f64) -> String {
    let note = if (scale - 1.0).abs() < 1e-3 { "（原始像素）" } else { "" };
    format!("此張 {:.0}%{note}", scale * 100.0)
}

fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong());
        ui.add_space(2.0);
        content(ui);
    });
    ui.add_space(4.0);
}

/// 欄位前面的名稱。放不下時連同 width 寬的欄位一起換行，名稱才不會落單在上一行的尾端。
fn title(ui: &mut Ui, text: &str, width: f32) -> egui::Id {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let size = ui.painter().layout_no_wrap(text.into(), font, Color32::WHITE).size();
    if ui.layout().main_wrap() && ui.available_size_before_wrap().x < size.x + width + ui.spacing().item_spacing.x {
        ui.end_row();
    }
    ui.label(text).id
}

fn number<Num: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
    speed: f64,
    suffix: &str,
) -> egui::Response {
    let label = title(ui, label, 64.0);
    ui.add(egui::DragValue::new(value).range(range).speed(speed).suffix(suffix)).labelled_by(label)
}

impl App {
    pub fn new(context: &egui::Context, settings: Settings, files: Vec<PathBuf>) -> Self {
        let (sender, inbox) = channel();
        // 捲軸一直看得到，才知道下面還有設定，也不會蓋住內容。
        context.all_styles_mut(|style| style.spacing.scroll = egui::style::ScrollStyle::thin());
        let ffmpeg = settings.ffmpeg.clone().filter(|path| path.is_file()).or_else(mirrorbeat::ffmpeg::find);
        let document = Document::default();
        let mut app = Self {
            context: context.clone(),
            outbox: Outbox {
                sender,
                context: context.clone(),
            },
            inbox,
            ffmpeg,
            settings,
            encoders: None,
            probing: false,
            history: History::new(&document),
            document,
            storage: Storage::default(),
            current: 0,
            selected: BTreeSet::new(),
            list: List::default(),
            autosort: true,
            review_only: false,
            picking: false,
            grab: None,
            snapped: (false, false),
            frames: Frames::new(context.clone()),
            source_view: None,
            output_view: None,
            layers: None,
            fonts: None,
            split: None,
            page_height: 0.0,
            player: Player::default(),
            sound: None,
            live: None,
            trim: None,
            youtube: Import::default(),
            pending: None,
            busy: None,
            notice: None,
            exported: None,
            show_settings: false,
            status: String::new(),
            log: Vec::new(),
            session: session_folder(),
            clips: 0,
            #[cfg(test)]
            output_center: Pos2::ZERO,
        };
        app.status = match &app.ffmpeg {
            Some(path) => format!("FFmpeg：{}", path.display()),
            None => "找不到 FFmpeg，請到「設定」指定".into(),
        };
        app.find_encoders();
        app.open_files(files);
        app
    }

    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.status = text.lines().next().unwrap_or_default().to_owned();
        self.log.push(text);
        if self.log.len() > 500 {
            self.log.remove(0);
        }
    }

    fn warn(&mut self, title: &str, text: impl Into<String>) {
        self.notice = Some((title.into(), text.into()));
    }

    fn start(&mut self, title: &'static str) -> Arc<AtomicBool> {
        self.player.stop();
        let cancel = Arc::new(AtomicBool::new(false));
        self.busy = Some(Busy {
            title,
            about: String::new(),
            stage: "準備中".into(),
            progress: 0.0,
            started: Instant::now(),
            cancel: cancel.clone(),
        });
        cancel
    }

    fn need_ffmpeg(&mut self) -> Option<PathBuf> {
        if self.ffmpeg.is_none() {
            self.warn("缺少 FFmpeg", "找不到 FFmpeg。請到「設定」指定 ffmpeg.exe 的位置。");
        }
        self.ffmpeg.clone()
    }

    // ------------------------------------------------------------ 訊息

    fn receive(&mut self) {
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Message::Stage(stage) => {
                    if let Some(busy) = &mut self.busy {
                        busy.stage = stage;
                    }
                }
                Message::Progress(progress) => {
                    if let Some(busy) = &mut self.busy {
                        busy.progress = busy.progress.max(progress);
                    }
                }
                Message::Log(text) | Message::Notice(text) => self.say(text),
                Message::Photos(photos) => self.add_photos(photos),
                Message::Opened(opening) => self.show_project(*opening),
                Message::Saved(path, saved) => self.finish_save(path, saved),
                Message::Downloaded(download) => self.downloaded(download),
                Message::Track(track) => {
                    self.busy = None;
                    let need = self.document.photo_ends();
                    self.trim =
                        Some(Trim::new(track.title, track.source, &track.samples, track.stereo, track.range, need));
                }
                Message::Clip(clip) => self.use_clip(clip),
                Message::Sound(clip, sound) if self.sound.as_ref() == Some(&clip) => match sound {
                    Ok(sound) => self.player.load(Some(sound)),
                    Err(error) => self.say(format!("這段音樂不能播放：{error}")),
                },
                Message::Sound(..) => {} // 解碼的時候已經換成別的音樂了。
                Message::Found(path, found) => {
                    let mut items = self.document.items.iter_mut();
                    if let Some(item) = items.find(|item| Arc::ptr_eq(&item.photo.path, &path)) {
                        item.found = Some(found);
                        let Circle { x, y, radius } = found.circle;
                        let text = format!("已定位 {}：圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px", item.photo.name);
                        self.say(text);
                    }
                }
                Message::Detected(results) => self.use_detected(results),
                Message::Encoders(report) => {
                    self.probing = false;
                    if self.settings.gpu {
                        let name = report.encoder.map_or("沒有可用的，會用處理器", Encoder::label);
                        self.say(format!("顯示卡編碼器：{name}"));
                        if let Some(version) = report.driver_needed() {
                            self.say(format!("NVENC 需要 {version} 以上的 NVIDIA 驅動，可以在「設定」裡更新"));
                        }
                    }
                    self.encoders = Some(report);
                }
                Message::Exported(path) => {
                    self.busy = None;
                    self.say(format!("完成：{}", path.display()));
                    self.storage.rendered = Some(path.clone());
                    self.exported = Some(path);
                }
                Message::Failed(error) => {
                    let title = self.busy.take().map_or("失敗", |busy| busy.title);
                    self.pending = None;
                    self.storage.next = None;
                    if error == mirrorbeat::CANCELLED {
                        self.say(format!("已取消：{title}"));
                    } else {
                        self.say(format!("{title}失敗：{error}"));
                        self.warn(title, error);
                    }
                }
            }
        }
    }

    fn item(&self, loaded: tasks::Loaded) -> Item {
        let tasks::Loaded { entry, size, taken, thumbnail } = loaded;
        Item {
            photo: Arc::new(Photo {
                path: Arc::new(entry.path),
                thumbnail: self.context.load_texture(&entry.name, thumbnail, TextureOptions::LINEAR),
                name: entry.name,
                size,
                taken,
            }),
            found: entry.found,
            hold: entry.hold,
            skip: entry.skip,
        }
    }

    fn add_photos(&mut self, photos: Vec<tasks::Loaded>) {
        self.busy = None;
        let count = photos.len();
        let recorded = photos.iter().filter(|photo| matches!(photo.taken, Some((_, TimeSource::Taken)))).count();
        let first = self.document.items.len();
        self.keep_selection(|app| {
            for loaded in photos {
                let item = app.item(loaded);
                app.document.items.push(item);
            }
            if app.autosort {
                app.document.sort_by_time();
            }
        });
        if first == 0 {
            self.select(0);
        }
        self.say(format!("加入 {count} 張照片"));
        if recorded < count {
            self.say(format!("其中 {} 張沒有相機記錄的拍攝時間，改用檔案時間排序", count - recorded));
        }
        self.mention_doubtful();
    }

    fn mention_doubtful(&mut self) {
        let doubtful = self.document.items.iter().filter(|item| item.needs_review()).count();
        if doubtful > 0 {
            self.say(format!("有 {doubtful} 張的主體需要檢查，按 F3 逐張看，沒問題就按 F4"));
        }
    }

    fn use_clip(&mut self, clip: tasks::Clip) {
        self.busy = None;
        let analysis = clip.analysis;
        let text = format!("拍點分析完成：{:.1} BPM，{} 個拍點", analysis.bpm, analysis.beats.len());
        let old = self.document.music.take();
        let (title, source, range) = match self.pending.take() {
            Some(pending) => pending,
            None => match old {
                Some(music) => (music.title, music.source, music.range),
                None => return,
            },
        };
        self.document.music = Some(Music {
            title,
            source,
            range,
            clip: Arc::new(clip.path),
            bpm: analysis.bpm,
            beats: Arc::new(analysis.beats),
            duration: analysis.duration,
        });
        self.document.sync_step();
        self.say(text);
    }

    /// 音樂換了（匯入、復原、開啟專案）就在背景解碼新的片段來播放。
    fn sync_player(&mut self) {
        let clip = self.document.music.as_ref().map(|music| music.clip.clone());
        if clip == self.sound {
            return;
        }
        self.player.load(None);
        if let (Some(clip), Some(program)) = (&clip, &self.ffmpeg) {
            tasks::decode_sound(self.outbox.clone(), program.clone(), clip.clone());
        }
        self.sound = clip;
    }

    // ------------------------------------------------------------ 動作

    pub fn open_files(&mut self, files: Vec<PathBuf>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(path) = files.iter().find(|file| is_project(file)) {
            return self.leave(Next::Open(path.clone()));
        }
        let mut photos = Vec::new();
        let mut music = None;
        for file in files {
            if file.is_dir() {
                match photo::list_photos(&file) {
                    Ok(found) => photos.extend(found),
                    Err(error) => self.say(error),
                }
            } else if is_photo(&file) {
                photos.push(file);
            } else if photo::has_extension(&file, &audio::EXTENSIONS) {
                music = Some(file);
            } else {
                self.say(format!("不支援的檔案：{}", file.display()));
            }
        }
        photos.retain(|path| !self.document.items.iter().any(|item| *item.photo.path == *path));
        if !photos.is_empty() {
            let cancel = self.start("加入照片");
            tasks::load_photos(self.outbox.clone(), photos, cancel);
        } else if let Some(music) = music {
            let title = music.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            self.open_track(title, music, None);
        }
    }

    fn open_track(&mut self, title: String, source: PathBuf, range: Option<(f64, f64)>) {
        if let Some(program) = self.need_ffmpeg() {
            let cancel = self.start("讀取音樂");
            tasks::open_track(self.outbox.clone(), program, title, source, range, cancel);
        }
    }

    fn analyse(&mut self, cut: Option<(PathBuf, (f64, f64))>, clip: PathBuf) {
        if let Some(program) = self.need_ffmpeg() {
            let hint = (self.document.bpm_hint > 0.0).then_some(self.document.bpm_hint);
            let cancel = self.start("分析拍點");
            tasks::prepare_clip(self.outbox.clone(), program, cut, clip, hint, cancel);
        }
    }

    fn accept_trim(&mut self, trim: Trim) {
        if let Err(error) = std::fs::create_dir_all(&self.session) {
            self.warn("無法建立暫存資料夾", error.to_string());
            return;
        }
        self.clips += 1;
        let clip = self.session.join(format!("clip_{}.wav", self.clips));
        self.pending = Some((trim.title.clone(), trim.source.clone(), trim.range));
        self.document.bpm_hint = 0.0; // 指定的 BPM 是跟著歌的，不沿用上一首的。
        self.analyse(Some((trim.source.clone(), trim.range)), clip);
    }

    fn analyse_again(&mut self) {
        if let Some(clip) = self.document.music.as_ref().map(|music| music.clip.to_path_buf()) {
            self.analyse(None, clip);
        }
    }

    fn find_encoders(&mut self) {
        if self.settings.gpu {
            self.probe_encoders();
        }
    }

    /// 在背景實際試編一小段，看哪個顯示卡編碼器能用。結果只留到程式結束，每次開啟都重新確認。
    fn probe_encoders(&mut self) {
        if let (Some(program), false, None) = (&self.ffmpeg, self.probing, &self.encoders) {
            self.probing = true;
            tasks::find_encoders(self.outbox.clone(), program.clone());
        }
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save() {
            self.say(error);
        }
    }

    fn job(&self) -> Result<Job, String> {
        let document = &self.document;
        if document.active().next().is_none() {
            return Err("請先加入照片".into());
        }
        let missing: Vec<_> =
            document.active().filter(|item| item.found.is_none()).map(|item| item.photo.name.as_str()).collect();
        if !missing.is_empty() {
            return Err(format!("這些照片還沒有主體圓：\n{}", missing[..missing.len().min(10)].join("\n")));
        }
        let plan = document.plan()?;
        let total = plan.spans.last().map_or(0.0, |span| span.end);
        let clips = document
            .active()
            .zip(&plan.spans)
            .filter_map(|(item, _)| {
                Some(Clip {
                    path: item.photo.path.to_path_buf(),
                    subject: item.found?.circle,
                    date: document.date_text(item),
                })
            })
            .collect();
        Ok(Job {
            clips,
            spans: plan.spans,
            canvas: document.setup.canvas,
            target: Some(document.target_pixels()),
            fill: document.setup.fill,
            fps: document.setup.fps,
            quality: Quality {
                encoder: Encoder::X264,
                crf: document.setup.crf,
                fast: self.settings.fast,
            },
            audio: document.music.as_ref().map(|music| music.clip.to_path_buf()),
            fade: if document.setup.fade_on { document.setup.fade } else { (0.0, 0.0) },
            effects: document.setup.effects,
            beats: document.effect_beats(total),
            texts: document.setup.texts.clone(),
        })
    }

    fn export(&mut self, frame: &eframe::Frame) {
        let Some(program) = self.need_ffmpeg() else {
            return;
        };
        if let Err(error) = self.job() {
            return self.warn("還不能輸出", error);
        }
        self.player.stop();
        let output = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("輸出影片")
            .add_filter("MP4 影片", &["mp4"])
            .set_file_name(format!("{}.mp4", self.settings.output_name()))
            .save_file();
        let Some(mut output) = output else {
            return;
        };
        if !photo::has_extension(&output, &["mp4"]) {
            output.as_mut_os_string().push(".mp4");
            if output.exists() {
                return self.warn("輸出影片", format!("{} 已經存在，請換個檔名。", output.display()));
            }
        }
        if let Err(error) = self.export_to(program, output) {
            self.warn("還不能輸出", error);
        }
    }

    pub fn export_to(&mut self, program: PathBuf, output: PathBuf) -> Result<(), String> {
        let job = self.job()?;
        let hardware = self.settings.gpu.then(|| self.encoders.clone());
        let cancel = self.start("輸出影片");
        let total = clock(job.spans.last().map_or(0.0, |span| span.end));
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        let Size { width, height } = job.canvas;
        let about = format!("{name}　{width}×{height}　{} 張　{total}", job.spans.len());
        let mut log = format!("輸出 {about}");
        for (item, span) in self.document.active().zip(&job.spans).take(200) {
            log += &format!("\n{:9.3} → {:.3} 秒　{}", span.start, span.end, item.photo.name);
        }
        self.say(log);
        if let Some(busy) = &mut self.busy {
            busy.about = about;
        }
        tasks::export(self.outbox.clone(), program, output, job, hardware, cancel);
        Ok(())
    }

    fn undo(&mut self, forward: bool) {
        let before = self.document.items.clone();
        let step = self.keep_selection(|app| {
            if forward {
                app.history.redo(&mut app.document)
            } else {
                app.history.undo(&mut app.document)
            }
        });
        if let Some(name) = step {
            self.status = format!("已{}：{name}", if forward { "重做" } else { "復原" });
            self.show_change(&before);
        }
    }

    fn shortcuts(&mut self, ui: &Ui, frame: &eframe::Frame) {
        if egui::DragAndDrop::has_any_payload(ui.ctx()) {
            return; // 照片拖到一半時不能換掉選取的照片。
        }
        let typing = ui.ctx().egui_wants_keyboard_input();
        let pressed = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        // 正在輸入數字或文字時也一樣復原整個專案，而不是只復原那一格。
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            self.undo(true);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo(false);
        }
        if !typing {
            if pressed(Modifiers::NONE, Key::Delete) {
                self.remove_selected();
            }
            if pressed(Modifiers::NONE, Key::Space) {
                self.toggle_music();
            }
            self.photo_shortcuts(ui);
        }
        if pressed(Modifiers::NONE, Key::F3) {
            self.next_review();
        }
        if pressed(Modifiers::NONE, Key::F4) {
            self.mark_ok();
        }
        if pressed(Modifiers::COMMAND, Key::B) {
            self.toggle_library();
        }
        for (index, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4].into_iter().enumerate() {
            if pressed(Modifiers::COMMAND, key) {
                self.set_view(index);
            }
        }
        if pressed(Modifiers::COMMAND, Key::E) {
            self.export(frame);
        }
        self.project_shortcuts(ui, frame);
    }

    fn toggle_music(&mut self) {
        if !self.player.is_ready() {
            return;
        }
        if let Err(error) = self.player.toggle() {
            self.warn("無法播放", error);
        }
    }

    // ------------------------------------------------------------ 預覽

    fn previews(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(area);
        let divider = area.left() + area.width() * self.preview_split();
        let handle = Rect::from_center_size(pos2(divider, area.center().y), vec2(9.0, area.height()));
        let left = Rect::from_min_max(area.min, pos2(handle.left(), area.bottom()));
        let right = Rect::from_min_max(pos2(handle.right(), area.top()), area.max);
        let grip = layout::grip(ui, handle, "兩個預覽的分隔").on_hover_text("左右拖曳可調整兩邊的大小，雙擊恢復自動分配");
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.split = Some(((pointer.x - area.left()) / area.width()).clamp(0.2, 0.8));
        }
        if grip.double_clicked() {
            self.split = None;
        }

        let playing = self.update_live();
        let mut wanted = Vec::new();
        self.source_side(ui, left, &mut wanted);
        if playing {
            self.live_side(ui, right, &mut wanted);
        } else {
            self.output_side(ui, right, &mut wanted);
        }
        self.frames.want(wanted);
    }

    fn source_side(&mut self, ui: &mut Ui, area: Rect, wanted: &mut Vec<Want>) {
        ui.painter().rect_filled(area, 4.0, Color32::from_gray(20));
        let Some(item) = self.document.items.get(self.current) else {
            hint(ui, area, "選一張照片以預覽主體偵測結果");
            return;
        };
        let photo = item.photo.clone();
        let (shown, scale) = fit(area.shrink(4.0), photo.size);
        let want = Want {
            path: photo.path.clone(),
            view: View::Source,
            size: screen_size(photo.size, scale, ui.pixels_per_point()),
        };
        let stale = self.source_view.as_ref().is_none_or(|drawn| drawn.want != want);
        if stale {
            match self.frames.get(&want) {
                Some(Ok(frame)) => {
                    let image = frames::image(&frame, want.size);
                    show(ui, &mut self.source_view, "source", image, want.clone(), Vec::new());
                }
                Some(Err(error)) => hint(ui, area, &error),
                None => {}
            }
        }
        // 原圖還沒算好時先放縮圖，換照片才不會閃黑。
        let texture = match &self.source_view {
            Some(drawn) if drawn.want.path == photo.path => drawn.texture.id(),
            _ => photo.thumbnail.id(),
        };
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture, shown, whole, Color32::WHITE);
        wanted.push(want);

        let response = ui.interact(area, ui.scope_id().with("source"), Sense::click_and_drag());
        let to_photo = |pointer: Pos2| (pointer - shown.min) / scale;
        if self.picking {
            if response.hovered() {
                ui.set_cursor_icon(CursorIcon::Crosshair);
            }
            caption(&ui.painter_at(area), shown.min, "點一下主體中心（自動吸附）", Color32::from_white_alpha(215));
            if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.clicked()) {
                let point = to_photo(pointer);
                self.picking = false;
                self.status = "依點選位置定位中…".into();
                let point = (f64::from(point.x), f64::from(point.y));
                let usual = self.document.usual_radius();
                tasks::detect_near(self.outbox.clone(), photo.path.clone(), point, usual);
            }
        }
        let Some(found) = self.document.items[self.current].found else {
            hint(ui, area, "找不到主體，請按「點選主體位置」指定");
            return;
        };
        let mut circle = found.circle;
        let screen = |circle: Circle| {
            let center = shown.min + vec2(circle.x as f32, circle.y as f32) * scale;
            (center, circle.radius as f32 * scale)
        };
        let (center, radius) = screen(circle);
        if !self.picking {
            if let Some(pointer) = response.hover_pos() {
                ui.set_cursor_icon(match self.grab {
                    Some(Grab::SubjectSize) => CursorIcon::ResizeNwSe,
                    Some(_) => CursorIcon::Grabbing,
                    None if on_ring(pointer, center, radius) => CursorIcon::ResizeNwSe,
                    None => CursorIcon::Grab,
                });
                let (ticks, _) = wheel(ui);
                circle.radius *= 1.06_f64.powf(f64::from(ticks));
            }
            if response.drag_started() {
                if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                    self.grab = Some(if on_ring(origin, center, radius) {
                        Grab::SubjectSize
                    } else {
                        Grab::Subject((center - origin) / scale)
                    });
                }
            }
            if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
                let point = to_photo(pointer);
                match self.grab {
                    Some(Grab::Subject(offset)) => {
                        circle.x = f64::from(point.x + offset.x).clamp(0.0, f64::from(photo.size.width));
                        circle.y = f64::from(point.y + offset.y).clamp(0.0, f64::from(photo.size.height));
                    }
                    Some(Grab::SubjectSize) => {
                        circle.radius = f64::from(pointer.distance(center) / scale);
                    }
                    _ => {}
                }
            }
            if response.drag_stopped() {
                self.grab = None;
            }
        }
        circle.radius = circle.radius.max(4.0);
        if circle != found.circle {
            self.document.items[self.current].found = Some(Found {
                circle,
                method: Method::Manual,
                confidence: 1.0,
            });
        }
        let (center, radius) = screen(circle);
        ui.painter_at(area).extend(ring_shapes(center, radius, RED, false, Stroke::new(2.0, GREEN)));
    }

    fn output_side(&mut self, ui: &mut Ui, area: Rect, wanted: &mut Vec<Want>) {
        ui.painter().rect_filled(area, 4.0, Color32::from_gray(20));
        let canvas = self.document.setup.canvas;
        let (shown, scale) = fit(area.shrink(4.0), canvas);
        let Some(item) = self.document.items.get(self.current).cloned() else {
            hint(ui, area, "加入照片後，在這裡拖曳調整主體的位置與大小");
            return;
        };
        let Some(found) = item.found else {
            hint(ui, area, "這張還沒有主體圓");
            return;
        };
        let texts = self.document.setup.texts.visible(&self.document.date_text(&item), None);
        let want = Want {
            path: item.photo.path.clone(),
            view: View::Output {
                subject: found.circle,
                target: self.document.target_pixels(),
                canvas,
                fill: self.document.setup.fill,
            },
            size: screen_size(canvas, scale, ui.pixels_per_point()),
        };
        let current = |drawn: &Drawn, want: &Want| drawn.want == *want && drawn.texts == texts;
        if !self.output_view.as_ref().is_some_and(|drawn| current(drawn, &want)) {
            let ready = match self.frames.get(&want) {
                Some(Ok(frame)) => Some((want.clone(), frame)),
                Some(Err(error)) => {
                    hint(ui, area, &error);
                    None
                }
                None => self.frames.latest(&item.photo.path),
            };
            if let Some((want, frame)) = ready {
                if !self.output_view.as_ref().is_some_and(|drawn| current(drawn, &want)) {
                    let image = self.with_texts(&frame, want.size, &texts);
                    show(ui, &mut self.output_view, "output", image, want, texts.clone());
                }
            }
        }
        if let Some(drawn) = self.output_view.as_ref().filter(|drawn| drawn.want.path == item.photo.path) {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(drawn.texture.id(), shown, whole, Color32::WHITE);
        }
        ui.painter().rect_stroke(shown, 0.0, Stroke::new(1.0, Color32::from_white_alpha(70)), StrokeKind::Inside);
        wanted.push(want);
        self.edit_output(ui, area, shown, scale, found.circle.radius, &texts);
    }

    fn edit_output(&mut self, ui: &Ui, area: Rect, shown: Rect, scale: f32, native: f64, texts: &[overlay::Item]) {
        let canvas = self.document.setup.canvas;
        let response = ui.interact(area, ui.scope_id().with("output"), Sense::click_and_drag());
        let mut target = self.document.target_pixels();
        let screen = |target: Circle| {
            let center = shown.min + vec2(target.x as f32, target.y as f32) * scale;
            (center, target.radius as f32 * scale)
        };
        let (center, radius) = screen(target);
        let boxes: Vec<(Kind, Rect)> = texts
            .iter()
            .map(|item| {
                let [x, y, width, height] = overlay::bounds(item, canvas).map(|value| value as f32 * scale);
                (item.kind, Rect::from_min_size(shown.min + vec2(x, y), vec2(width, height)))
            })
            .collect();
        let text_at = |pointer: Pos2| boxes.iter().rev().find(|(_, area)| area.contains(pointer)).copied();
        let painter = ui.painter_at(area);
        if let Some(pointer) = response.hover_pos() {
            let text = text_at(pointer).filter(|_| self.grab.is_none());
            if let Some((_, area)) = text {
                let points =
                    [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom(), area.left_top()];
                painter.extend(Shape::dashed_line(&points, Stroke::new(1.2, AMBER), 5.0, 4.0));
            }
            ui.set_cursor_icon(match self.grab {
                Some(Grab::TargetSize) => CursorIcon::ResizeNwSe,
                Some(Grab::Text(..)) => CursorIcon::Move,
                Some(_) => CursorIcon::Grabbing,
                None if text.is_some() => CursorIcon::Move,
                None if on_ring(pointer, center, radius) => CursorIcon::ResizeNwSe,
                None => CursorIcon::Grab,
            });
            let (ticks, _) = wheel(ui);
            if ticks != 0.0 {
                let old = target.radius;
                target.radius *= 1.1_f64.powf(f64::from(ticks));
                // 滾過原始大小時先停在 100%，再滾一格才繼續。
                if (old - native) * (target.radius - native) < 0.0 {
                    target.radius = native;
                }
            }
        }
        if response.drag_started() {
            if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                self.grab = Some(match text_at(origin) {
                    Some((kind, area)) => Grab::Text(kind, area.center() - origin),
                    None if on_ring(origin, center, radius) => Grab::TargetSize,
                    None => Grab::Target(center - origin),
                });
            }
        }
        self.snapped = (false, false);
        if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            let free = ui.input(|input| input.modifiers.alt);
            let mut snap = |offset: Vec2| {
                let mut point = pointer + offset;
                self.snapped = (
                    !free && (point.x - shown.center().x).abs() < SNAP,
                    !free && (point.y - shown.center().y).abs() < SNAP,
                );
                if self.snapped.0 {
                    point.x = shown.center().x;
                }
                if self.snapped.1 {
                    point.y = shown.center().y;
                }
                let share = (point - shown.min) / shown.size();
                (f64::from(share.x), f64::from(share.y))
            };
            match self.grab {
                Some(Grab::Target(offset)) => {
                    let (x, y) = snap(offset);
                    (target.x, target.y) = (x * f64::from(canvas.width), y * f64::from(canvas.height));
                }
                Some(Grab::Text(kind, offset)) => {
                    let (x, y) = snap(offset);
                    let style = match kind {
                        Kind::Title => &mut self.document.setup.texts.title,
                        Kind::Date => &mut self.document.setup.texts.date,
                    };
                    (style.x, style.y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
                }
                Some(Grab::TargetSize) => {
                    target.radius = f64::from(pointer.distance(center) / scale);
                    if (target.radius - native).abs() <= native * 0.015 {
                        target.radius = native; // 拖到原始大小附近就吸住。
                    }
                }
                _ => {}
            }
        }
        let moving = matches!(self.grab, Some(Grab::Target(_) | Grab::Text(..)));
        if response.drag_stopped() {
            self.grab = None;
        }
        target.radius = target.radius.max(8.0);
        if target != self.document.target_pixels() {
            self.document.set_target_pixels(target);
        }

        if moving {
            let faint = Stroke::new(1.0, Color32::from_white_alpha(60));
            let hot = Stroke::new(1.5, PINK);
            painter.vline(shown.center().x, shown.y_range(), if self.snapped.0 { hot } else { faint });
            painter.hline(shown.x_range(), shown.center().y, if self.snapped.1 { hot } else { faint });
        }
        let (center, radius) = screen(target);
        #[cfg(test)]
        (self.output_center = center);
        painter.extend(ring_shapes(center, radius, CYAN, true, Stroke::new(1.0, CYAN)));
        let Size { width, height } = canvas;
        let Circle { x, y, radius } = target;
        let space = if shown.width() > 260.0 { "　" } else { "\n" }; // 直式的預覽放不下一整行。
        let place = format!("{width}×{height}{space}圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px");
        let below = caption(&painter, shown.min, place, Color32::from_white_alpha(200));
        let enlarged = radius > native * 1.001;
        let color = if enlarged { Color32::from_rgb(255, 179, 0) } else { Color32::from_rgb(139, 195, 74) };
        caption(&painter, below, percent(radius / native), color);
    }

    fn with_texts(&mut self, frame: &[u8], size: Size, texts: &[overlay::Item]) -> egui::ColorImage {
        if texts.is_empty() {
            return frames::image(frame, size);
        }
        let canvas = self.document.setup.canvas;
        if !matches!(&self.layers, Some((known, small, _)) if (*known, *small) == (canvas, size)) {
            self.layers = Some((canvas, size, Layers::new(canvas, size)));
        }
        let layer = self.layers.as_ref().and_then(|(_, _, layers)| layers.get(texts));
        let mut frame = frame.to_vec();
        if let Some(layer) = layer {
            layer.blend(&mut frame, size);
        }
        frames::image(&frame, size)
    }

    // ------------------------------------------------------------ 即時對拍預覽

    /// 播放中就把排程準備好；回傳現在要不要顯示即時畫面。
    fn update_live(&mut self) -> bool {
        if self.player.settle() || !self.player.is_playing() {
            if let Some(live) = self.live.take().filter(|_| self.player.is_open()) {
                // 暫停時選到剛才那張，方便直接調整；按停止或播完就留在原本那張。
                let photo = &live.items[live.photo].photo;
                let index = self.document.items.iter().position(|item| Arc::ptr_eq(&item.photo, photo));
                if let Some(index) = index {
                    self.select(index);
                }
            }
            return false;
        }
        self.context.request_repaint();
        if self.live.as_ref().is_none_or(|live| live.document != self.document) {
            let items: Vec<Item> = self.document.active().filter(|item| item.found.is_some()).cloned().collect();
            let complete = items.len() == self.document.active().count();
            self.live = match self.document.plan() {
                Ok(plan) if complete && !plan.spans.is_empty() => Some(Live {
                    beats: self.document.effect_beats(plan.spans[plan.spans.len() - 1].end),
                    document: self.document.clone(),
                    spans: plan.spans,
                    items,
                    photo: 0,
                }),
                _ => None,
            };
        }
        self.live.is_some()
    }

    fn live_side(&mut self, ui: &mut Ui, area: Rect, wanted: &mut Vec<Want>) {
        ui.painter().rect_filled(area, 4.0, Color32::from_gray(20));
        let Some(live) = &mut self.live else {
            return;
        };
        let document = &live.document;
        let canvas = document.setup.canvas;
        let (shown, scale) = fit(area.shrink(4.0), canvas);
        let size = screen_size(canvas, scale, ui.pixels_per_point());
        let time = self.player.position();
        let Ok(motion) = Motion::new(&live.spans, &live.beats, document.setup.effects) else {
            return;
        };
        let total = motion.duration();
        self.player.set_gain(if document.setup.fade_on { fade_gain(time, document.setup.fade, total) } else { 1.0 });
        let moment = motion.at(time);
        live.photo = moment.photo;
        let target = document.target_pixels();
        let want = |index: usize| {
            let item = &live.items[index];
            Some(Want {
                path: item.photo.path.clone(),
                view: View::Output {
                    subject: item.found?.circle,
                    target,
                    canvas,
                    fill: document.setup.fill,
                },
                size,
            })
        };
        let first = moment.previous.map_or(moment.photo, |(index, _)| index);
        wanted.splice(0..0, (first..live.spans.len().min(first + 8)).filter_map(want));
        let picture = |index: usize| self.frames.get(&want(index)?)?.ok();
        let current = picture(moment.photo);
        let previous = moment.previous.map(|(index, _)| picture(index));
        if let Some(current) = current.filter(|_| time < total) {
            let mut moment = moment;
            if matches!(previous, Some(None)) {
                moment.previous = None; // 前一張還沒算好就先不做轉場。
            }
            let small = f64::from(size.width) / f64::from(canvas.width);
            let texts = document.setup.texts.visible(&document.date_text(&live.items[moment.photo]), Some(time));
            let key = want(moment.photo).expect("已確認有主體圓");
            let same = |drawn: &Drawn| drawn.want == key && drawn.texts == texts;
            if !moment.is_plain() || !self.output_view.as_ref().is_some_and(same) {
                let previous = previous.flatten();
                let center = (target.x * small, target.y * small);
                let frame = if moment.is_plain() {
                    None
                } else {
                    Some(motion.compose(&moment, &current, previous.as_ref().map(|frame| &frame[..]), size, center))
                };
                let plain = moment.is_plain();
                let image = self.with_texts(frame.as_deref().unwrap_or(&current), size, &texts);
                show(ui, &mut self.output_view, "output", image, key, texts);
                if let Some(drawn) = self.output_view.as_mut().filter(|_| !plain) {
                    drawn.want.size = Size { width: 0, height: 0 }; // 帶效果的畫面不能當成原本那格重用。
                }
            }
        }
        if let Some(drawn) = &self.output_view {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(drawn.texture.id(), shown, whole, Color32::WHITE);
        }
        let response = ui.interact(area, ui.scope_id().with("live"), Sense::click());
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if response.on_hover_text("點一下暫停，並選到這張照片").clicked() {
            self.toggle_music();
        }
    }

    // ------------------------------------------------------------ 設定區

    fn subject_section(&mut self, ui: &mut Ui) {
        section(ui, "主體定位", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.weak("在左側照片上：圈內拖曳移動，圓周拖曳或滾輪縮放。");
                if let Some(found) = self.document.items.get(self.current).and_then(|item| item.found) {
                    let Circle { x, y, radius } = found.circle;
                    ui.monospace(format!("圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px"));
                }
            });
            ui.add_enabled_ui(self.current < self.document.items.len(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("重新偵測這張").clicked() {
                        self.detect_again(&BTreeSet::from([self.current]));
                    }
                    ui.toggle_value(&mut self.picking, "點選主體位置")
                        .on_hover_text("按下後在左側照片點一下主體中心，會自動吸附到圓形邊緣");
                });
            });
        });
    }

    fn music_section(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        section(ui, "音樂", |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("音樂檔…").clicked() {
                    let file = rfd::FileDialog::new().set_parent(frame).add_filter("音樂與影片", &audio::EXTENSIONS).pick_file();
                    self.open_files(file.into_iter().collect());
                }
                if ui.button("從 YouTube…").on_hover_text("貼上影片連結，下載聲音後可以框選要用的段落").clicked() {
                    self.ask_youtube();
                }
                if let Some(music) = self.document.music.clone() {
                    if ui.button("重新選取片段…").on_hover_text("用同一個音源重新框選要用的段落").clicked() {
                        self.open_track(music.title.clone(), music.source.clone(), Some(music.range));
                    }
                    let (start, end) = music.range;
                    ui.label(format!("{}　[{} → {}]", music.title, clock(start), clock(end)));
                } else {
                    ui.weak("尚未選擇音樂");
                }
            });
            let Some(music) = self.document.music.clone() else {
                return;
            };
            ui.horizontal_wrapped(|ui| {
                ui.set_row_height(28.0); // 節拍圖示比按鈕高，整列一起置中。
                let playing = self.player.is_playing();
                let button = egui::Button::new(if playing { "⏸ 暫停" } else { "▶ 播放" });
                let hover = "播放目前的片段，右側會跟著音樂即時換照片（空白鍵）；\n在畫面上點一下就暫停，並跳到那張照片";
                if ui.add_enabled(self.player.is_ready(), button).on_hover_text(hover).clicked() {
                    self.toggle_music();
                }
                let stop = ui.add_enabled(self.player.is_open(), egui::Button::new("⏹ 停止"));
                if stop.on_hover_text("停止並回到開頭，下次播放從頭開始").clicked() {
                    self.player.stop();
                }
                self.beat_icon(ui, &music);
                ui.monospace(format!("{} / {}", clock(self.player.position()), clock(music.duration)));
                ui.label(RichText::new(format!("{:.1} BPM", music.bpm)).strong());
                ui.weak(format!("{} 個拍點", music.beats.len()));
            });
            ui.horizontal_wrapped(|ui| {
                let title = title(ui, "指定 BPM", 64.0);
                let field = egui::DragValue::new(&mut self.document.bpm_hint)
                    .range(0.0..=400.0)
                    .speed(0.2)
                    .max_decimals(1)
                    .custom_formatter(|value, _| if value < 1.0 { "自動".into() } else { format!("{value:.1}") });
                ui.add(field).labelled_by(title);
                let round = |bpm: f64| (bpm * 10.0).round() / 10.0;
                if ui.button("分析拍點").clicked() {
                    self.analyse_again();
                }
                if ui.button("BPM ×2").clicked() {
                    self.document.bpm_hint = round(music.bpm * 2.0);
                    self.analyse_again();
                }
                if ui.button("BPM ÷2").clicked() {
                    self.document.bpm_hint = round(music.bpm / 2.0);
                    self.analyse_again();
                }
            });
            // 鋪滿整首時照片一定剛好放完，不必提醒。
            let strict = self.document.setup.uniform || !self.document.setup.fit;
            if let Some(need) = self.document.need().filter(|_| strict) {
                let (photos, fits, seconds) = (need.photos, need.fits, need.seconds);
                let have = music.duration;
                if fits < photos {
                    let text = format!(
                        "⚠ 音樂只有 {have:.2} 秒，放得下 {fits} 張，剩下 {} 張會用不到（需要 {seconds:.2} 秒）。\
                         按「重新選取片段…」勾選「固定長度」，就能用推薦的長度框選。",
                        photos - fits
                    );
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                } else {
                    let rest = have - seconds;
                    let rest = if rest > 0.05 { format!("，尾巴多 {rest:.2} 秒") } else { String::new() };
                    ui.weak(format!("✓ 音樂 {have:.2} 秒夠放完 {photos} 張（需要 {seconds:.2} 秒{rest}）"));
                }
            }
        });
    }

    /// 跟著拍子彈起再衰減的音波。沒在播放時以較小的灰色幅度示意速度，暫停就停在原地。
    fn beat_icon(&self, ui: &mut Ui, music: &Music) {
        const BARS: [f32; 6] = [0.40, 0.72, 1.0, 0.80, 0.55, 0.34];
        let playing = self.player.is_playing();
        let idle = !self.player.is_open();
        let (mut beat, mut pulse) = (0, 0.0);
        if playing || idle {
            let time = if playing { self.player.position() } else { ui.input(|input| input.time) };
            let bpm = if self.document.bpm_hint > 0.0 { self.document.bpm_hint } else { music.bpm };
            let next = music.beats.partition_point(|&beat| beat <= time);
            let tracked = playing && (bpm - music.bpm).abs() < 0.06 && (1..music.beats.len()).contains(&next);
            let beats = if tracked {
                let (last, next_beat) = (music.beats[next - 1], music.beats[next]);
                (next - 1) as f64 + (time - last) / (next_beat - last)
            } else {
                time * bpm / 60.0
            };
            beat = beats as usize;
            pulse = (-4.0 * beats.fract()).exp() as f32;
        }
        let strength = pulse * if playing { 0.78 } else { 0.34 };
        let color = if playing { AMBER } else { ui.visuals().weak_text_color() };
        let (area, _) = ui.allocate_exact_size(vec2(52.0, 28.0), Sense::hover());
        let step = area.width() / BARS.len() as f32;
        for index in 0..BARS.len() {
            // 奇偶拍左右相反，連續的拍子看起來才有變化。
            let share = BARS[if beat % 2 == 0 { index } else { BARS.len() - 1 - index }];
            let height = (0.16 + (0.10 + strength) * share).min(1.0) * area.height();
            let center = pos2(area.left() + (index as f32 + 0.5) * step, area.center().y);
            ui.painter().rect_filled(Rect::from_center_size(center, vec2(4.8, height)), 2.4, color);
        }
        if idle {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn target_section(&mut self, ui: &mut Ui) {
        section(ui, "成品中的主體位置與大小", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.weak("在右側畫布上：圈內拖曳移動，圓周拖曳或滾輪縮放。靠近中線會吸住，按住 Alt 暫時不吸。");
                let Circle { x, y, radius } = self.document.target_pixels();
                ui.monospace(format!("圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px"));
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("置中 X").on_hover_text("左右置中，上下位置不變").clicked() {
                    self.document.setup.target.x = 0.5;
                }
                if ui.button("置中 Y").on_hover_text("上下置中，左右位置不變").clicked() {
                    self.document.setup.target.y = 0.5;
                }
                if ui.button("填滿 80%").clicked() {
                    self.document.setup.target = Document::default().setup.target;
                }
                let found = self.document.items.get(self.current).and_then(|item| item.found);
                let native = ui.add_enabled(found.is_some(), egui::Button::new("原始大小 100%"));
                if native.on_hover_text("讓這張以原始像素呈現，不重新取樣").clicked() {
                    if let Some(found) = found {
                        let radius = found.circle.radius;
                        let target = self.document.target_pixels();
                        self.document.set_target_pixels(Circle { radius, ..target });
                    }
                }
            });
            let scales: Vec<f64> = self.document.scales().collect();
            if !scales.is_empty() {
                let lowest = scales.iter().copied().fold(f64::MAX, f64::min) * 100.0;
                let highest = scales.iter().copied().fold(0.0, f64::max) * 100.0;
                let reduced = scales.iter().filter(|&&scale| scale < 0.999).count();
                let radius = self.document.target_pixels().radius;
                let found = self.document.items.get(self.current).and_then(|item| item.found);
                let here = found.map_or("此張 —".into(), |found| percent(radius / found.circle.radius));
                let text = format!("縮放（原圖 = 100%）：{here}　｜　全部 {lowest:.0}%～{highest:.0}%");
                if reduced > 0 {
                    let text = format!("{text}　⚠ {reduced} 張被縮小，按「依原圖解析度」放大畫布即可保留細節");
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                } else {
                    ui.label(format!("{text}　✓ 每一張的主體像素都不少於原圖"));
                }
            }
        });
    }

    fn output_section(&mut self, ui: &mut Ui) {
        section(ui, "剪輯與輸出", |ui| {
            let mut resync = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("節奏模式");
                resync |= ui.selectable_value(&mut self.document.setup.uniform, false, "拍點對齊").changed();
                resync |= ui.selectable_value(&mut self.document.setup.uniform, true, "固定節奏（每張等長）").changed();
            });
            let document = &mut self.document;
            ui.horizontal_wrapped(|ui| {
                resync |= number(ui, "每張幾拍", &mut document.setup.beats_per_photo, 1..=32, 0.05, "").changed();
                if document.setup.uniform {
                    number(ui, "每張", &mut document.setup.step, 0.05..=10.0, 0.005, " 秒");
                } else {
                    number(ui, "略過前幾拍", &mut document.setup.offset, 0..=512, 0.1, "");
                    ui.checkbox(&mut document.setup.fit, "鋪滿整首");
                }
                ui.checkbox(&mut document.setup.fill_audio, "最後一張撐到結尾");
            });
            if resync {
                document.sync_step();
            }
            if document.music.is_some() && document.active().next().is_some() {
                match document.plan() {
                    Ok(plan) => {
                        let total = plan.spans.last().map_or(0.0, |span| span.end);
                        ui.weak(format!("{} 張，影片長 {}", plan.spans.len(), clock(total)));
                    }
                    Err(error) => {
                        ui.colored_label(ui.visuals().warn_fg_color, error);
                    }
                }
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let title = title(ui, "解析度", 150.0);
                let Size { width, height } = document.setup.canvas;
                let label = PRESETS
                    .iter()
                    .find(|preset| (preset.0, preset.1) == (width, height))
                    .map_or("自訂".into(), |preset| format!("{width}×{height} {}", preset.2));
                let presets = egui::ComboBox::from_id_salt("preset").selected_text(label).show_ui(ui, |ui| {
                    for (width, height, name) in PRESETS {
                        let size = Size { width, height };
                        ui.selectable_value(&mut document.setup.canvas, size, format!("{width}×{height} {name}"));
                    }
                });
                presets.response.labelled_by(title);
                let Size { width, height } = &mut document.setup.canvas;
                for (label, side) in [("寬", width), ("高", height)] {
                    // 編碼器只接受偶數的寬高。
                    if number(ui, label, side, 64..=7680, 2.0, "").changed() {
                        *side &= !1;
                    }
                }
                let button = ui.button("依原圖解析度");
                let hover = "維持目前構圖，把畫布放大到剛好每一張都不必縮小";
                if button.on_hover_text(hover).clicked() {
                    match document.native_canvas() {
                        Some(size) if size.width.max(size.height) <= 7680 => {
                            document.setup.canvas = size;
                            self.status = format!("解析度設為 {}×{}，主體最大的那張剛好 100%", size.width, size.height);
                        }
                        Some(size) => {
                            let text = format!(
                                "需要 {}×{}，超過上限 7680。\n把成品中的主體調大一點，需要的畫布就會變小。",
                                size.width, size.height
                            );
                            self.notice = Some(("畫布太大".into(), text));
                        }
                        None => self.notice = Some(("還不能計算".into(), "請先加入照片並完成偵測".into())),
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("補邊");
                for (fill, name) in [(Fill::Blur, "模糊底圖"), (Fill::Black, "黑邊"), (Fill::Edge, "邊緣延伸")] {
                    ui.selectable_value(&mut document.setup.fill, fill, name);
                }
                number(ui, "FPS", &mut document.setup.fps, 10..=60, 0.1, "");
                number(ui, "畫質 CRF", &mut document.setup.crf, 0..=51, 0.1, "")
                    .on_hover_text("越小畫質越好、檔案越大；18 幾乎看不出差別");
            });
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
                if self.settings.gpu {
                    let encoder = self.encoders.as_ref().map(|report| report.encoder);
                    match encoder {
                        _ if self.probing => ui.weak("檢查中…"),
                        Some(Some(encoder)) => ui.weak(format!("✓ {}", encoder.label())),
                        _ => ui.weak("沒有可用的，會用處理器"),
                    };
                    if let Some(version) = self.encoders.as_ref().and_then(Report::driver_needed) {
                        ui.weak(format!("（NVENC 需要 {version} 以上的 NVIDIA 驅動）"));
                    }
                }
            });
        });
    }

    fn effects_section(&mut self, ui: &mut Ui) {
        let document = &mut self.document;
        section(ui, "節拍效果與音樂淡化", |ui| {
            ui.checkbox(&mut document.setup.effects.on, "節拍動態效果");
            ui.add_enabled_ui(document.setup.effects.on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let effects = &mut document.setup.effects;
                    number(ui, "拍點放大", &mut effects.zoom, 0.0..=30.0, 0.1, " %")
                        .on_hover_text("踩到拍點時放大多少再縮回，以主體為中心；0 是不縮放");
                    number(ui, "閃光", &mut effects.flash, 0.0..=80.0, 0.3, " %").on_hover_text(
                        "踩到拍點時的閃光強度；0 是不閃。\n為了避免造成光敏感觀眾不適，每秒最多閃不到 3 次",
                    );
                    ui.label("時機");
                    ui.selectable_value(&mut effects.trigger, Trigger::Beat, "每一拍");
                    ui.selectable_value(&mut effects.trigger, Trigger::Cut, "換照片時");
                    ui.label("轉場");
                    for (transition, name) in
                        [(Transition::None, "無（直接切）"), (Transition::Fade, "淡化"), (Transition::Slide, "滑動")]
                    {
                        ui.selectable_value(&mut effects.transition, transition, name);
                    }
                    ui.add_enabled_ui(effects.transition != Transition::None, |ui| {
                        number(ui, "轉場長度", &mut effects.transition_seconds, 0.03..=2.0, 0.01, " 秒")
                            .on_hover_text("最長不超過該張照片時間的一半");
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut document.setup.fade_on, "音樂淡入淡出");
                ui.add_enabled_ui(document.setup.fade_on, |ui| {
                    number(ui, "淡入", &mut document.setup.fade.0, 0.0..=20.0, 0.02, " 秒");
                    number(ui, "淡出", &mut document.setup.fade.1, 0.0..=20.0, 0.02, " 秒");
                });
            });
        });
    }

    fn text_section(&mut self, ui: &mut Ui) {
        section(ui, "文字", |ui| {
            let fonts = &mut self.fonts;
            let texts = &mut self.document.setup.texts;
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut texts.title.on, "標題");
                ui.add_enabled_ui(texts.title.on, |ui| {
                    let field = egui::TextEdit::singleline(&mut texts.title_text).hint_text("要顯示的標題文字");
                    ui.add(field.desired_width(180.0));
                    let title = title(ui, "顯示", 64.0);
                    let field = egui::DragValue::new(&mut texts.title_seconds)
                        .range(0.0..=600.0)
                        .speed(0.05)
                        .custom_formatter(|value, _| if value == 0.0 { "整支影片".into() } else { format!("{value:.1} 秒") })
                        .custom_parser(seconds);
                    ui.add(field).labelled_by(title).on_hover_text("從影片開頭顯示幾秒；調到 0 就是整支影片");
                    style_row(ui, "title", &mut texts.title, fonts);
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut texts.date.on, "拍攝日期");
                ui.add_enabled_ui(texts.date.on, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut texts.date_format).desired_width(140.0))
                        .on_hover_text("yyyy 年　MM 月　dd 日　HH 時　mm 分　ss 秒，其他文字原樣保留");
                    style_row(ui, "date", &mut texts.date, fonts);
                });
            });
            let recorded = |item: &&Item| matches!(item.photo.taken, Some((_, TimeSource::Taken)));
            let unknown = self.document.active().filter(|item| !recorded(item)).count();
            let texts = &self.document.setup.texts;
            if texts.date.on && unknown > 0 {
                ui.weak(format!("有 {unknown} 張沒有相機寫入的拍攝時間，不會顯示日期。"));
            }
            if texts.title.on && texts.title_text.trim().is_empty() {
                ui.weak("輸入標題後，可以直接在右側預覽上拖曳位置。");
            } else if texts.is_active() {
                ui.weak("直接在右側預覽上拖曳文字就能調整位置。");
            }
        });
    }

    // ------------------------------------------------------------ 視窗

    fn dialogs(&mut self, frame: &eframe::Frame) {
        let context = self.context.clone();
        if let Some(trim) = &mut self.trim {
            match trim.show(&context) {
                Some(Choice::Use) => {
                    if let Some(trim) = self.trim.take() {
                        self.accept_trim(trim);
                    }
                }
                Some(Choice::Cancel) => self.trim = None,
                None => {}
            }
        }
        self.leave_dialog(frame);
        self.youtube_dialog(frame);
        let wait = Duration::from_millis(250);
        let mut on_top = false;
        if let Some(busy) = self.busy.as_ref().filter(|busy| busy.started.elapsed() < wait) {
            // 一下子就做完的事不必閃過一個視窗，但仍然要擋住操作。
            let modal = egui::Modal::new(egui::Id::unique("busy")).backdrop_color(Color32::TRANSPARENT);
            on_top = modal.frame(egui::Frame::NONE).show(&context, |_| {}).is_top_modal;
            context.request_repaint_after(wait.saturating_sub(busy.started.elapsed()));
        } else if let Some(busy) = &self.busy {
            let modal = egui::Modal::new(egui::Id::unique("busy")).show(&context, |ui| {
                ui.set_width(460.0);
                ui.heading(busy.title);
                if !busy.about.is_empty() {
                    ui.label(&busy.about);
                }
                ui.label(RichText::new(&busy.stage).strong());
                ui.add(egui::ProgressBar::new(busy.progress).show_percentage().animate(true));
                let passed = busy.started.elapsed().as_secs_f64();
                let minutes = |seconds: f64| format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60);
                let mut text = format!("已用 {}", minutes(passed));
                if busy.progress >= 0.03 && passed >= 2.0 {
                    let share = f64::from(busy.progress); // 太早估會亂跳。
                    text += &format!("　剩餘約 {}", minutes((passed * (1.0 - share) / share).round()));
                }
                ui.horizontal(|ui| {
                    ui.weak(text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let stopping = busy.cancel.load(Ordering::Relaxed);
                        let label = if stopping { "正在停止…" } else { "取消" };
                        if ui.add_enabled(!stopping, egui::Button::new(label)).clicked() {
                            busy.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
            });
            on_top = modal.is_top_modal;
        }
        if let Some(busy) = self.busy.as_ref().filter(|_| on_top && context.input(|input| input.key_pressed(Key::Escape))) {
            busy.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(path) = self.exported.clone() {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("exported")).show(&context, |ui| {
                ui.set_width(420.0);
                ui.heading("影片完成了");
                ui.label(path.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("播放").clicked() {
                        open_with_system(&path, false);
                        close = true;
                    }
                    if ui.button("開啟資料夾").clicked() {
                        open_with_system(&path, true);
                        close = true;
                    }
                    close |= ui.button("關閉").clicked();
                });
            });
            if close || modal.should_close() {
                self.exported = None;
            }
        }
        if self.show_settings {
            self.settings_dialog(frame);
        }
        if let Some((title, text)) = &self.notice {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("notice")).show(&context, |ui| {
                ui.set_width(420.0);
                ui.heading(title);
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| ui.label(text));
                close = ui.button("知道了").clicked() || ui.input(|input| input.key_pressed(Key::Enter));
            });
            if close || modal.should_close() {
                self.notice = None;
            }
        }
    }
}

fn hint(ui: &Ui, area: Rect, text: &str) {
    let color = Color32::from_gray(140);
    ui.painter_at(area).text(area.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), color);
}

fn show(
    ui: &Ui,
    view: &mut Option<Drawn>,
    name: &str,
    image: egui::ColorImage,
    want: Want,
    texts: Vec<overlay::Item>,
) {
    match view {
        Some(drawn) => {
            drawn.texture.set(image, TextureOptions::LINEAR);
            drawn.want = want;
            drawn.texts = texts;
        }
        None => {
            let texture = ui.ctx().load_texture(name, image, TextureOptions::LINEAR);
            *view = Some(Drawn { want, texts, texture });
        }
    }
}

fn style_row(ui: &mut Ui, id: &str, style: &mut overlay::Style, fonts: &mut Option<Vec<String>>) {
    number(ui, "大小", &mut style.size, 1.0..=40.0, 0.05, " %")
        .on_hover_text("以畫面短邊的百分比計算，換解析度時比例不變");
    ui.color_edit_button_srgb(&mut style.color).on_hover_text("文字顏色");
    ui.checkbox(&mut style.bold, "粗體");
    let label = if style.font.is_empty() { "系統字型" } else { &style.font }.to_owned();
    let title = title(ui, "字型", 156.0);
    let menu = egui::ComboBox::from_id_salt(("font", id)).selected_text(label).width(150.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut style.font, String::new(), "系統字型");
        for name in fonts.get_or_insert_with(overlay::families) {
            ui.selectable_value(&mut style.font, name.clone(), name.as_str());
        }
    });
    menu.response.labelled_by(title);
    let hints = ["文字中心的水平位置，50% 是正中央", "文字中心的垂直位置，50% 是正中央"];
    for ((name, place), hint) in [("X", &mut style.x), ("Y", &mut style.y)].into_iter().zip(hints) {
        let mut percent = *place * 100.0;
        if number(ui, name, &mut percent, 0.0..=100.0, 0.1, " %").on_hover_text(hint).changed() {
            *place = percent / 100.0;
        }
    }
}

/// 解讀輸入的秒數；單位可寫可不寫。
fn seconds(text: &str) -> Option<f64> {
    text.trim().trim_end_matches('秒').trim().parse().ok()
}

/// 用預設的程式開啟檔案，或開啟所在的資料夾並選到它。
#[cfg(windows)]
fn open_with_system(path: &Path, folder: bool) {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let mut command = std::process::Command::new(Path::new(&root).join("explorer.exe"));
    if folder {
        // 檔案總管只認得整段寫在一起的參數，標準的引號規則會讓它開到別的地方。
        let mut target = std::ffi::OsString::from("/select,\"");
        target.push(path);
        target.push("\"");
        command.raw_arg(target);
    } else {
        command.arg(path);
    }
    let _ = command.spawn();
}

#[cfg(not(windows))]
fn open_with_system(_: &Path, _: bool) {}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.receive();
        self.sync_player();
        self.check_close(ui);
        self.update_title();
        let dropped: Vec<PathBuf> = dropped_files(ui);
        let modal = self.busy.is_some()
            || self.trim.is_some()
            || self.notice.is_some()
            || self.exported.is_some()
            || self.storage.asking.is_some()
            || self.youtube.open
            || self.show_settings;
        if !dropped.is_empty() && !modal {
            self.open_files(dropped);
        }
        if !modal {
            self.shortcuts(ui, frame);
        }

        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                self.project_menu(ui, frame);
                self.edit_menu(ui);
                self.view_menu(ui);
                self.tools_menu(ui, frame);
            });
        });
        egui::Panel::bottom("actions").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("⚙ 設定…").clicked() {
                    self.open_settings();
                }
                let undo = self.history.undo_name();
                let button = ui.add_enabled(undo.is_some(), egui::Button::new("↶ 復原"));
                if button.on_hover_text(format!("復原：{}（Ctrl+Z）", undo.unwrap_or_default())).clicked() {
                    self.undo(false);
                }
                let redo = self.history.redo_name();
                let button = ui.add_enabled(redo.is_some(), egui::Button::new("↷ 重做"));
                if button.on_hover_text(format!("重做：{}（Ctrl+Y）", redo.unwrap_or_default())).clicked() {
                    self.undo(true);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let export = egui::Button::new(RichText::new("產生影片…").strong().size(16.0));
                    if ui.add(export).on_hover_text("Ctrl+E").clicked() {
                        self.export(frame);
                    }
                    let ready = self.player.is_ready() && !self.document.items.is_empty();
                    let preview = egui::Button::new(RichText::new("▶ 預覽").size(16.0));
                    let preview = ui.add_enabled(ready, preview);
                    if preview.on_hover_text("從頭跟著音樂播放成品的樣子，不會存檔").clicked() {
                        if let Err(error) = self.player.play(0.0, None) {
                            self.warn("無法播放", error);
                        }
                    }
                    ui.add(egui::Label::new(RichText::new(&self.status).weak()).truncate());
                });
            });
            ui.add_space(4.0);
        });
        self.left_side(ui, frame);
        egui::CentralPanel::default().show(ui, |ui| {
            self.pinned_previews(ui);
            egui::CentralPanel::no_frame().show(ui, |ui| {
                let page = egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.add_space(6.0);
                    self.music_section(ui, frame);
                    self.subject_section(ui);
                    self.target_section(ui);
                    self.output_section(ui);
                    self.effects_section(ui);
                    self.text_section(ui);
                    if !self.log.is_empty() {
                        egui::CollapsingHeader::new("紀錄").show(ui, |ui| {
                            for line in &self.log {
                                ui.label(RichText::new(line).small());
                            }
                        });
                    }
                });
                self.page_height = page.content_size.y;
            });
        });
        self.dialogs(frame);

        let holding = self.busy.is_some() || ui.input(|input| input.pointer.any_down());
        self.history.observe(&self.document, holding);
        if self.history.is_pending() {
            self.context.request_repaint_after(Duration::from_millis(320));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(busy) = &self.busy {
            busy.cancel.store(true, Ordering::Relaxed);
        }
        self.player.load(None);
        let _ = std::fs::remove_dir_all(&self.session);
    }
}

fn dropped_files(ui: &Ui) -> Vec<PathBuf> {
    ui.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect())
}

#[cfg(test)]
impl App {
    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn is_trimming(&self) -> bool {
        self.trim.is_some()
    }

    pub fn trim(&self) -> &Trim {
        self.trim.as_ref().unwrap()
    }

    pub fn is_playable(&self) -> bool {
        self.player.is_ready()
    }

    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// 右側預覽裡主體圓心的螢幕位置。
    pub fn output_center(&self) -> Pos2 {
        self.output_center
    }
}
