//! 把時間表上的照片、影片、文字與聲音輸出成影片。命令列與桌面版共用這個入口。
//!
//! 每個片段各有一條執行緒在背景準備畫面：照片對齊好就是一格，影片一格接一格解出來。
//! 合成時依照順序取用，同一批的好幾格同時計算。

use crate::{
    alignment::{overlaid, patch, placement, render, whole, Circle, Fill, Patch, Placement, Sampling, Size},
    audio,
    encode::{encode_frames, Quality, VideoFormat},
    encoders::Encoder,
    fx::{Effects, Moment, Motion},
    job::Part,
    mix::{self, Mix},
    overlay::{self, Layers, Texts},
    photo::open_photo,
    planner::Span,
    project::{Footage, Layer},
    video::{self, Reader},
};
use rayon::prelude::*;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    thread::{self, Scope},
    time::Duration,
};

/// 最多先準備後面幾個片段。
const AHEAD: usize = 4;
/// 疊在上面的影片提早幾秒開始解碼。
const EARLY: f64 = 1.0;

/// 主畫面的一段。
#[derive(Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    /// None 是不對齊主體，把整張放進畫面。
    pub subject: Option<Circle>,
    /// 疊在畫面上的拍攝日期；空字串不顯示。
    pub date: String,
    pub footage: Option<Footage>,
}

pub struct Job {
    pub clips: Vec<Clip>,
    pub spans: Vec<Span>,
    /// 疊在主畫面上的照片與影片，後面的在上面。
    pub layers: Vec<Layer>,
    pub canvas: Size,
    /// 成品中主體的位置與半徑；None 是置中並佔短邊 80%。
    pub target: Option<Circle>,
    pub fill: Fill,
    pub fps: u32,
    pub quality: Quality,
    /// 沒有聲音就是空的。
    pub parts: Vec<Part>,
    /// 整支影片聲音的淡入與淡出秒數。
    pub fade: (f64, f64),
    pub effects: Effects,
    pub beats: Vec<f64>,
    pub texts: Texts,
    /// 排程的提醒，例如音樂不夠長、有片段排不進去。
    pub notice: Option<String>,
}

pub enum Event {
    /// 已送進編碼器的影格數、總數與使用的編碼器。
    Progress(u64, u64, Encoder),
    /// 顯示卡編碼失敗，改用處理器重來。
    Fallback(Encoder, String),
}

type Frame = Arc<Vec<u8>>;

pub fn run(
    program: &Path,
    output: &Path,
    overwrite: bool,
    job: &Job,
    cancel: &AtomicBool,
    report: &(dyn Fn(Event) + Sync),
) -> Result<(), String> {
    let (motion, total) = schedule(job)?;
    let seconds = total as f64 / f64::from(job.fps);
    let sound = mix(program, job, seconds, cancel)?;
    let encode = |quality| encode(program, output, overwrite, job, (&motion, total), sound.as_ref(), quality, cancel, report);
    match encode(job.quality) {
        // 試編過關但這支編不動：畫面超過硬體上限、顯示記憶體不足、驅動重啟……
        Err(error) if job.quality.encoder.is_hardware() && error.starts_with("FFmpeg 編碼失敗") => {
            report(Event::Fallback(job.quality.encoder, error));
            encode(Quality {
                encoder: Encoder::X264,
                ..job.quality
            })
        }
        result => result,
    }
}

/// 解出每一段聲音，混成 seconds 秒的一條；沒有聲音就是 None。
fn mix(program: &Path, job: &Job, seconds: f64, cancel: &AtomicBool) -> Result<Option<Mix>, String> {
    let load = |part: &Part| {
        let range = (part.from, part.from + part.length);
        Ok(mix::Part {
            wave: audio::decode_range(program, &part.path, range, cancel)?,
            from: part.from,
            at: part.at,
            length: part.length,
            volume: part.volume,
            fade: part.fade,
            music: part.music,
        })
    };
    let parts = job.parts.par_iter().map(load).collect::<Result<Vec<_>, String>>()?;
    Ok((!parts.is_empty()).then(|| Mix::new(parts, seconds, job.fade)))
}

