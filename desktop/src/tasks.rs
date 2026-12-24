//! 背景工作。每件事都在自己的執行緒完成，用訊息把進度與結果送回介面。

use eframe::egui;
use mirrorbeat::{
    audio::{self, Analysis},
    detect::{self, Candidate, Found},
    encoders::{self, Report},
    export::{self, Event, Job},
    photo::{capture_time, open_photo, TimeSource},
    alignment::Size,
};
use rayon::prelude::*;
use std::{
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
    pub path: PathBuf,
    pub size: Size,
    pub taken: Option<(chrono::NaiveDateTime, TimeSource)>,
    pub thumbnail: egui::ColorImage,
    pub found: Option<Found>,
}

pub struct Track {
    pub title: String,
    pub source: PathBuf,
    pub range: Option<(f64, f64)>,
    pub samples: Vec<f32>,
    pub stereo: Arc<Vec<i16>>,
}

pub struct Clip {
    pub path: PathBuf,
    pub stereo: Arc<Vec<i16>>,
    pub analysis: Analysis,
}

pub enum Message {
    Stage(String),
    /// 完成的比例，0 到 1。
    Progress(f32),
    Log(String),
    Photos(Vec<Loaded>, Option<f64>),
    Track(Track),
    Clip(Clip),
    Found(usize, Found),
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

/// 讀取照片、做縮圖並找出主體。
pub fn load_photos(outbox: Outbox, paths: Vec<PathBuf>, cancel: Arc<AtomicBool>) {
    spawn(outbox, move |outbox| {
        let total = paths.len();
        let done = AtomicU64::new(0);
        let load = |path: &PathBuf| -> Option<(Loaded, Vec<Candidate>)> {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let result = open_photo(path).and_then(|photo| {
                let candidates = detect::whole_photo(&photo);
                let size = photo.size;
                let small = photo.shrink(256)?;
                let loaded = Loaded {
                    path: path.clone(),
                    size,
                    taken: capture_time(path).ok(),
                    thumbnail: crate::frames::image(&small.bgr, small.size),
                    found: None,
                };
                Ok((loaded, candidates))
            });
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            outbox.send(Message::Stage(format!("讀取並偵測 {count} / {total}：{}", name(path))));
            outbox.send(Message::Progress(count as f32 / total as f32));
            result
                .map_err(|error| outbox.send(Message::Log(format!("讀取失敗 {}：{error}", name(path)))))
                .ok()
        };
        let results: Vec<_> = paths.par_iter().map(load).collect();
        if cancel.load(Ordering::Relaxed) {
            return Err(mirrorbeat::CANCELLED.into());
        }
        let (mut photos, candidates): (Vec<_>, Vec<_>) = results.into_iter().flatten().unzip();
        let (found, prior) = detect::agree(&candidates);
        for (photo, found) in photos.iter_mut().zip(found) {
            photo.found = found;
        }
        Ok(Message::Photos(photos, prior))
    });
}

/// 在點選的位置附近找主體。
pub fn detect_near(outbox: Outbox, index: usize, path: Arc<PathBuf>, point: (f64, f64), prior: Option<f64>) {
    thread::spawn(move || {
        outbox.send(match open_photo(&path) {
            Ok(photo) => {
                let hint = prior.map(|prior| prior * f64::from(photo.size.width.min(photo.size.height)));
                let mut found = detect::near(&photo, point.0, point.1, hint);
                found.confidence = found.confidence.max(0.6);
                Message::Found(index, found)
            }
            Err(error) => Message::Notice(format!("點選偵測失敗：{error}")),
        });
    });
}

/// 重新偵測一張照片。
pub fn detect_one(outbox: Outbox, index: usize, path: Arc<PathBuf>) {
    thread::spawn(move || {
        let found = open_photo(&path).map(|photo| detect::agree(&[detect::whole_photo(&photo)]).0);
        outbox.send(match found.as_deref() {
            Ok([Some(found)]) => Message::Found(index, *found),
            Ok(_) => Message::Notice("找不到主體，請用「點選主體位置」指定".into()),
            Err(error) => Message::Notice(format!("偵測失敗：{error}")),
        });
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
        let (samples, stereo) = rayon::join(
            || audio::decode(&program, &clip, &cancel),
            || audio::decode_stereo(&program, &clip, &cancel),
        );
        let analysis = audio::analyse(&samples?, bpm)?;
        Ok(Message::Clip(Clip {
            path: clip,
            stereo: Arc::new(stereo?),
            analysis,
        }))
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
