//! 背景工作。每件事都在自己的執行緒完成，用訊息把進度與結果送回介面。

use crate::app::{
    library::Event as LibraryEvent,
    setup::{Event as SetupEvent, Supplies},
};
use eframe::egui;
use mirrorbeat::{
    alignment::Size,
    audio::{self, Analysis},
    detect::{self, Found},
    encoders::{self, Report},
    export::{self, Event, Job},
    files,
    housekeeping::{Backup, Places},
    library::Library,
    photo::{capture_time, open_photo, TimeSource},
    project::{self, Audio, Opened, Project, Saved, Saving, Setup},
    youtube::{Download, Step},
};
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::Sender,
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Loaded {
    pub entry: project::Photo,
    pub size: Size,
    pub taken: Option<(chrono::NaiveDateTime, TimeSource)>,
    pub thumbnail: egui::ColorImage,
}

/// 讀好的專案。全部讀完才交給介面，所以取消或失敗都會停在原本的作品。
pub struct Opening {
    /// 之後存檔的位置；None 是還沒存過的作品。
    pub path: Option<PathBuf>,
    pub setup: Setup,
    pub photos: Vec<Loaded>,
    pub audio: Option<Audio>,
    /// 找不到或讀不出來而略過的素材。
    pub missing: Vec<String>,
    /// 沒有跟專案放在一起的素材數。
    pub outside: usize,
    /// 由哪一份自動備份還原。
    pub backup: Option<Backup>,
}

/// 要拿來選取片段的音樂。
#[derive(Default)]
pub struct Source {
    pub title: String,
    pub path: PathBuf,
    /// 素材庫裡的歌曲代號；None 是沒有存進去。
    pub track: Option<String>,
    /// 一開始就選好的範圍。
    pub range: Option<(f64, f64)>,
    pub editing: Option<Editing>,
}

/// 正在編輯素材庫的哪個片段。
pub struct Editing {
    pub clip: String,
    pub name: String,
    /// 一開始要不要勾選覆蓋；不覆蓋就另存一份。
    pub replace: bool,
}

pub struct Track {
    pub source: Source,
    pub samples: Vec<f32>,
    pub stereo: Sound,
}

/// 在選段視窗選好的一段。
pub struct Cut {
    pub source: Source,
    pub range: (f64, f64),
    /// 片段名稱，可以留空。
    pub name: String,
    pub replace: bool,
    /// 只存進素材庫，專案的音樂不變。
    pub store_only: bool,
}

/// 換成新的音樂時的來歷。
pub struct Origin {
    pub title: String,
    pub source: PathBuf,
    pub range: (f64, f64),
    /// 素材庫裡的歌曲與片段代號。
    pub library: Option<(String, String)>,
    pub bpm_hint: f64,
}

pub struct Clip {
    pub path: PathBuf,
    pub analysis: Analysis,
    /// None 是重新分析目前的片段。
    pub origin: Option<Origin>,
}

/// 播放用的波形。
pub type Sound = Arc<Vec<i16>>;

pub enum Message {
    Stage(String),
    /// 完成的比例，0 到 1。
    Progress(f32),
    Log(String),
    Photos(Vec<Loaded>),
    Opened(Box<Opening>),
    Saved(PathBuf, Saved),
    Downloaded(Download),
    Track(Track),
    Clip(Clip),
    Library(LibraryEvent),
    Setup(SetupEvent),
    Sound(Arc<PathBuf>, Result<Sound, String>),
    Found(Arc<PathBuf>, Found),
    /// 重新偵測的結果；None 是找不到。
    Detected(Vec<(Arc<PathBuf>, Option<Found>)>),
    Encoders(Report),
    Exported(PathBuf),
    /// 進行中的工作失敗或取消。
    Failed(String),
    /// 不擋住操作的小工作失敗。
    Notice(String),
}

/// 把訊息送回介面並叫醒它。
#[derive(Clone)]
pub struct Outbox {
    pub sender: Sender<Message>,
    pub context: egui::Context,
}

impl Outbox {
    pub fn send(&self, message: Message) {
        let _ = self.sender.send(message);
        self.context.request_repaint();
    }