#[allow(clippy::too_many_arguments)]
fn encode(
    program: &Path,
    output: &Path,
    overwrite: bool,
    job: &Job,
    (motion, total): (&Motion, u64),
    sound: Option<&Mix>,
    mut quality: Quality,
    cancel: &AtomicBool,
    report: &(dyn Fn(Event) + Sync),
) -> Result<(), String> {
    let moving = job.effects.is_active() || job.clips.iter().any(|clip| clip.footage.is_some());
    if moving && quality.encoder.has_constant_quantizer() {
        quality.crf = (quality.crf + 5).min(51); // 每格都在動時跟 x264 一樣放寬，檔案才不會暴增。
    }
    let format = VideoFormat {
        width: job.canvas.width,
        height: job.canvas.height,
        fps: job.fps,
    };
    encode_frames(program, output, overwrite, &format, quality, sound, cancel, |pipe| {
        let mut done = 0;
        produce(Some(program), job, motion, total, cancel, &mut |frame| {
            pipe.write_all(frame).map_err(|error| format!("無法傳送畫格：{error}"))?;
            done += 1;
            report(Event::Progress(done, total, quality.encoder));
            Ok(())
        })
    })
}

/// 不編碼，直接取得送進編碼器的每一格 BGR24，用來檢查畫面。只有照片時不需要 FFmpeg。
pub fn frames(
    program: Option<&Path>,
    job: &Job,
    cancel: &AtomicBool,
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let (motion, total) = schedule(job)?;
    produce(program, job, &motion, total, cancel, &mut sink)
}

fn schedule(job: &Job) -> Result<(Motion<'_>, u64), String> {
    if job.clips.len() != job.spans.len() {
        return Err("片段數與排程不符".into());
    }
    let motion = Motion::new(&job.spans, &job.beats, job.effects)?;
    let total = motion.frame_count(job.fps)?;
    Ok((motion, total))
}

/// 依序產生 total 格交給 sink。畫格同時由好幾條執行緒計算，交出去的順序固定。
fn produce(
    program: Option<&Path>,
    job: &Job,
    motion: &Motion,
    total: u64,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let stop = AtomicBool::new(false);
    let workers = thread::available_parallelism().map_or(4, |count| count.get()).clamp(2, 8);
    let (sender, receiver) = mpsc::sync_channel::<Result<Frame, String>>(workers);
    thread::scope(|scope| {
        let work = Work { program, job, stop: &stop, cancel };
        scope.spawn(move || {
            if let Err(error) = compose(scope, work, motion, total, workers, &sender) {
                let _ = sender.send(Err(error));
            }
        });
        let mut done = 0;
        let result = receiver.iter().try_for_each(|frame| {
            done += 1;
            sink(&frame?)
        });
        stop.store(true, Ordering::Relaxed);
        drop(receiver);
        match result {
            Ok(()) if done != total => Err(crate::CANCELLED.into()),
            result => result,
        }
    })
}

/// 背景執行緒共用的東西。
#[derive(Clone, Copy)]
struct Work<'a> {
    program: Option<&'a Path>,
    job: &'a Job,
    stop: &'a AtomicBool,
    cancel: &'a AtomicBool,
}

impl Work<'_> {
    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed)
    }
}

/// 時間軸上的一個畫面來源。
#[derive(Clone, Copy)]
enum Place {
    Clip(usize),
    Layer(usize),
}

/// 來源畫格怎麼放進成品。
struct Geometry {
    size: Size,
    placement: Placement,
    canvas: Size,
    /// None 是疊在上面的一塊，不補邊。
    fill: Option<Fill>,
}

impl Geometry {
    fn new(job: &Job, place: Place, size: Size) -> Result<Self, String> {
        let (placement, fill) = match place {
            Place::Clip(index) => match job.clips[index].subject {
                Some(subject) => (placement(size, job.canvas, subject, job.target)?, Some(job.fill)),
                None => (whole(size, job.canvas)?, Some(job.fill)),
            },
            Place::Layer(index) => {
                let layer = &job.layers[index];
                (overlaid(size, job.canvas, (layer.x, layer.y), layer.width)?, None)
            }
        };
        Ok(Self {
            size,
            placement,
            canvas: job.canvas,
            fill,
        })
    }

    fn finish(&self, pixels: &[u8]) -> Result<Picture, String> {
        Ok(match self.fill {
            Some(fill) => Picture::Full(render(pixels, self.size, self.canvas, &self.placement, fill)?.into()),
            None => Picture::Part(patch(pixels, self.size, self.canvas, &self.placement)?.into()),
        })
    }
}

#[derive(Clone)]
enum Picture {
    /// 對齊好的完整畫格。
    Full(Frame),
    /// 疊在上面的一塊。
    Part(Arc<Patch>),
    /// 影片剛解出來的一格。合成時才對齊，好幾格就能同時算。
    Raw(Frame, Arc<Geometry>),
}

