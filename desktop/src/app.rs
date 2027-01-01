//! 主視窗：左邊素材、中間預覽、右邊屬性、下面多軌時間軸。

mod inspector;
mod layout;
pub mod library;
mod menus;
mod photos;
mod preferences;
mod project;
mod recovery;
mod studio;
mod timeline;
mod viewer;
pub mod setup;
mod youtube;

use self::{
    inspector::{section, Tab},
    library::Shelf,
    photos::List,
    project::{is_project, Next, Storage},
    recovery::Recovery,
    studio::Studio,
    timeline::Timeline,
    viewer::Viewer,
    setup::Setup,
    youtube::Import,
};
use crate::{
    film::Films,
    icons::{self, Icon},
    model::{Document, History, Item, Media, Plan},
    player::Monitor,
    settings::Settings,
    tasks::{self, Message, Outbox, Picked},
    theme,
    trim::{clock, Choice, Trim},
};
use eframe::egui::{self, Color32, Key, Modifiers, Pos2, RichText, TextureOptions, Ui};
use mirrorbeat::{
    alignment::{Circle, Size},
    audio,
    encoders::{Encoder, Report},
    photo::{self, is_photo, TimeSource},
    project::{Footage, Shot, Sound},
    video::{self, is_video},
};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver},
        Arc,
    },
    time::{Duration, Instant},
};

pub const NAME: &str = "MirrorBeat 對拍剪輯器";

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

/// 主畫面以外選取的片段。主畫面選了哪些記在 selected。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Layer(u64),
    Sound(u64),
    Title(usize),
}

pub struct App {
    context: egui::Context,
    outbox: Outbox,
    inbox: Receiver<Message>,
    settings: Settings,
    setup: Setup,
    ffmpeg: Option<PathBuf>,
    encoders: Option<Report>,
    probing: bool,
    document: Document,
    history: History,
    storage: Storage,
    /// 排好的時間表，與它是照哪一份內容排的。
    planned: Option<(Document, Arc<Plan>)>,
    /// 主畫面目前的片段，預覽顯示的就是它。
    current: usize,
    /// 主畫面選取的片段。
    selected: BTreeSet<usize>,
    pick: Option<Pick>,
    tab: Tab,
    list: List,
    autosort: bool,
    review_only: bool,
    viewer: Viewer,
    films: Films,
    timeline: Timeline,
    fonts: Option<Vec<String>>,
    /// 剛加入標題，要把游標放進文字欄位。
    focus_title: bool,
    /// 正在拖曳的 BPM 欄位，放開才重新分析。
    tempo: Option<(u64, f64)>,
    player: Monitor,
    studio: Studio,
    trim: Option<Trim>,
    shelf: Shelf,
    youtube: Import,
    busy: Option<Busy>,
    notice: Option<(String, String)>,
    /// 正在加入的這一批裡，有哪些檔案沒有用到；加入完才說。
    remarks: Vec<String>,
    exported: Option<PathBuf>,
    show_settings: bool,
    show_log: bool,
    status: String,
    log: Vec<String>,
    recovery: Recovery,
    /// 這次執行的工作資料夾，結束時會整包刪掉。
    session: PathBuf,
    clips: usize,
    /// 最後一次按在左邊的素材上；方向鍵才知道要給誰。要用 is_list_active 問，收起來的清單不算。
    materials: bool,
}