    fn finish(&self, result: Result<Message, String>) {
        self.send(result.unwrap_or_else(Message::Failed));
    }
}

pub fn spawn(outbox: Outbox, work: impl FnOnce(&Outbox) -> Result<Message, String> + Send + 'static) {
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&outbox)));
        outbox.finish(result.unwrap_or_else(|_| Err("發生未預期的錯誤".into())));
    });
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// 一張四千八百萬像素的照片解開就要一百多 MB，同時處理太多會吃光記憶體。
fn photo_pool() -> Result<rayon::ThreadPool, String> {
    let workers = thread::available_parallelism().map_or(4, |count| count.get()).min(8);
    rayon::ThreadPoolBuilder::new().num_threads(workers).build().map_err(|error| error.to_string())
}

/// 從候選中選出每張的主體。
fn agree(outbox: &Outbox, candidates: &[Vec<detect::Candidate>]) -> Vec<Option<Found>> {
    let (found, usual) = detect::agree(candidates);
    if let (Some(usual), 2..) = (usual, candidates.len()) {
        outbox.send(Message::Log(format!("整組共識：主體半徑約佔畫面短邊 {:.1}%", usual * 100.0)));
    }
    found
}

/// 讀取照片並做縮圖，還沒有主體圓的順便偵測。第二個是讀不出來的檔案與原因。
fn read_photos(
    outbox: &Outbox,
    entries: Vec<project::Photo>,
    cancel: &AtomicBool,
) -> Result<(Vec<Loaded>, Vec<String>), String> {
    let total = entries.len();
    let done = AtomicU64::new(0);
    let load = |entry: project::Photo| {
        if cancel.load(Ordering::Relaxed) {
            return Err(mirrorbeat::CANCELLED.to_owned());
        }
        let result = open_photo(&entry.path).and_then(|photo| {
            let candidates = entry.found.is_none().then(|| detect::whole_photo(&photo));
            let size = photo.size;
            let small = photo.shrink(256)?;
            Ok((candidates, size, crate::frames::image(&small.bgr, small.size)))
        });
        let count = done.fetch_add(1, Ordering::Relaxed) + 1;
        outbox.send(Message::Stage(format!("讀取照片 {count} / {total}：{}", entry.name)));
        outbox.send(Message::Progress(count as f32 / total as f32));
        let (candidates, size, thumbnail) = result.map_err(|error| format!("{}：{error}", entry.name))?;
        let taken = capture_time(&entry.path).ok();
        Ok((candidates, Loaded { entry, size, taken, thumbnail }))
    };
    let results: Vec<_> = photo_pool()?.install(|| entries.into_par_iter().map(load).collect());
    if cancel.load(Ordering::Relaxed) {
        return Err(mirrorbeat::CANCELLED.into());
    }
    let (mut photos, mut candidates, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for result in results {
        match result {
            Ok((found, photo)) => {
                candidates.extend(found);
                photos.push(photo);
            }
            Err(error) => failed.push(error),
        }
    }
    let unknown = photos.iter_mut().filter(|photo: &&mut Loaded| photo.entry.found.is_none());
    for (photo, found) in unknown.zip(agree(outbox, &candidates)) {
        photo.entry.found = found;
    }
    Ok((photos, failed))
}

pub fn load_photos(outbox: Outbox, paths: Vec<PathBuf>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let entries = paths.into_iter().map(project::Photo::new).collect();
        let (photos, failed) = read_photos(outbox, entries, &cancel)?;
        for error in failed {
            outbox.send(Message::Log(format!("讀取失敗 {error}")));
        }
        Ok(Message::Photos(photos))
    });
}

/// 開啟專案。主體圓和拍點都直接沿用存檔的結果，只補上缺少的。
pub fn open_project(outbox: Outbox, path: PathBuf, program: Option<PathBuf>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        outbox.send(Message::Stage(format!("讀取 {}", name(&path))));
        let path = std::path::absolute(&path).map_err(|error| error.to_string())?;
        let opened = project::load(&path)?;
        Ok(Message::Opened(Box::new(read_project(outbox, opened, Some(path), program, &cancel)?)))
    });
}

