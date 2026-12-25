//! 背景工作。每件事都在自己的執行緒完成，用訊息把進度與結果送回介面。

use eframe::egui;
use mirrorbeat::{
    alignment::Size,
    audio::{self, Analysis},
    detect::{self, Found},
    encoders::{self, Report},
    export::{self, Event, Job},
    housekeeping::{Backup, Places},
    photo::{capture_time, open_photo, TimeSource},
    project::{self, Audio, Opened, Project, Saved, Saving, Setup},
    youtube::{self, Download, Step},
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

pub struct Track {
    pub title: String,
    pub source: PathBuf,
    pub range: Option<(f64, f64)>,
    pub samples: Vec<f32>,
    pub stereo: Sound,
}

pub struct Clip {
    pub path: PathBuf,
    pub analysis: Analysis,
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

fn spawn(outbox: Outbox, work: impl FnOnce(&Outbox) -> Result<Message, String> + Send + 'static) {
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
    pub keep: HashSet<PathBuf>,
    pub known: HashMap<PathBuf, PathBuf>,
}

pub fn save_project(outbox: Outbox, job: SaveJob, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let options = Saving {
            copy: &|path| job.bundle || path.starts_with(&job.session),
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

/// 下載一支 YouTube 影片的聲音到新的資料夾。
pub fn download(
    outbox: Outbox,
    (program, ffmpeg): (PathBuf, PathBuf),
    link: String,
    folder: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let megabytes = |bytes: u64| bytes as f64 / f64::from(1 << 20);
        let report = |step| {
            let stage = match step {
                Step::Reading => "讀取影片資料".into(),
                Step::Downloading(done, Some(total)) => {
                    outbox.send(Message::Progress(done as f32 / total as f32));
                    format!("下載聲音　{:.1} / {:.1} MB", megabytes(done), megabytes(total))
                }
                Step::Downloading(done, None) => format!("下載聲音　{:.1} MB", megabytes(done)),
                Step::Retrying => "換個連線方式再試一次".into(),
                Step::Finishing => "取出聲音".into(),
            };
            outbox.send(Message::Stage(stage));
        };
        youtube::download(&program, &ffmpeg, &link, &folder, &cancel, &report).map(Message::Downloaded)
    });
}

/// 解碼整首音樂，準備選取片段。
pub fn open_track(
    outbox: Outbox,
    program: PathBuf,
    title: String,
    source: PathBuf,
    range: Option<(f64, f64)>,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        outbox.send(Message::Stage("讀取音樂並繪製波形".into()));
        let (samples, stereo) = rayon::join(
            || audio::decode(&program, &source, &cancel),
            || audio::decode_stereo(&program, &source, &cancel),
        );
        Ok(Message::Track(Track {
            title,
            samples: samples?,
            stereo: Arc::new(stereo?),
            source,
            range,
        }))
    });
}

/// 擷取片段並找出拍點。clip 已經存在時只重新分析。
pub fn prepare_clip(
    outbox: Outbox,
    program: PathBuf,
    cut: Option<(PathBuf, (f64, f64))>,
    clip: PathBuf,
    bpm: Option<f64>,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        if let Some((source, range)) = cut {
            outbox.send(Message::Stage("擷取片段".into()));
            audio::extract(&program, &source, range, &clip, &cancel)?;
        }
        outbox.send(Message::Stage("分析拍點".into()));
        let analysis = audio::analyse(&audio::decode(&program, &clip, &cancel)?, bpm)?;
        Ok(Message::Clip(Clip { path: clip, analysis }))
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