impl App {
    pub fn new(context: &egui::Context, settings: Settings, files: Vec<PathBuf>) -> Self {
        let (sender, inbox) = channel();
        theme::apply(context);
        let document = Document::default();
        let outbox = Outbox {
            sender,
            context: context.clone(),
        };
        let recovery = Recovery::new(&settings, &outbox);
        let shelf = Shelf::new(settings.folder.as_deref());
        let mut app = Self {
            context: context.clone(),
            outbox,
            inbox,
            settings,
            setup: Setup::default(),
            ffmpeg: None,
            encoders: None,
            probing: false,
            history: History::new(&document),
            document,
            storage: Storage::default(),
            planned: None,
            current: 0,
            selected: BTreeSet::new(),
            pick: None,
            tab: Tab::default(),
            list: List::default(),
            autosort: true,
            review_only: false,
            viewer: Viewer::new(context.clone()),
            films: Films::new(context.clone()),
            timeline: Timeline::default(),
            fonts: None,
            focus_title: false,
            tempo: None,
            player: Monitor::default(),
            studio: Studio::default(),
            trim: None,
            shelf,
            youtube: Import::default(),
            busy: None,
            notice: None,
            remarks: Vec::new(),
            exported: None,
            show_settings: false,
            show_log: false,
            status: String::new(),
            log: Vec::new(),
            session: recovery.folder(),
            recovery,
            clips: 0,
            materials: true,
        };
        app.start_setup();
        if app.ffmpeg.is_some() {
            app.status = "把照片、影片或音樂拖進視窗就可以開始".into();
        }
        app.start_up(files);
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

    /// 接在剛才那句話後面。用 say 的話，同一格先說的會被蓋掉而看不到。
    fn say_more(&mut self, text: impl Into<String>) {
        let before = std::mem::take(&mut self.status);
        self.say(text);
        if !before.is_empty() {
            self.status = format!("{before}　{}", self.status);
        }
    }

    /// 前一個訊息還沒看完時接在後面，不能蓋掉它。
    fn warn(&mut self, title: &str, text: impl Into<String>) {
        let text = text.into();
        match &mut self.notice {
            Some((first, old)) if *first != title || *old != text => *old += &format!("\n\n{title}：\n{text}"),
            _ => self.notice = Some((title.into(), text)),
        }
    }

    fn start(&mut self, title: &'static str) -> Arc<AtomicBool> {
        self.player.pause();
        self.stop_audition();
        self.begin_work(title)
    }

    /// 開始一件不影響播放的工作。
    fn begin_work(&mut self, title: &'static str) -> Arc<AtomicBool> {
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

    /// 排好的時間表；內容變了才重排。
    fn plan(&mut self) -> Arc<Plan> {
        match &self.planned {
            Some((document, plan)) if *document == self.document => plan.clone(),
            _ => {
                let plan = Arc::new(self.document.plan());
                self.planned = Some((self.document.clone(), plan.clone()));
                plan
            }
        }
    }

    /// 播放的總長度，也就是影片的長度；主畫面還沒有東西時先聽得到音樂。
    fn length(&mut self) -> f64 {
        let total = self.plan().total();
        if total > 0.0 {
            return total;
        }
        self.document.songs.iter().map(|song| song.sound.end()).fold(0.0, f64::max)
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
                Message::Media(media, failed) => {
                    self.add_media(media);
                    for remark in std::mem::take(&mut self.remarks) {
                        self.say_more(remark);
                    }
                    self.mention_failed(&failed);
                    self.import_waiting();
                }
                Message::Opened(opening) => self.show_project(*opening),
                Message::Saved(path, saved) => self.finish_save(path, saved),
                Message::Downloaded(download) => self.downloaded(download),
                Message::Track(track) => {
                    self.busy = None;
                    let editing = track.source.editing.as_ref().map(|editing| &*editing.clip);
                    self.shelf.select(track.source.track.as_deref(), editing);
                    let ends = self.document.photo_ends(track.bpm, track.source.target);
                    self.trim = Some(Trim::new(track, ends));
                }
                Message::Picked(picked) => self.use_picked(*picked),
                Message::Library(event) => self.library_event(event),
                Message::Setup(event) => self.setup_event(event),
                Message::Wave(path, cancel, decoded) => self.use_wave(path, &cancel, decoded),
                Message::Pulse(path, range, bpm_hint, pulse) => self.use_pulse(&path, range, bpm_hint, pulse),
                Message::Found(id, found) => {
                    if let Some(item) = self.document.item_mut(id) {
                        item.shot.found = Some(found);
                        let Circle { x, y, radius } = found.circle;
                        let text = format!("已定位 {}：圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px", item.media.name);
                        self.say(text);
                    }
                }
                Message::Detected(results, cancel) => {
                    // 偵測已送回但還沒套用時按取消，也不能留下變換。
                    if cancel.load(Ordering::Relaxed) {
                        self.busy = None;
                        self.say("已取消：偵測圓鏡");
                    } else {
                        self.use_detected(results);
                    }
                }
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
                    self.storage.rendered = self.storage.exporting.take().map(|document| (path.clone(), document));
                    self.exported = Some(path);
                }
                Message::Failed(error) => {
                    let title = self.busy.take().map_or("失敗", |busy| busy.title);
                    self.storage.next = None;
                    if !self.setup.is_asking() {
                        // 取消安裝會再問一次，等著匯入的音樂與影片要留著。
                        self.shelf.waiting.clear();
                        self.youtube.waiting = None;
                    }
                    self.recovery.files.clear();
                    self.remarks.clear();
                    if error == mirrorbeat::CANCELLED {
                        self.say(format!("已取消：{title}"));
                    } else {
                        self.say(format!("{title}失敗：{error}"));
                        self.warn(title, error);
                    }
                    self.mention_other_backups();
                }
            }
        }
    }

    /// 讀好的檔案變成介面用的素材。
    fn media(&self, loaded: tasks::Loaded) -> Arc<Media> {
        let tasks::Loaded { path, name, size, taken, thumbnail, video, .. } = loaded;
        Arc::new(Media {
            path: Arc::new(path),
            thumbnail: self.context.load_texture(&name, thumbnail, TextureOptions::LINEAR),
            name,
            size,
            taken,
            video,
        })
    }

    fn add_media(&mut self, media: Vec<tasks::Loaded>) {
        self.busy = None;
        let count = media.len();
        let videos = media.iter().filter(|loaded| loaded.video.is_some()).count();
        let recorded = media.iter().filter(|loaded| matches!(loaded.taken, Some((_, TimeSource::Taken)))).count();
        let first = self.document.items.is_empty();
        self.keep_selection(|app| {
            for loaded in media {
                let media = app.media(loaded);
                // 新素材保留完整取景，只有使用者要求偵測成功後才對齊。
                let footage = media.video.as_ref().map(|video| Footage::new(video.seconds));
                let shot = Shot { name: media.name.clone(), whole: true, footage, ..Shot::new(media.path.to_path_buf()) };
                app.document.items.push(Item::new(media, shot));
            }
            if app.autosort {
                app.document.sort_by_time();
            }
        });
        if first && count > 0 {
            self.select(0);
        }
        let photos = count - videos;
        self.say(match (photos, videos) {
            (_, 0) => format!("加入 {photos} 張照片"),
            (0, _) => format!("加入 {videos} 支影片"),
            _ => format!("加入 {photos} 張照片、{videos} 支影片"),
        });
        if recorded < count {
            self.say_more(format!("其中 {} 個沒有相機記錄的拍攝時間，改用檔案時間排序", count - recorded));
        }
        self.mention_doubtful();
    }

    fn mention_failed(&mut self, failed: &[String]) {
        const SHOWN: usize = 8;
        for error in failed {
            self.say(format!("讀取失敗 {error}"));
        }
        if !failed.is_empty() {
            let mut text = failed[..failed.len().min(SHOWN)].join("\n");
            if failed.len() > SHOWN {
                text += &format!("\n⋯⋯全部 {} 個請看「工具 → 工作紀錄」", failed.len());
            }
            self.warn("有檔案讀不出來，其他的已經加入", text);
        }
    }

    fn mention_doubtful(&mut self) {
        let doubtful = self.document.items.iter().filter(|item| item.needs_review()).count();
        if doubtful > 0 {
            self.say_more(format!("有 {doubtful} 個片段的主體需要檢查，按 F3 逐個看，沒問題就按 F4"));
        }
    }

    /// 選好的一段音樂放上音樂軌：重新選取的換掉原本那一段，其他的都是新增。
    fn use_picked(&mut self, picked: Picked) {
        self.busy = None;
        let Picked { target, sound, library } = picked;
        if let Some((track, clip)) = &library {
            self.shelf.select(Some(track), Some(clip));
        }
        match target {
            Some(target) => self.change_song(target, sound, library, true),
            None => self.add_song(sound, library, self.next_start(), 0),
        }
    }

    /// 時間軸上的一段換成別的內容，位置、音量與淡化留著。same 是同一首歌只換了段落。
    fn change_song(&mut self, id: u64, sound: Sound, library: Option<(String, String)>, same: bool) {
        let bpm = self.document.bpm();
        let Some(song) = self.document.song_mut(id) else {
            return;
        };
        let kept = song.sound.clone();
        song.sound = Sound {
            at: kept.at,
            track: kept.track,
            volume: kept.volume,
            mute: kept.mute,
            fade_on: kept.fade_on,
            fade: kept.fade,
            // 換了一首歌，照片要不要跟著它就重新決定。
            leads: sound.leads && (kept.leads || !same),
            ..sound
        };
        song.library = library;
        let sound = song.sound.clone();
        // 換成比較長的一段時，同一軌後面的音樂可能就擋住了。
        let track = self.document.free_music_track(sound.track, (sound.at, sound.end()), Some(id));
        let source = self.document.setup.beat_track;
        self.document.place_song(id, Sound { track, ..sound.clone() }, kept.track, source);
        self.pick = Some(Pick::Sound(id));
        self.tab = Tab::Music;
        if self.document.bpm() != bpm {
            self.document.sync_step(); // 速度沒變的話，自己輸入的每張秒數要留著。
        }
        self.say(format!("時間軸上的音樂換成：{} [{} → {}]", sound.title, clock(sound.range.0), clock(sound.range.1)));
    }

    // ------------------------------------------------------------ 動作

    pub fn open_files(&mut self, files: Vec<PathBuf>) {
        self.add_files(files, false);
    }

    /// 從外面拖進來的檔案。拖到音樂軌或音樂素材庫上的影片只取聲音。
    fn drop_files(&mut self, files: Vec<PathBuf>, place: Option<Pos2>) {
        self.add_files(files, place.is_some_and(|place| self.is_music_area(place)));
    }

    /// 依種類分開處理。as_music 是影片也當成音樂。沒有用到的檔案都要說明，不能默默略過。
    fn add_files(&mut self, mut files: Vec<PathBuf>, as_music: bool) {
        if self.busy.is_some() || files.is_empty() {
            return;
        }
        if let Some(place) = files.iter().position(|file| is_project(file)) {
            let project = files.remove(place);
            let count = files.len();
            files.retain(|file| !is_project(file)); // 一次只能開啟一個專案。
            if files.len() < count {
                let name = project.file_name().unwrap_or_default().to_string_lossy();
                let text = format!("一次只能開啟一個專案，這次開啟的是 {name}。另外 {} 個沒有開啟。", count - files.len());
                self.warn("有專案沒有開啟", text);
            }
            return self.leave(Next::Open(project, files));
        }
        let is_music = |file: &Path| photo::has_extension(file, &audio::EXTENSIONS) && (as_music || !is_video(file));
        let is_picture = |file: &Path| is_photo(file) || (is_video(file) && !as_music);
        let name = |file: &Path| file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned();
        let (mut pictures, mut music, mut unknown, mut remarks) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for file in files {
            if file.is_dir() {
                match photo::list_files(&file, |path| is_picture(path) || is_music(path)) {
                    Ok(found) if found.is_empty() => remarks.push(format!("資料夾「{}」裡沒有可以加入的檔案", name(&file))),
                    Ok(found) => {
                        let (first, second): (Vec<_>, Vec<_>) = found.into_iter().partition(|path| is_picture(path));
                        pictures.extend(first);
                        music.extend(second);
                    }
                    Err(error) => remarks.push(format!("{}：{error}", name(&file))),
                }
            } else if is_picture(&file) {
                pictures.push(file);
            } else if is_music(&file) {
                music.push(file);
            } else {
                unknown.push(name(&file));
            }
        }
        if !unknown.is_empty() {
            let more = if unknown.len() > 3 { "…" } else { "" };
            let names = unknown[..unknown.len().min(3)].join("、");
            remarks.push(format!("有 {} 個檔案不支援：{names}{more}", unknown.len()));
        }
        let count = pictures.len();
        let mut known: HashSet<PathBuf> = self.document.items.iter().map(|item| item.media.path.to_path_buf()).collect();
        pictures.retain(|path| known.insert(path.clone()));
        if pictures.len() < count {
            remarks.push(format!("有 {} 個已經在主畫面，沒有重複加入", count - pictures.len()));
        }
        if pictures.is_empty() {
            self.mention_skipped(remarks);
            return self.import_music(music);
        }
        if pictures.iter().any(|path| is_video(path)) && self.need_ffmpeg().is_none() {
            pictures.extend(music);
            self.shelf.dropped = pictures;
            return;
        }
        self.shelf.waiting = music; // 一次做一件事，讀完照片再處理音樂。
        self.remarks = remarks; // 讀完才說，不然會被「加入了幾張」蓋掉。
        let cancel = self.start("加入照片與影片");
        tasks::load_media(self.outbox.clone(), pictures, self.ffmpeg.clone(), cancel);
    }

    /// 說明拖進來的檔案有哪些沒有用到。
    fn mention_skipped(&mut self, remarks: Vec<String>) {
        for (index, remark) in remarks.into_iter().enumerate() {
            if index == 0 && self.busy.is_none() {
                self.say(remark);
            } else {
                self.say_more(remark);
            }
        }
    }

    fn pick_photos(&mut self, frame: &eframe::Frame) {
        let both: Vec<&str> = photo::EXTENSIONS.iter().chain(&video::EXTENSIONS).copied().collect();
        let dialog = file_dialog(frame).add_filter("照片與影片", &both);
        let files = dialog.add_filter("照片", &photo::EXTENSIONS).add_filter("影片", &video::EXTENSIONS).pick_files();
        self.open_files(files.unwrap_or_default());
    }

    /// 從按鈕選音樂時，影片也只取聲音。
    fn pick_music(&mut self, frame: &eframe::Frame) {
        let file = file_dialog(frame).add_filter("音樂與影片", &audio::EXTENSIONS).pick_file();
        self.import_music(file.into_iter().collect());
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

    fn export(&mut self, frame: &eframe::Frame) {
        let Some(program) = self.need_ffmpeg() else {
            return;
        };
        if let Err(error) = self.document.job(false) {
            return self.warn("還不能輸出", error);
        }
        self.player.pause();
        let output = file_dialog(frame)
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
        let job = self.document.job(self.settings.fast)?;
        if let Some(notice) = &job.notice {
            self.say(notice.clone());
        }
        let hardware = self.settings.gpu.then(|| self.encoders.clone());
        self.storage.exporting = Some(self.document.clone());
        let cancel = self.start("輸出影片");
        let total = clock(job.spans.last().map_or(0.0, |span| span.end));
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        let Size { width, height } = job.canvas;
        let about = format!("{name}　{width}×{height}　{} 段　{total}", job.spans.len());
        let mut log = format!("輸出 {about}");
        for (item, span) in self.document.active().zip(&job.spans).take(200) {
            log += &format!("\n{:9.3} → {:.3} 秒　{}", span.start, span.end, item.media.name);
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
            self.check_pick();
            self.show_change(&before);
        }
    }

    /// 用按鍵做的一個動作自成一步，連按得再快也不會和前後的混在一起。
    fn step(&mut self, edit: impl FnOnce(&mut Self)) {
        self.history.commit(&self.document);
        edit(self);
        self.history.commit(&self.document);
    }

    fn shortcuts(&mut self, ui: &Ui, frame: &eframe::Frame) {
        if egui::DragAndDrop::has_any_payload(ui.ctx()) || self.timeline.is_dragging() {
            return; // 片段拖到一半時不能換掉選取的東西。
        }
        self.library_shortcuts(ui);
        let typing = ui.ctx().egui_wants_keyboard_input();
        let pressed = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        // 正在輸入數字或標題時也一樣復原整個專案，而不是只復原那一格。
        // 素材庫的搜尋與改名不是專案的內容，留給輸入框自己復原，才不會改到沒在看的東西。
        if !library::is_typing(ui.ctx()) {
            if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
                self.undo(true);
            } else if pressed(Modifiers::COMMAND, Key::Z) {
                self.undo(false);
            }
        }
        if pressed(Modifiers::COMMAND, Key::B) {
            self.toggle_library();
        }
        if pressed(Modifiers::COMMAND, Key::I) {
            self.toggle_inspector();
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
        if typing {
            return;
        }
        if self.viewer.picking && pressed(Modifiers::NONE, Key::Escape) {
            self.viewer.picking = false;
            self.status = "已取消點選主體位置".into();
        }
        if pressed(Modifiers::NONE, Key::F3) {
            self.next_review();
        }
        if pressed(Modifiers::NONE, Key::F4) {
            self.step(Self::mark_ok);
        }
        if pressed(Modifiers::NONE, Key::Delete) {
            self.step(Self::remove_picked);
        }
        if pressed(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        }
        if self.is_list_active() && !self.is_library_visible() {
            self.photo_shortcuts(ui); // 清單用不到的左右鍵，留給下面的播放頭。
        }
        self.playhead_shortcuts(ui);
        if pressed(Modifiers::COMMAND, Key::A) {
            self.select_all();
        }
        self.timeline_shortcuts(ui);
    }

    // ------------------------------------------------------------ 視窗

    /// 最上面一列：選單、專案名稱、解析度與輸出。
    fn top_bar(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.add_space(3.0);
        // 先放右邊的按鈕，剩下的寬度才給選單與名稱；視窗再窄也按得到「輸出影片」。
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let export = ui.add(theme::primary("輸出影片"));
                if export.on_hover_text("把成品存成 MP4（Ctrl+E）").clicked() {
                    self.export(frame);
                }
                if icons::button(ui, Icon::Gear, "設定", true).on_hover_text("設定").clicked() {
                    self.open_settings();
                }
                self.canvas_menu(ui, "canvas").on_hover_text("成品的解析度；更多選項在右邊的「畫面」");
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    self.project_menu(ui, frame);
                    self.edit_menu(ui);
                    self.view_menu(ui);
                    self.tools_menu(ui);
                    ui.add_space(10.0);
                    let name = RichText::new(self.project_name()).weak();
                    ui.add(egui::Label::new(name).truncate().selectable(false));
                });
            });
        });
        ui.add_space(3.0);
    }

    /// 最下面一列：剛才做了什麼，以及整支影片的摘要。
    fn status_bar(&mut self, ui: &mut Ui) {
        let plan = self.plan();
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                let status = egui::Label::new(RichText::new(&self.status).size(12.0).weak()).truncate();
                let hint = format!("{}\n按一下看完整的工作紀錄", self.status);
                if ui.add(status.sense(egui::Sense::click())).on_hover_text(hint.trim_start()).clicked() {
                    self.show_log = true;
                }
            },
            |ui| {
                if let Some(problem) = plan.error.as_ref().or(plan.score.notice.as_ref()) {
                    ui.label(RichText::new(format!("⚠ {problem}")).size(12.0).color(theme::WARN));
                } else if plan.total() > 0.0 {
                    let text = format!("{} 段　影片長 {}", plan.score.spans.len(), clock(plan.total()));
                    ui.label(RichText::new(text).size(12.0).weak());
                }
            },
        );
    }

    fn dialogs(&mut self, frame: &eframe::Frame) {
        let context = self.context.clone();
        if self.storage.asking.is_some() {
            // 關閉視窗時別的對話框可能還開著。一次只問一件事，取消之後它們會原樣回來。
            self.leave_dialog(frame);
            return self.notice_dialog(&context);
        }
        if let Some(choice) = self.trim.as_mut().and_then(|trim| trim.show(&context)) {
            let trim = self.trim.take();
            match (choice, trim) {
                (Choice::Use, Some(trim)) => self.accept_trim(trim, false),
                (Choice::Store, Some(trim)) => self.accept_trim(trim, true),
                _ => {}
            }
        }
        self.remove_dialog();
        self.replace_dialog();
        self.recovery_dialog();
        self.youtube_dialog();
        self.busy_dialog(&context);
        if let Some(path) = self.exported.clone() {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("exported")).show(&context, |ui| {
                ui.set_width(420.0);
                ui.heading("影片完成了");
                ui.label(path.display().to_string());
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("播放").strong()).clicked() {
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
        if self.show_log {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("log")).show(&context, |ui| {
                ui.set_width(620.0);
                ui.heading("工作紀錄");
                egui::ScrollArea::both().max_height(420.0).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                    for line in &self.log {
                        ui.add(egui::Label::new(RichText::new(line).small()).extend());
                    }
                });
                close = ui.button("關閉").clicked();
            });
            if close || modal.should_close() {
                self.show_log = false;
            }
        }
        self.setup_dialogs(frame);
        self.notice_dialog(&context);
    }

    fn notice_dialog(&mut self, context: &egui::Context) {
        if let Some((title, text)) = &self.notice {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("notice")).show(context, |ui| {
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

    /// 進行中的工作與它的進度。
    fn busy_dialog(&mut self, context: &egui::Context) {
        let wait = Duration::from_millis(250);
        let mut on_top = false;
        if let Some(busy) = self.busy.as_ref().filter(|busy| busy.started.elapsed() < wait) {
            // 一下子就做完的事不必閃過一個視窗，但仍然要擋住操作。
            let modal = egui::Modal::new(egui::Id::unique("busy")).backdrop_color(Color32::TRANSPARENT);
            on_top = modal.frame(egui::Frame::NONE).show(context, |_| {}).is_top_modal;
            context.request_repaint_after(wait.saturating_sub(busy.started.elapsed()));
        } else if let Some(busy) = &self.busy {
            let modal = egui::Modal::new(egui::Id::unique("busy")).show(context, |ui| {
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
    }

    /// 拖曳 BPM 欄位時先記著，放開才重新分析。
    fn finish_tempo(&mut self, ui: &Ui) {
        if ui.input(|input| input.pointer.any_down()) {
            return;
        }
        if let Some((song, bpm_hint)) = self.tempo.take() {
            self.set_tempo(song, bpm_hint);
        }
    }
}

/// 對話框在最上面時才收按鍵，收下之後別的視窗就看不到了。要在按鈕都畫完之後才問，按鈕自己先用。
fn takes_key<T>(modal: &egui::ModalResponse<T>, key: Key) -> bool {
    let context = &modal.response.ctx;
    modal.is_top_modal && context.input_mut(|input| input.consume_key(Modifiers::NONE, key))
}

/// 系統的選檔視窗。測試時不能打開：它會等人操作，也會蓋在使用者的畫面上。
fn file_dialog(frame: &eframe::Frame) -> rfd::FileDialog {
    if cfg!(test) {
        panic!("測試不能打開選檔視窗");
    }
    rfd::FileDialog::new().set_parent(frame)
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
    /// 視窗縮到最小時只會呼叫這裡。
    fn logic(&mut self, _context: &egui::Context, _frame: &mut eframe::Frame) {
        self.back_up();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if ui.input(|input| input.pointer.any_pressed()) {
            self.history.commit(&self.document); // 按下滑鼠就是下一步，動作再快也能一步一步復原。
        }
        self.receive();
        self.fill_from_clipboard();
        self.watch_library(ui);
        self.check_close(ui);
        self.update_title();
        let dropped: Vec<PathBuf> = dropped_files(ui);
        let modal = self.busy.is_some()
            || self.trim.is_some()
            || self.notice.is_some()
            || self.exported.is_some()
            || self.storage.asking.is_some()
            || self.recovery.is_asking()
            || self.shelf.asking.is_some()
            || self.shelf.replacing.is_some()
            || self.youtube.open
            || self.setup.is_asking()
            || self.show_settings
            || self.show_log;
        if !dropped.is_empty() && !modal {
            self.drop_files(dropped, drop_position(ui));
        } else if !dropped.is_empty() {
            let text = "拖進來的檔案沒有加入。請先完成或關閉目前的視窗，再拖一次。";
            self.warn("現在不能加入檔案", text);
        }
        if !modal {
            self.shortcuts(ui, frame);
        }
        self.check_pick();
        // 照片清單開著時，剛加上或換到時間軸上的東西成為選取的對象，按鍵也跟著過去。
        self.materials &= self.pick.is_none() || self.is_library_visible();
        self.sync_sound();
        let covers = self.document.covers.iter().map(|cover| &cover.media);
        self.films.want(self.ffmpeg.as_deref(), self.document.items.iter().map(|item| &item.media).chain(covers));
        self.keep_playhead();

        // 面板的邊緣對齊像素之後可能留下一條細縫，先整片塗滿才不會透出黑線。
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme::PANEL);
        egui::Panel::top("menu").show(ui, |ui| self.top_bar(ui, frame));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        self.bottom_side(ui, frame);
        self.left_side(ui, frame);
        self.right_side(ui, frame);
        let style = egui::Frame::new().fill(theme::PANEL).inner_margin(6);
        egui::CentralPanel::default().frame(style).show(ui, |ui| self.previews(ui, frame));
        self.paint_dragged(ui);
        self.dialogs(frame);
        self.finish_tempo(ui);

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
        self.studio.clear();
        self.player.set(None);
        self.stop_recovery();
    }
}

fn dropped_files(ui: &Ui) -> Vec<PathBuf> {
    ui.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect())
}

/// 檔案放開的位置。拖曳檔案時視窗收不到滑鼠的消息，要直接問系統。
#[cfg(all(windows, not(test)))]
fn drop_position(ui: &Ui) -> Option<Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut point = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    let window = ui.input(|input| input.viewport().inner_rect)?;
    let screen = egui::pos2(point.x as f32, point.y as f32) / ui.ctx().pixels_per_point();
    Some(screen - window.min.to_vec2())
}

/// 測試不能跟著真的滑鼠走。
#[cfg(any(not(windows), test))]
fn drop_position(ui: &Ui) -> Option<Pos2> {
    ui.input(|input| input.pointer.latest_pos())
}

#[cfg(test)]
impl App {
    /// 把完成結果排入真正的收件佇列，讓測試能確定在套用前取消。
    pub fn queue_detection(&mut self, results: Vec<(u64, Option<mirrorbeat::detect::Found>)>) -> Arc<AtomicBool> {
        self.history.commit(&self.document);
        let cancel = self.start("偵測圓鏡");
        self.outbox.send(Message::Detected(results, cancel.clone()));
        cancel
    }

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

    /// 用到的音源都解開、拍點也都分析好了。
    pub fn is_playable(&self) -> bool {
        !self.studio.is_working() && self.document.songs.iter().all(|song| self.studio.peaks(&song.sound.path).is_some())
    }

    /// 時間軸上這支影片已經有幾張小圖。
    pub fn film(&self, media: &Media) -> usize {
        self.films.count(&media.path)
    }

    /// 跳出一個訊息視窗。
    pub fn tell(&mut self, title: &str) {
        self.warn(title, "內容");
    }

    /// 當作這台電腦沒有 FFmpeg。
    pub fn forget_ffmpeg(&mut self) {
        (self.ffmpeg, self.encoders) = (None, None);
    }

    pub fn picked(&self) -> Option<Pick> {
        self.pick
    }
}