/// 還原自動備份。失敗或取消時備份還留著，下次啟動會再詢問。
pub fn restore(outbox: Outbox, backup: Backup, places: Places, program: Option<PathBuf>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        outbox.send(Message::Stage("讀取自動備份".into()));
        let opened = backup.open(&places, &cancel)?;
        let mut opening = read_project(outbox, opened, backup.project.clone(), program, &cancel)?;
        opening.backup = Some(backup);
        Ok(Message::Opened(Box::new(opening)))
    });
}

fn read_project(
    outbox: &Outbox,
    opened: Opened,
    path: Option<PathBuf>,
    program: Option<PathBuf>,
    cancel: &AtomicBool,
) -> Result<Opening, String> {
    let Project { setup, photos, mut audio } = opened.project;
    let (photos, failed) = read_photos(outbox, photos, cancel)?;
    let mut missing = opened.missing;
    missing.extend(failed);
    if let (Some(audio), Some(program)) = (&mut audio, program) {
        if audio.analysis.is_none() {
            outbox.send(Message::Stage("專案裡沒有存到拍點，重新分析".into()));
            let hint = (audio.bpm_hint >= 1.0).then_some(audio.bpm_hint);
            let samples = audio::decode(&program, &audio.path, cancel);
            match samples.and_then(|samples| audio::analyse(&samples, hint)) {
                Ok(analysis) => audio.analysis = Some(analysis),
                Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
                Err(error) => outbox.send(Message::Log(format!("拍點分析失敗：{error}"))),
            }
        }
    }
    Ok(Opening {
        path,
        setup,
        photos,
        audio,
        missing,
        outside: opened.outside,
        backup: None,
    })
}

pub struct SaveJob {
    pub project: Project,
    pub path: PathBuf,
    /// 把照片與音樂都複製到專案旁邊。
    pub bundle: bool,
    /// 這次執行的暫存資料夾；裡面的東西關閉程式就會消失，一定要複製。
    pub session: PathBuf,
    /// 音樂素材庫；裡面的歌之後可能會刪掉，也一定要複製。
    pub library: Option<PathBuf>,
    pub keep: HashSet<PathBuf>,
    pub known: HashMap<PathBuf, PathBuf>,
}

pub fn save_project(outbox: Outbox, job: SaveJob, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let options = Saving {
            copy: &|path| {
                let library = job.library.as_ref().is_some_and(|folder| path.starts_with(folder));
                job.bundle || library || path.starts_with(&job.session)
            },
            keep: &job.keep,
            known: &job.known,
            cancel: &cancel,
            report: &|done, total, name| {
                outbox.send(Message::Stage(format!("複製素材 {} / {total}：{name}", done + 1)));
                outbox.send(Message::Progress(done as f32 / total as f32));
            },
        };
        let saved = project::save(&job.project, &job.path, &options)?;
        Ok(Message::Saved(job.path, saved))
    });
}

/// 在點選的位置附近找主體。usual 是其他照片中主體的半徑佔短邊的比例。
pub fn detect_near(outbox: Outbox, path: Arc<PathBuf>, point: (f64, f64), usual: Option<f64>) {
    thread::spawn(move || {
        outbox.send(match open_photo(&path) {
            Ok(photo) => {
                let hint = usual.map(|usual| usual * f64::from(photo.size.width.min(photo.size.height)));
                let mut found = detect::near(&photo, point.0, point.1, hint);
                found.confidence = found.confidence.max(0.6);
                Message::Found(path, found)
            }
            Err(error) => Message::Notice(format!("點選偵測失敗：{error}")),
        });
    });
}