impl Picture {
    fn finish(&self) -> Result<Self, String> {
        match self {
            Self::Raw(pixels, geometry) => geometry.finish(pixels),
            ready => Ok(ready.clone()),
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Full(a), Self::Full(b)) | (Self::Raw(a, _), Self::Raw(b, _)) => Arc::ptr_eq(a, b),
            (Self::Part(a), Self::Part(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// 準備一個來源的畫面並依序送出。照片只有一格；影片播完就不再送，畫面停在最後一格。
fn supply(work: Work, place: Place, first: f64, sender: &SyncSender<Result<Picture, String>>) -> Result<(), String> {
    let job = work.job;
    let (path, footage, start) = match place {
        Place::Clip(index) => (&job.clips[index].path, job.clips[index].footage, job.spans[index].start),
        Place::Layer(index) => (&job.layers[index].path, job.layers[index].footage, job.layers[index].at),
    };
    let named = |error: String| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if error == crate::CANCELLED { error } else { format!("{name}：{error}") }
    };
    let Some(footage) = footage else {
        let photo = open_photo(path).map_err(named)?;
        let picture = Geometry::new(job, place, photo.size)?.finish(&photo.bgr)?;
        let _ = sender.send(Ok(picture));
        return Ok(());
    };
    let program = work.program.ok_or("找不到 FFmpeg，無法讀取影片")?;
    let info = video::probe(program, path, work.stop).map_err(named)?;
    let mut geometry = Geometry::new(job, place, info.size)?;
    let scaled = geometry.placement.size;
    if scaled.width < info.size.width && scaled.height < info.size.height {
        // 縮小交給 FFmpeg，少搬很多像素。
        geometry.size = scaled;
        geometry.placement.sampling = Sampling::Original;
    }
    let geometry = Arc::new(geometry);
    let time = footage.start + (first - start).max(0.0);
    let mut reader = Reader::open(program, path, &info, time, job.fps, geometry.size).map_err(named)?;
    while !work.is_stopped() {
        let mut pixels = Vec::new();
        if !reader.next(&mut pixels).map_err(named)? {
            break;
        }
        if sender.send(Ok(Picture::Raw(Arc::new(pixels), geometry.clone()))).is_err() {
            break;
        }
    }
    Ok(())
}

/// 背景準備中的一個來源。
struct Feed {
    receiver: Receiver<Result<Picture, String>>,
    last: Option<Picture>,
}

impl Feed {
    /// first 是第一次用到它的時刻。
    fn open<'scope, 'env>(scope: &'scope Scope<'scope, 'env>, work: Work<'env>, place: Place, first: f64) -> Self {
        let (sender, receiver) = mpsc::sync_channel(3);
        scope.spawn(move || {
            let result = std::panic::catch_unwind(|| supply(work, place, first, &sender))
                .unwrap_or_else(|_| Err("處理畫面時發生未預期的錯誤".into()));
            if let Err(error) = result {
                let _ = sender.send(Err(error));
            }
        });
        Self { receiver, last: None }
    }

    /// 下一格；沒有新的就沿用最後一格。
    fn next(&mut self, work: Work) -> Result<Picture, String> {
        loop {
            match self.receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(picture) => {
                    let picture = picture?;
                    self.last = Some(picture.clone());
                    return Ok(picture);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return self.last.clone().ok_or_else(|| "影片裡沒有可以使用的畫面".into());
                }
                Err(RecvTimeoutError::Timeout) if work.is_stopped() => return Err(crate::CANCELLED.into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// 換到下一個片段後，轉場要用的最後一格。
    fn last(mut self, work: Work) -> Result<Picture, String> {
        match self.last.take() {
            Some(picture) => Ok(picture),
            None => self.next(work), // 比一格還短的片段，還沒拿過就換掉了。
        }
    }
}

/// 一格的內容。
struct Recipe {
    moment: Moment,
    current: Picture,
    previous: Option<Picture>,
    layers: Vec<Picture>,
    texts: Option<Arc<overlay::Layer>>,
}

impl Recipe {
    fn is_same(&self, other: &Self) -> bool {
        self.moment.is_plain()
            && other.moment.is_plain()
            && self.current.is_same(&other.current)
            && self.layers.len() == other.layers.len()
            && self.layers.iter().zip(&other.layers).all(|(a, b)| a.is_same(b))
            && self.texts.as_ref().map(Arc::as_ptr) == other.texts.as_ref().map(Arc::as_ptr)
    }

    fn draw(&self, motion: &Motion, canvas: Size, center: (f64, f64)) -> Result<Frame, String> {
        let full = |picture: &Picture| match picture.finish()? {
            Picture::Full(frame) => Ok(frame),
            _ => Err("主畫面的畫格不完整".to_owned()),
        };
        let current = full(&self.current)?;
        let mut frame = if !self.moment.is_plain() {
            let previous = self.previous.as_ref().map(full).transpose()?;
            motion.compose(&self.moment, &current, previous.as_ref().map(|frame| &frame[..]), canvas, center)
        } else if self.layers.is_empty() && self.texts.is_none() {
            return Ok(current);
        } else {
            current.to_vec()
        };
        for layer in &self.layers {
            if let Picture::Part(patch) = layer.finish()? {
                patch.draw(&mut frame, canvas);
            }
        }
        if let Some(texts) = &self.texts {
            texts.blend(&mut frame, canvas);
        }
        Ok(Arc::new(frame))
    }
}

fn compose<'scope, 'env>(
    scope: &'scope Scope<'scope, 'env>,
    work: Work<'env>,
    motion: &Motion,
    total: u64,
    batch: usize,
    sender: &SyncSender<Result<Frame, String>>,
) -> Result<(), String> {
    let job = work.job;
    let texts = Layers::new(job.canvas, job.canvas);
    let center = job.target.map_or(
        (f64::from(job.canvas.width) / 2.0, f64::from(job.canvas.height) / 2.0),
        |target| (target.x, target.y),
    );
    let fps = f64::from(job.fps);
    // 時刻 time 之後的第一格；和 Timeline 一樣容許一點誤差。
    let first = |time: f64| ((time - 1e-6) * fps).ceil().max(0.0) / fps;
    let mut clips: VecDeque<Feed> = VecDeque::new();
    let (mut current, mut opened) = (0, 0);
    let mut before: Option<Picture> = None;
    let mut above: Vec<Option<Feed>> = job.layers.iter().map(|_| None).collect();
    let mut last: Option<(Recipe, Frame)> = None;
    let mut number = 0;
    while number < total {
        let mut recipes = Vec::new();
        while recipes.len() < batch && number < total {
            let time = number as f64 / fps;
            let moment = motion.at(time);
            while opened < job.clips.len() && opened <= moment.photo + AHEAD {
                clips.push_back(Feed::open(scope, work, Place::Clip(opened), first(job.spans[opened].start)));
                opened += 1;
            }
            while current < moment.photo {
                let done = clips.pop_front().ok_or("片段的順序不正確")?;
                before = Some(done.last(work)?);
                current += 1;
            }
            let picture = clips.front_mut().ok_or("片段的順序不正確")?.next(work)?;
            let mut layers = Vec::new();
            for (index, (layer, feed)) in job.layers.iter().zip(&mut above).enumerate() {
                let end = layer.at + layer.length;
                if time + 1e-6 >= end {
                    *feed = None;
                } else if time >= layer.at - EARLY {
                    let feed = feed.get_or_insert_with(|| Feed::open(scope, work, Place::Layer(index), first(layer.at)));
                    if time + 1e-6 >= layer.at {
                        layers.push(feed.next(work)?);
                    }
                }
            }
            recipes.push(Recipe {
                moment,
                current: picture,
                previous: moment.previous.and(before.clone()),
                layers,
                texts: texts.get(&job.texts.visible(&job.clips[moment.photo].date, time)),
            });
            number += 1;
        }
        // 靜止的畫面只畫一次，後面的影格共用同一份。
        let fresh: Vec<bool> = (0..recipes.len())
            .map(|index| match index.checked_sub(1) {
                Some(before) => !recipes[before].is_same(&recipes[index]),
                None => last.as_ref().is_none_or(|(known, _)| !known.is_same(&recipes[0])),
            })
            .collect();
        let drawn: Vec<Option<Frame>> = recipes
            .par_iter()
            .zip(&fresh)
            .map(|(recipe, &fresh)| {
                let center = if job.clips[recipe.moment.photo].subject.is_some() {
                    center
                } else {
                    // 未對齊的取景與目標圓無關，節拍放大也以畫布中心為準。
                    (f64::from(job.canvas.width) / 2.0, f64::from(job.canvas.height) / 2.0)
                };
                fresh.then(|| recipe.draw(motion, job.canvas, center)).transpose()
            })
            .collect::<Result<_, String>>()?;
        let mut shown = last.map(|(_, frame)| frame);
        for frame in drawn {
            if frame.is_some() {
                shown = frame;
            }
            let frame = shown.clone().expect("第一格一定會畫");
            if sender.send(Ok(frame)).is_err() {
                return Ok(());
            }
        }
        last = recipes.pop().zip(shown);
    }
    Ok(())
}
