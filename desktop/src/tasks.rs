//! 背景工作。每件事都在自己的執行緒完成，用訊息把進度與結果送回介面。

use crate::app::{
    library::Event as LibraryEvent,
    setup::{Event as SetupEvent, Supplies},
};
use eframe::egui;
use mirrorbeat::{
    alignment::Size,
    audio,
    detect::{self, Found},
    encoders::{self, Report},
    export::{self, Event, Job},
    housekeeping::{Backup, Places},
    job::Taken,
    library::Library,
    mix::Wave,
    onset::SAMPLE_RATE,
    peaks::Peaks,
    photo::{capture_time, file_time, open_photo, Photo, TimeSource},
    project::{self, Opened, Project, Pulse, Saved, Saving, Sound},
    video::{self, Info},
    youtube::{Download, Step},
};
use rayon::prelude::*;
use std::{
    borrow::Cow,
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

/// 超過這個秒數的音源（長達數小時的合輯）只解開用得到的部分。
pub const LONG: f64 = 20.0 * 60.0;
/// 只解一部分時，前後各多解幾秒，稍微拉長也不必重來。
pub const AROUND: f64 = 30.0;

/// 讀好的一張照片或一支影片。
pub struct Loaded {
    pub path: PathBuf,
    pub name: String,
    pub size: Size,
    pub taken: Option<Taken>,
    pub thumbnail: egui::ColorImage,
    /// 影片才有。
    pub video: Option<Info>,
    /// 偵測到的主體；沒有要偵測或找不到就是 None。
    pub found: Option<Found>,
}

/// 讀好的專案。全部讀完才交給介面，所以取消或失敗都會停在原本的作品。
pub struct Opening {
    /// 之後存檔的位置；None 是還沒存過的作品。
    pub path: Option<PathBuf>,
    pub project: Project,
    /// 專案用到的照片與影片，每個檔案一份。
    pub media: Vec<Loaded>,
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
    /// 指定的 BPM，0 是自動；None 是沿用素材庫裡這首歌記得的。
    pub bpm_hint: Option<f64>,
    pub editing: Option<Editing>,
    /// 選好之後換掉時間軸上的哪一段；None 是新增一段。
    pub target: Option<u64>,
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
    pub stereo: Stereo,
    /// 這首歌的速度；找不到拍子，或很長而沒有分析過就是 None。
    pub bpm: Option<f64>,
}

/// 在選段視窗選好的一段。
pub struct Cut {
    pub source: Source,
    pub range: (f64, f64),
    /// 整首的秒數。
    pub length: f64,
    /// 片段名稱，可以留空。
    pub name: String,
    pub replace: bool,
    /// 只存進素材庫，專案的音樂不變。
    pub store_only: bool,
}

/// 選好、要放到音樂軌上的一段。
pub struct Picked {
    /// 換掉時間軸上的哪一段；None 是新增一段。
    pub target: Option<u64>,
    pub sound: Sound,
    /// 素材庫裡的歌曲與片段代號。
    pub library: Option<(String, String)>,
}

/// 解開的一份音源，播放與畫波形都用它。
pub struct Decoded {
    pub wave: Wave,
    pub peaks: Peaks,
}

/// 48 kHz 雙聲道的波形，選段視窗與試聽用。
pub type Stereo = Arc<Vec<i16>>;

pub enum Message {
    Stage(String),
    /// 完成的比例，0 到 1。
    Progress(f32),
    Log(String),
    /// 讀好的素材，與讀不出來的檔案和原因。
    Media(Vec<Loaded>, Vec<String>),
    Opened(Box<Opening>),
    Saved(PathBuf, Saved),
    Downloaded(Download),
    Track(Track),
    Picked(Box<Picked>),
    Library(LibraryEvent),
    /// 一份音源解開了，以取消旗標辨認是哪一次。
    Wave(PathBuf, Arc<AtomicBool>, Result<Decoded, String>),
    /// 一份音源的拍點，與當時要求分析的範圍、指定的 BPM。
    Pulse(PathBuf, (f64, f64), f64, Result<Pulse, String>),
    Setup(SetupEvent),
    /// 在點選的位置找到的主體，第一個是片段的代號。
    Found(u64, Found),
    /// 重新偵測的結果；None 是找不到。
    Detected(Vec<(u64, Option<Found>)>),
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

/// 要讀取的一份素材。
struct Request {
    path: PathBuf,
    name: String,
    /// 要不要偵測主體。
    detect: bool,
}

/// 影片的第一格，和照片一樣處理。
fn open_picture(path: &Path, program: Option<&Path>, cancel: &AtomicBool) -> Result<(Photo, Option<Info>), String> {
    if !video::is_video(path) {
        return Ok((open_photo(path)?, None));
    }
    let program = program.ok_or("要先安裝 FFmpeg 才能讀取影片")?;
    let info = video::probe(program, path, cancel)?;
    let bgr = video::frame(program, path, &info, 0.0, info.size, cancel)?;
    Ok((Photo { size: info.size, bgr }, Some(info)))
}

/// 讀取照片與影片並做縮圖，需要的話順便偵測主體。第二個是讀不出來的檔案與原因。
fn read_media(
    outbox: &Outbox,
    requests: Vec<Request>,
    program: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<(Vec<Loaded>, Vec<String>), String> {
    let total = requests.len();
    let done = AtomicU64::new(0);
    let load = |request: Request| {
        if cancel.load(Ordering::Relaxed) {
            return Err(mirrorbeat::CANCELLED.to_owned());
        }
        let Request { path, name, detect } = request;
        let result = open_picture(&path, program, cancel).and_then(|(picture, video)| {
            let candidates = detect.then(|| detect::whole_photo(&picture));
            let size = picture.size;
            let small = picture.shrink(256)?;
            Ok((candidates, size, crate::frames::image(&small.bgr, small.size), video))
        });
        let count = done.fetch_add(1, Ordering::Relaxed) + 1;
        outbox.send(Message::Stage(format!("讀取素材 {count} / {total}：{name}")));
        outbox.send(Message::Progress(count as f32 / total as f32));
        let (candidates, size, thumbnail, video) = result.map_err(|error| format!("{name}：{error}"))?;
        let taken = match &video {
            None => capture_time(&path).ok(),
            Some(info) => info.taken.map(|time| (time, TimeSource::Taken)).or_else(|| file_time(&path).ok()),
        };
        Ok((candidates, Loaded { path, name, size, taken, thumbnail, video, found: None }))
    };
    let results: Vec<_> = photo_pool()?.install(|| requests.into_par_iter().map(load).collect());
    if cancel.load(Ordering::Relaxed) {
        return Err(mirrorbeat::CANCELLED.into());
    }
    let (mut media, mut unknown, mut candidates, mut failed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for result in results {
        match result {
            Ok((found, loaded)) => {
                if let Some(found) = found {
                    unknown.push(media.len());
                    candidates.push(found);
                }
                media.push(loaded);
            }
            Err(error) => failed.push(error),
        }
    }
    for (index, found) in unknown.into_iter().zip(agree(outbox, &candidates)) {
        media[index].found = found;
    }
    Ok((media, failed))
}

pub fn load_media(outbox: Outbox, paths: Vec<PathBuf>, program: Option<PathBuf>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let request = |path: PathBuf| Request { name: name(&path), path, detect: true };
        let requests = paths.into_iter().map(request).collect();
        let (media, failed) = read_media(outbox, requests, program.as_deref(), &cancel)?;
        Ok(Message::Media(media, failed))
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
    let Opened { mut project, mut missing, outside } = opened;
    let mut files = project.shots.iter().map(|shot| &shot.path).chain(project.layers.iter().map(|layer| &layer.path));
    if program.is_none() && files.any(|path| video::is_video(path)) {
        // 照樣開啟的話影片會不見，存檔就真的少掉了。
        return Err("這個專案用到影片，要先安裝 FFmpeg 才能開啟。安裝之後再開一次就可以了。".into());
    }
    // 同一個檔案用了好幾次也只讀一次。
    let mut requests: Vec<Request> = Vec::new();
    let mut known: HashMap<PathBuf, usize> = HashMap::new();
    let shots = project.shots.iter().map(|shot| (&shot.path, &shot.name, shot.found.is_none() && !shot.whole));
    for (path, name, detect) in shots.chain(project.layers.iter().map(|layer| (&layer.path, &layer.name, false))) {
        let place = *known.entry(path.clone()).or_insert_with(|| {
            requests.push(Request { path: path.clone(), name: name.clone(), detect: false });
            requests.len() - 1
        });
        requests[place].detect |= detect;
    }
    let (media, failed) = read_media(outbox, requests, program.as_deref(), cancel)?;
    missing.extend(failed);
    let found: HashMap<&PathBuf, &Loaded> = media.iter().map(|loaded| (&loaded.path, loaded)).collect();
    project.shots.retain_mut(|shot| {
        let Some(loaded) = found.get(&shot.path) else {
            return false;
        };
        shot.found = shot.found.or(loaded.found);
        measured(&mut shot.footage, loaded);
        true
    });
    project.layers.retain_mut(|layer| {
        let loaded = found.get(&layer.path);
        loaded.inspect(|loaded| measured(&mut layer.footage, loaded)).is_some()
    });
    if let Some(program) = &program {
        // 舊專案沒有記下整首的長度，不知道還能拉多長。
        let mut unreadable = Vec::new();
        for sound in project.sounds.iter_mut().filter(|sound| sound.length.is_none()) {
            outbox.send(Message::Stage(format!("讀取音樂：{}", sound.title)));
            match audio::duration(program, &sound.path, cancel) {
                Ok(length) => {
                    sound.length = Some(length);
                    if sound.seconds() <= 0.0 {
                        sound.range = (0.0, length);
                    }
                }
                Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
                Err(error) => {
                    missing.push(format!("{}：{error}", sound.title));
                    unreadable.push(sound.path.clone());
                }
            }
        }
        project.sounds.retain(|sound| !unreadable.contains(&sound.path));
    }
    Ok(Opening { path, project, media, missing, outside, backup: None })
}

/// 影片的長度以現在的檔案為準。
fn measured(footage: &mut Option<project::Footage>, loaded: &Loaded) {
    if let (Some(footage), Some(info)) = (footage, &loaded.video) {
        footage.length = info.seconds;
        footage.start = footage.start.min((info.seconds - 0.1).max(0.0));
    }
}

pub struct SaveJob {
    pub project: Project,
    pub path: PathBuf,
    /// 把素材都複製到專案旁邊。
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

/// 影片裡第幾秒的畫面；照片就是整張。
fn picture_at(path: &Path, time: f64, program: Option<&Path>) -> Result<Photo, String> {
    if !video::is_video(path) {
        return open_photo(path);
    }
    let (program, cancel) = (program.ok_or("找不到 FFmpeg")?, AtomicBool::new(false));
    let info = video::probe(program, path, &cancel)?;
    Ok(Photo { size: info.size, bgr: video::frame(program, path, &info, time, info.size, &cancel)? })
}

/// 在點選的位置附近找主體。id 是片段的代號，time 是影片正在看的時刻，
/// usual 是其他照片中主體的半徑佔短邊的比例。
pub fn detect_near(
    outbox: Outbox,
    program: Option<PathBuf>,
    (id, path, time): (u64, Arc<PathBuf>, f64),
    point: (f64, f64),
    usual: Option<f64>,
) {
    thread::spawn(move || {
        outbox.send(match picture_at(&path, time, program.as_deref()) {
            Ok(photo) => {
                let hint = usual.map(|usual| usual * f64::from(photo.size.width.min(photo.size.height)));
                let mut found = detect::near(&photo, point.0, point.1, hint);
                found.confidence = found.confidence.max(0.6);
                Message::Found(id, found)
            }
            Err(error) => Message::Notice(format!("點選偵測失敗：{error}")),
        });
    });
}

/// 要重新偵測的一個片段。
pub struct Search {
    pub id: u64,
    pub path: Arc<PathBuf>,
    pub name: String,
    /// 影片看第幾秒的畫面。
    pub time: f64,
}

/// 重新偵測主體；好幾張的話以整組共同的半徑互相校正。
pub fn detect_again(outbox: Outbox, program: Option<PathBuf>, searches: Vec<Search>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let total = searches.len();
        let done = AtomicU64::new(0);
        let search = |Search { path, name, time, .. }: &Search| {
            if cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            let candidates = picture_at(path, *time, program.as_deref()).map(|photo| detect::whole_photo(&photo));
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            outbox.send(Message::Stage(format!("偵測 {count} / {total}：{name}")));
            outbox.send(Message::Progress(count as f32 / total as f32));
            candidates.unwrap_or_else(|error| {
                outbox.send(Message::Log(format!("讀取失敗 {name}：{error}")));
                Vec::new()
            })
        };
        let candidates: Vec<_> = photo_pool()?.install(|| searches.par_iter().map(search).collect());
        if cancel.load(Ordering::Relaxed) {
            return Err(mirrorbeat::CANCELLED.into());
        }
        let found = agree(outbox, &candidates);
        Ok(Message::Detected(searches.into_iter().map(|search| search.id).zip(found).collect()))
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
        open_source(outbox, &ffmpeg, library.as_ref(), source, failure, &cancel)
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
        open_source(outbox, &program, library.as_ref(), source, failure, &cancel)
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
    let known = library.find_copy(&source.path, cancel).filter(|_| youtube.is_none());
    let add = || library.add(&source.path, program, Some(&source.title), youtube, cancel, &report);
    match known.map_or_else(add, Ok) {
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
    library: Option<&Library>,
    mut source: Source,
    failure: Option<String>,
    cancel: &AtomicBool,
) -> Result<Message, String> {
    outbox.send(Message::Stage("讀取音樂並繪製波形".into()));
    let (samples, stereo) = rayon::join(
        || audio::decode(program, &source.path, cancel),
        || audio::decode_stereo(program, &source.path, cancel),
    );
    let (samples, stereo) = (samples?, Arc::new(stereo?));
    // 先知道這首歌的速度，選段視窗才算得出放完照片要多長；用別首歌的速度算出來的是錯的。
    let stored = source.track.as_ref().and_then(|id| library?.track(id));
    let known = stored.as_ref().map(|track| track.bpm_hint);
    let hint = source.bpm_hint.or(known).unwrap_or(0.0);
    source.bpm_hint = Some(hint);
    let length = samples.len() as f64 / f64::from(SAMPLE_RATE);
    let pulse = stored.and_then(|track| track.pulse);
    let bpm = match &pulse {
        Some(pulse) if known == Some(hint) => Some(pulse.bpm),
        _ if length > LONG => None, // 整首分析太久，選好之後只分析用到的部分。
        _ => {
            outbox.send(Message::Stage("分析拍點".into()));
            // 只是開來看看，不能換掉素材庫裡用別的 BPM 分析好的結果。
            let library = library.filter(|_| pulse.is_none());
            match find_pulse(program, library, &source.path, Some(&samples), ((0.0, length), length), hint, cancel) {
                Ok(pulse) => Some(pulse.bpm),
                Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
                Err(_) => None,
            }
        }
    };
    let track = Track { samples, stereo, bpm, source };
    if let Some(error) = failure {
        outbox.send(Message::Library(LibraryEvent::NotStored(error)));
    }
    Ok(Message::Track(track))
}

/// 找出音源的拍點。整首分析一次就好，之後怎麼剪切點都不會跑掉；素材庫裡的歌會記著，換個專案也不必重來。
/// 很長的合輯只分析 range 前後這一段。whole 是已經解開的整首，有的話就不必再解一次。
fn find_pulse(
    program: &Path,
    library: Option<&Library>,
    path: &Path,
    whole: Option<&[f32]>,
    (range, length): ((f64, f64), f64),
    bpm_hint: f64,
    cancel: &AtomicBool,
) -> Result<Pulse, String> {
    let track = library.and_then(|library| library.track(&library.owner(path)?));
    let known = track.as_ref().filter(|track| track.bpm_hint == bpm_hint).and_then(|track| track.pulse.clone());
    if let Some(pulse) = known.filter(|pulse| pulse.is_known(range)) {
        return Ok(pulse);
    }
    let part = part_of(length, range);
    let samples = match whole.filter(|_| part == (0.0, length)) {
        Some(samples) => Cow::Borrowed(samples),
        None => Cow::Owned(audio::decode_part(program, path, part, cancel)?),
    };
    let analysis = audio::analyse(&samples, (bpm_hint > 0.0).then_some(bpm_hint))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(mirrorbeat::CANCELLED.into());
    }
    let pulse = Pulse {
        bpm: analysis.bpm,
        beats: analysis.beats.iter().map(|beat| beat + part.0).collect::<Vec<_>>().into(),
        // 檔案比記下來的短時，也要當作這一段都看過了，不然會一直重新分析。
        covers: (part.0.min(range.0), part.1.max(range.1)),
        version: mirrorbeat::beats::VERSION,
    };
    if let (Some(library), Some(track)) = (library, track) {
        let _ = library.set_pulse(&track.id, bpm_hint, &pulse); // 失敗只是下次要重新分析。
    }
    Ok(pulse)
}

/// 要解開的部分：整首，或是很長時只有 range 前後這一段。
pub fn part_of(length: f64, range: (f64, f64)) -> (f64, f64) {
    if length <= LONG {
        (0.0, length)
    } else {
        ((range.0 - AROUND).max(0.0), (range.1 + AROUND).min(length))
    }
}

/// 在背景分析已經放在軌道上的音樂，不擋住操作。
pub fn analyse(outbox: Outbox, program: PathBuf, library: Option<Library>, sound: &Sound, bpm_hint: f64) {
    let (path, range) = (sound.path.clone(), sound.range);
    let length = sound.length.unwrap_or(range.1);
    thread::spawn(move || {
        let cancel = AtomicBool::new(false);
        let pulse = find_pulse(&program, library.as_ref(), &path, None, (range, length), bpm_hint, &cancel);
        outbox.send(Message::Pulse(path, range, bpm_hint, pulse));
    });
}

/// 一段音樂連同它的拍點。找不到拍子的（例如音效）照樣能用，只是照片不跟著它換。
fn with_pulse(
    outbox: &Outbox,
    program: &Path,
    library: Option<&Library>,
    mut sound: Sound,
    cancel: &AtomicBool,
) -> Result<Sound, String> {
    outbox.send(Message::Stage("分析拍點".into()));
    let length = sound.length.unwrap_or(sound.range.1);
    match find_pulse(program, library, &sound.path, None, (sound.range, length), sound.bpm_hint, cancel) {
        Ok(pulse) => sound.pulse = Some(pulse),
        Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
        Err(error) => {
            outbox.send(Message::Log(format!("{} 找不到拍點，畫面不會跟著它換：{error}", sound.title)));
            sound.leads = false;
        }
    }
    Ok(sound)
}

/// 把選好的一段存進素材庫，再連同拍點交給專案使用。piece 是剪出片段時暫時用的檔案。
pub fn cut_clip(
    outbox: Outbox,
    program: PathBuf,
    library: Option<Library>,
    cut: Cut,
    piece: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let Cut { source, range, length, name, replace, store_only } = cut;
        let mut place = None;
        if let (Some(library), Some(track)) = (&library, source.track) {
            outbox.send(Message::Stage("儲存片段".into()));
            audio::extract(&program, &source.path, range, &piece, &cancel)?;
            let old = source.editing.as_ref().filter(|_| replace).map(|editing| &*editing.clip);
            let stored = library.save_clip(&track, range, &piece, &name, old);
            let _ = std::fs::remove_file(&piece);
            list_tracks(outbox, library);
            if store_only {
                return stored.map(|clip| Message::Library(LibraryEvent::Stored(track, clip)));
            }
            match stored {
                Ok(clip) => place = Some((track, clip.id)),
                Err(error) => outbox.send(Message::Library(LibraryEvent::NotStored(error))),
            }
        }
        // 指定的 BPM 是跟著歌的，不沿用上一首的。
        let bpm_hint = source.bpm_hint.unwrap_or(0.0);
        let sound = Sound { length: Some(length), bpm_hint, ..Sound::new(source.title, source.path, range) };
        let sound = with_pulse(outbox, &program, library.as_ref(), sound, &cancel)?;
        Ok(Message::Picked(Box::new(Picked { target: source.target, sound, library: place })))
    });
}

/// 素材庫的一段，用的是整首的原始檔。
pub fn stored_sound(library: &Library, track: &str, clip: Option<&str>) -> Result<Sound, String> {
    let track = library.track(track).ok_or("這首歌已經不在素材庫裡")?;
    let range = match clip {
        Some(clip) => track.clip(clip).ok_or("這個片段已經不在素材庫裡")?.range,
        None => (0.0, track.duration),
    };
    let mut sound = Sound {
        length: Some(track.duration.max(range.1)),
        ..Sound::new(track.title.clone(), library.source(&track), range)
    };
    let old = clip.and_then(|clip| track.clip(clip)).filter(|clip| clip.analysis.is_some());
    if let Some(pulse) = track.pulse.as_ref().filter(|pulse| pulse.has(range)) {
        // 用舊方法分析的也先拿來用，連同指定的 BPM；放上時間軸之後會自動重新分析。
        (sound.pulse, sound.bpm_hint) = (Some(pulse.clone()), track.bpm_hint);
    } else if let Some(clip) = old {
        // 以前是一段一段分析的，沿用當時的拍點。
        sound.bpm_hint = clip.bpm_hint;
        sound.pulse = clip.analysis.as_ref().map(|analysis| Pulse {
            bpm: analysis.bpm,
            beats: analysis.beats.iter().map(|beat| beat + range.0).collect::<Vec<_>>().into(),
            covers: range,
            version: 1,
        });
    }
    Ok(sound)
}

/// 匯入很多首：整首存進素材庫，再一起放上時間軸。沒有素材庫或存不進去時，直接用原本的檔案。
/// 壞掉的逐一回報，其他的照樣匯入。
pub fn import_songs(
    outbox: Outbox,
    program: PathBuf,
    library: Option<Library>,
    files: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) {
    spawn(outbox, move |outbox| {
        let (mut sounds, mut failed, mut not_stored) = (Vec::new(), Vec::new(), None);
        for (index, file) in files.iter().enumerate() {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            outbox.send(Message::Stage(format!("匯入音樂 {} / {}：{name}", index + 1, files.len())));
            outbox.send(Message::Progress(index as f32 / files.len() as f32));
            let title = file.file_stem().unwrap_or_default().to_string_lossy();
            let mut source = Source { title: title.into(), path: file.clone(), ..Default::default() };
            let failure = store(outbox, &program, library.as_ref(), &mut source, None, &cancel)?;
            let sound = match (&library, &source.track) {
                (Some(library), Some(track)) => stored_sound(library, track, None),
                _ => audio::duration(&program, &source.path, &cancel).map(|length| Sound {
                    length: Some(length),
                    ..Sound::new(source.title, source.path, (0.0, length))
                }),
            };
            match sound {
                Ok(sound) => {
                    sounds.push(sound);
                    not_stored = not_stored.or(failure);
                }
                Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
                Err(error) => failed.push(format!("{name}：{error}")),
            }
        }
        if let Some(error) = not_stored {
            outbox.send(Message::Library(LibraryEvent::NotStored(error)));
        }
        Ok(Message::Library(LibraryEvent::Imported(sounds, failed)))
    });
}

/// 解開一份音源的 part 這一段，之後才能播放與畫波形。
pub fn decode_wave(outbox: Outbox, program: PathBuf, path: PathBuf, part: (f64, f64), cancel: Arc<AtomicBool>) {
    thread::spawn(move || {
        let wave = audio::decode_range(&program, &path, part, &cancel);
        let decoded = wave.map(|wave| Decoded { peaks: Peaks::new(&wave), wave });
        outbox.send(Message::Wave(path, cancel, decoded));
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