/// 重新偵測照片；好幾張的話以整組共同的半徑互相校正。
pub fn detect_again(outbox: Outbox, photos: Vec<(Arc<PathBuf>, String)>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let total = photos.len();
        let done = AtomicU64::new(0);
        let search = |(path, name): &(Arc<PathBuf>, String)| {
            if cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            let candidates = open_photo(path).map(|photo| detect::whole_photo(&photo));
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            outbox.send(Message::Stage(format!("偵測 {count} / {total}：{name}")));
            outbox.send(Message::Progress(count as f32 / total as f32));
            candidates.unwrap_or_else(|error| {
                outbox.send(Message::Log(format!("讀取失敗 {name}：{error}")));
                Vec::new()
            })
        };
        let candidates: Vec<_> = photo_pool()?.install(|| photos.par_iter().map(search).collect());
        if cancel.load(Ordering::Relaxed) {
            return Err(mirrorbeat::CANCELLED.into());
        }
        let found = agree(outbox, &candidates);
        Ok(Message::Detected(photos.into_iter().map(|(path, _)| path).zip(found).collect()))
    });
}

/// 下載一支 YouTube 影片的聲音，整首存進素材庫後準備選取片段。folder 是下載時用的新資料夾，存好就刪掉。
/// 沒有素材庫或存不進去時，檔案留在 folder 裡直接使用。還沒有的程式會先裝好。
pub fn download(
    outbox: Outbox,
    supplies: Supplies,
    link: String,
    folder: PathBuf,
    library: Option<Library>,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let megabytes = |bytes: u64| bytes as f64 / f64::from(1 << 20);
        let start = supplies.share();
        let report = |step| {
            let stage = match step {
                Step::Reading => "讀取影片資料".into(),
                Step::Downloading(done, Some(total)) => {
                    outbox.send(Message::Progress(start + (1.0 - start) * done as f32 / total as f32));
                    format!("下載聲音　{:.1} / {:.1} MB", megabytes(done), megabytes(total))
                }
                Step::Downloading(done, None) => format!("下載聲音　{:.1} MB", megabytes(done)),
                Step::Retrying => "換個連線方式再試一次".into(),
                Step::Finishing => "取出聲音".into(),
            };
            outbox.send(Message::Stage(stage));
        };
        let (ffmpeg, found) = match supplies.download(outbox, &link, &folder, &cancel, &report) {
            Ok(found) => found,
            Err(event) => return Ok(Message::Setup(event)),
        };
        let mut source = Source {
            title: found.title.clone(),
            path: found.path.clone(),
            ..Default::default()
        };
        let failure = store(outbox, &ffmpeg, library.as_ref(), &mut source, Some(&found.id), &cancel);
        if failure.is_ok() && source.track.is_none() {
            outbox.send(Message::Log(format!("已下載：{}", source.title)));
            outbox.send(Message::Downloaded(found));
        } else {
            let _ = std::fs::remove_dir_all(&folder); // 素材庫已經有一份，或是已經取消。
        }
        let failure = failure?;
        if source.track.is_some() {
            outbox.send(Message::Log(format!("已下載並存進音樂素材庫：{}", source.title)));
        }
        open_source(outbox, &ffmpeg, source, failure, &cancel)
    });
}

/// 重新讀取素材庫的清單。
pub fn list_tracks(outbox: &Outbox, library: &Library) {
    outbox.send(Message::Library(LibraryEvent::Listed(library.tracks())));
}

/// 先把整首存進素材庫再解碼，準備選取片段。之後就算取消選取，整首也已經留著。
/// library 是 None 就不存。
pub fn open_track(
    outbox: Outbox,
    program: PathBuf,
    library: Option<Library>,
    mut source: Source,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let failure = store(outbox, &program, library.as_ref(), &mut source, None, &cancel)?;
        open_source(outbox, &program, source, failure, &cancel)
    });
}

/// 把整首存進素材庫，之後都用裡面的那一份。存不進去（例如磁碟滿了）時音樂照樣能用，只回傳原因。
fn store(
    outbox: &Outbox,
    program: &Path,
    library: Option<&Library>,
    source: &mut Source,
    youtube: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Option<String>, String> {
    let Some(library) = library else {
        return Ok(None);
    };
    let report = |text: &str| outbox.send(Message::Stage(text.into()));
    match library.add(&source.path, program, Some(&source.title), youtube, cancel, &report) {
        Ok(track) => {
            source.path = library.source(&track);
            source.editing = source.editing.take().filter(|editing| track.clip(&editing.clip).is_some());
            source.title = track.title;
            source.track = Some(track.id);
            list_tracks(outbox, library);
            Ok(None)
        }
        Err(error) if error == mirrorbeat::CANCELLED => Err(error),
        Err(error) => Ok(Some(error)),
    }
}

/// 解碼整首音樂並開啟選段視窗。failure 是沒有存進素材庫的原因，和選段視窗一起出現才不會被它蓋住；
/// 讀不出來的檔案只回報讀不出來。
fn open_source(
    outbox: &Outbox,
    program: &Path,
    source: Source,
    failure: Option<String>,
    cancel: &AtomicBool,
) -> Result<Message, String> {
    outbox.send(Message::Stage("讀取音樂並繪製波形".into()));
    let (samples, stereo) = rayon::join(
        || audio::decode(program, &source.path, cancel),
        || audio::decode_stereo(program, &source.path, cancel),
    );
    let track = Track {
        samples: samples?,
        stereo: Arc::new(stereo?),
        source,
    };
    if let Some(error) = failure {
        outbox.send(Message::Library(LibraryEvent::NotStored(error)));
    }
    Ok(Message::Track(track))
}

/// 專案的一份片段，和它在素材庫裡的位置。
pub struct Analysing {
    pub path: PathBuf,
    pub range: (f64, f64),
    /// 指定的 BPM；0 是自動。
    pub bpm_hint: f64,
    /// 素材庫裡的歌曲與片段代號。
    pub place: Option<(String, String)>,
}

/// 找出片段的拍點，並記在素材庫的片段裡，再次使用就不必重新分析。
fn find_beats(
    outbox: &Outbox,
    program: &Path,
    library: Option<&Library>,
    clip: &Analysing,
    cancel: &AtomicBool,
) -> Result<Analysis, String> {
    outbox.send(Message::Stage("分析拍點".into()));
    let hint = (clip.bpm_hint > 0.0).then_some(clip.bpm_hint);
    let analysis = audio::analyse(&audio::decode(program, &clip.path, cancel)?, hint)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(mirrorbeat::CANCELLED.into());
    }
    if let (Some(library), Some((track, place))) = (library, &clip.place) {
        // 失敗通常是片段剛好被刪掉或改過了，只是下次要重新分析。
        let _ = library.set_analysis(track, place, clip.range, clip.bpm_hint, &analysis);
        list_tracks(outbox, library);
    }
    Ok(analysis)
}

pub fn analyse_again(
    outbox: Outbox,
    program: PathBuf,
    library: Option<Library>,
    clip: Analysing,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let analysis = find_beats(outbox, &program, library.as_ref(), &clip, &cancel)?;
        Ok(Message::Clip(Clip { path: clip.path, analysis, origin: None }))
    });
}

/// 把選好的一段剪到 path、存進素材庫，再找出拍點給專案使用。
pub fn cut_clip(
    outbox: Outbox,
    program: PathBuf,
    library: Option<Library>,
    cut: Cut,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let Cut { source, range, name, replace, store_only } = cut;
        outbox.send(Message::Stage("擷取片段".into()));
        audio::extract(&program, &source.path, range, &path, &cancel)?;
        let mut place = None;
        if let (Some(library), Some(track)) = (&library, source.track) {
            let old = source.editing.as_ref().filter(|_| replace).map(|editing| &*editing.clip);
            let stored = library.save_clip(&track, range, &path, &name, old);
            list_tracks(outbox, library);
            if store_only {
                let _ = std::fs::remove_file(&path);
                return stored.map(|clip| Message::Library(LibraryEvent::Stored(track, clip)));
            }
            match stored {
                Ok(clip) => place = Some((track, clip.id)),
                Err(error) => outbox.send(Message::Library(LibraryEvent::NotStored(error))),
            }
        }
        let clip = Analysing { path, range, bpm_hint: 0.0, place };
        let analysis = find_beats(outbox, &program, library.as_ref(), &clip, &cancel)?;
        Ok(Message::Clip(Clip {
            path: clip.path,
            analysis,
            origin: Some(Origin {
                title: source.title,
                source: source.path,
                range,
                library: clip.place,
                bpm_hint: 0.0, // 指定的 BPM 是跟著歌的，不沿用上一首的。
            }),
        }))
    });
}

/// 使用素材庫的片段。專案用自己的一份（path），之後素材庫的檔案改掉或刪掉都不影響。
pub fn reuse_clip(
    outbox: Outbox,
    program: PathBuf,
    library: Library,
    (track, clip): (String, String),
    path: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        outbox.send(Message::Stage("取出片段".into()));
        let file = library.clip_file(&track, &clip, &program, &cancel);
        let found = library.track(&track);
        let (Ok(file), Some(song)) = (&file, &found) else {
            list_tracks(outbox, &library); // 可能是在另一個視窗刪掉的。
            return Err(file.err().unwrap_or_else(|| "這首歌已經不在素材庫裡".into()));
        };
        let found = song.clip(&clip).ok_or("這個片段已經不在素材庫裡")?;
        files::copy(file, &path, &cancel)?;
        let range = found.range;
        let bpm_hint = found.bpm_hint;
        let clip = Analysing { path, range, bpm_hint, place: Some((track, clip)) };
        let analysis = match &found.analysis {
            Some(analysis) => analysis.clone(),
            None => find_beats(outbox, &program, Some(&library), &clip, &cancel)?,
        };
        Ok(Message::Clip(Clip {
            path: clip.path,
            analysis,
            origin: Some(Origin {
                title: song.title.clone(),
                source: library.source(song),
                range,
                library: clip.place,
                bpm_hint,
            }),
        }))
    });
}

/// 解開目前的片段，之後才能播放。
pub fn decode_sound(outbox: Outbox, program: PathBuf, clip: Arc<PathBuf>) {
    thread::spawn(move || {
        let sound = audio::decode_stereo(&program, &clip, &AtomicBool::new(false));
        outbox.send(Message::Sound(clip, sound.map(Arc::new)));
    });
}

pub fn find_encoders(outbox: Outbox, program: PathBuf) {
    thread::spawn(move || {
        outbox.send(Message::Encoders(encoders::detect(&program, &AtomicBool::new(false))));
    });
}

pub fn export(
    outbox: Outbox,
    program: PathBuf,
    output: PathBuf,
    mut job: Job,
    hardware: Option<Option<Report>>,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        if let Some(report) = hardware {
            let report = report.unwrap_or_else(|| {
                outbox.send(Message::Stage("檢查顯示卡編碼器".into()));
                let report = encoders::detect(&program, &cancel);
                outbox.send(Message::Encoders(report.clone()));
                report
            });
            match report.encoder {
                Some(encoder) => job.quality.encoder = encoder,
                None => outbox.send(Message::Log("這台電腦沒有可用的顯示卡編碼器，改用處理器編碼".into())),
            }
        }
        outbox.send(Message::Stage("準備畫格".into()));
        let fps = u64::from(job.fps);
        let clock = |frames: u64| {
            let seconds = frames / fps;
            format!("{}:{:02}", seconds / 60, seconds % 60)
        };
        let shown = std::sync::Mutex::new(None::<Instant>);
        let report = |event: Event| match event {
            Event::Progress(done, total, encoder) => {
                let mut shown = shown.lock().unwrap_or_else(|error| error.into_inner());
                if done < total && shown.is_some_and(|time| time.elapsed() < Duration::from_millis(80)) {
                    return;
                }
                *shown = Some(Instant::now());
                let label = encoder.label();
                outbox.send(Message::Stage(format!("編碼影片　{} / {}　{label}", clock(done), clock(total))));
                outbox.send(Message::Progress(done as f32 / total as f32));
            }
            Event::Fallback(encoder, error) => {
                let text = format!("{} 編碼失敗，改用處理器重新編碼。\n{error}", encoder.label());
                outbox.send(Message::Log(text));
            }
        };
        export::run(&program, &output, true, &job, &cancel, &report)?;
        Ok(Message::Exported(output))
    });
}
