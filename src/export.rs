//! 把一組照片輸出成影片。命令列與桌面版共用這個入口。

use crate::{
    alignment::{placement, render, Circle, Fill, Size},
    encode::{encode_frames, Quality, Soundtrack, VideoFormat},
    encoders::Encoder,
    fx::{Effects, Moment, Motion},
    overlay::{Layer, Layers, Texts},
    photo::open_photo,
    planner::Span,
};
use rayon::prelude::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
};

#[derive(Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub subject: Circle,
    /// 疊在畫面上的拍攝日期；空字串不顯示。
    pub date: String,
}

pub struct Job {
    pub clips: Vec<Clip>,
    pub spans: Vec<Span>,
    pub canvas: Size,
    /// 成品中主體的位置與半徑；None 是置中並佔短邊 80%。
    pub target: Option<Circle>,
    pub fill: Fill,
    pub fps: u32,
    pub quality: Quality,
    pub audio: Option<PathBuf>,
    pub fade: (f64, f64),
    pub effects: Effects,
    pub beats: Vec<f64>,
    pub texts: Texts,
    /// 排程的提醒，例如拍點不夠、有照片排不進去。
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
    let result = encode(program, output, overwrite, job, job.quality, cancel, report);
    match result {
        // 試編過關但這支編不動：畫面超過硬體上限、顯示記憶體不足、驅動重啟……
        Err(error) if job.quality.encoder.is_hardware() && error.starts_with("FFmpeg 編碼失敗") => {
            report(Event::Fallback(job.quality.encoder, error));
            let quality = Quality {
                encoder: Encoder::X264,
                ..job.quality
            };
            encode(program, output, overwrite, job, quality, cancel, report)
        }
        result => result,
    }
}

fn encode(
    program: &Path,
    output: &Path,
    overwrite: bool,
    job: &Job,
    mut quality: Quality,
    cancel: &AtomicBool,
    report: &(dyn Fn(Event) + Sync),
) -> Result<(), String> {
    let (motion, total) = schedule(job)?;
    if job.effects.is_active() && quality.encoder.has_constant_quantizer() {
        quality.crf = (quality.crf + 5).min(51); // 每格都在動時跟 x264 一樣放寬，檔案才不會暴增。
    }
    let format = VideoFormat {
        width: job.canvas.width,
        height: job.canvas.height,
        fps: job.fps,
    };
    let audio = job.audio.as_deref().map(|path| Soundtrack {
        path,
        frames: total,
        fade: job.fade,
    });
    encode_frames(program, output, overwrite, &format, quality, audio, cancel, |pipe| {
        let mut done = 0;
        produce(job, &motion, total, cancel, &mut |frame| {
            pipe.write_all(frame).map_err(|error| format!("無法傳送畫格：{error}"))?;
            done += 1;
            report(Event::Progress(done, total, quality.encoder));
            Ok(())
        })
    })
}

/// 不編碼，直接取得送進編碼器的每一格 BGR24，用來檢查畫面。
pub fn frames(job: &Job, cancel: &AtomicBool, mut sink: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let (motion, total) = schedule(job)?;
    produce(job, &motion, total, cancel, &mut sink)
}

fn schedule(job: &Job) -> Result<(Motion<'_>, u64), String> {
    if job.clips.len() != job.spans.len() {
        return Err("照片張數與排程不符".into());
    }
    let motion = Motion::new(&job.spans, &job.beats, job.effects)?;
    let total = motion.frame_count(job.fps)?;
    Ok((motion, total))
}

/// 依序產生 total 格交給 sink。畫格同時由好幾條執行緒計算，交出去的順序固定。
fn produce(
    job: &Job,
    motion: &Motion,
    total: u64,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let stop = AtomicBool::new(false);
    let stopped = || stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed);
    let workers = thread::available_parallelism().map_or(4, |count| count.get()).clamp(2, 8);
    let stills = Stills::new(job.clips.len(), workers.min(4));
    let (sender, receiver) = mpsc::sync_channel::<Result<Frame, String>>(workers);
    thread::scope(|scope| {
        for _ in 0..workers.min(4) {
            scope.spawn(|| stills.work(|index| still(job, index), &stopped));
        }
        let (stills, stopped) = (&stills, &stopped);
        scope.spawn(move || {
            let result = compose(job, motion, stills, total, workers, &sender, stopped);
            if let Err(error) = result {
                let _ = sender.send(Err(error));
            }
            stills.close();
        });
        let mut done = 0;
        let result = receiver.iter().try_for_each(|frame| {
            done += 1;
            sink(&frame?)
        });
        stop.store(true, Ordering::Relaxed);
        stills.close();
        drop(receiver);
        match result {
            Ok(()) if done != total => Err(crate::CANCELLED.into()),
            result => result,
        }
    })
}

/// 第 index 張照片對齊後的完整畫格。
fn still(job: &Job, index: usize) -> Result<Frame, String> {
    let clip = &job.clips[index];
    let name = || clip.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let photo = open_photo(&clip.path).map_err(|error| format!("{}：{error}", name()))?;
    let geometry = placement(photo.size, job.canvas, clip.subject, job.target)?;
    Ok(Arc::new(render(&photo.bgr, photo.size, job.canvas, &geometry, job.fill)?))
}

fn compose(
    job: &Job,
    motion: &Motion,
    stills: &Stills,
    total: u64,
    batch: usize,
    sender: &mpsc::SyncSender<Result<Frame, String>>,
    stopped: &(dyn Fn() -> bool + Sync),
) -> Result<(), String> {
    struct Recipe {
        moment: Moment,
        current: Frame,
        previous: Option<Frame>,
        layer: Option<Arc<Layer>>,
    }

    let layers = Layers::new(job.canvas, job.canvas);
    let center = job.target.map_or(
        (f64::from(job.canvas.width) / 2.0, f64::from(job.canvas.height) / 2.0),
        |target| (target.x, target.y),
    );
    let draw = |recipe: &Recipe| {
        let previous = recipe.previous.as_ref().map(|frame| frame.as_slice());
        let mut frame = if recipe.moment.is_plain() {
            if recipe.layer.is_none() {
                return recipe.current.clone();
            }
            recipe.current.to_vec()
        } else {
            motion.compose(&recipe.moment, &recipe.current, previous, job.canvas, center)
        };
        if let Some(layer) = &recipe.layer {
            layer.blend(&mut frame, job.canvas);
        }
        Arc::new(frame)
    };
    let mut last: Option<(Recipe, Frame)> = None;
    let mut number = 0;
    while number < total {
        let mut recipes = Vec::new();
        while recipes.len() < batch && number < total {
            let time = number as f64 / f64::from(job.fps);
            let moment = motion.at(time);
            let previous = moment.previous.map(|(index, _)| stills.get(index, stopped)).transpose()?;
            let items = job.texts.visible(&job.clips[moment.photo].date, Some(time));
            recipes.push(Recipe {
                moment,
                current: stills.get(moment.photo, stopped)?,
                previous,
                layer: layers.get(&items),
            });
            number += 1;
        }
        let same = |a: &Recipe, b: &Recipe| {
            a.moment.is_plain()
                && b.moment.is_plain()
                && Arc::ptr_eq(&a.current, &b.current)
                && a.layer.as_ref().map(Arc::as_ptr) == b.layer.as_ref().map(Arc::as_ptr)
        };
        // 靜止的畫面只畫一次，後面的影格共用同一份。
        let source: Vec<Option<usize>> = (0..recipes.len())
            .map(|index| match index.checked_sub(1) {
                Some(before) if same(&recipes[before], &recipes[index]) => None,
                None if last.as_ref().is_some_and(|(known, _)| same(known, &recipes[0])) => None,
                _ => Some(index),
            })
            .collect();
        let drawn: Vec<Option<Frame>> =
            source.par_iter().map(|index| index.map(|index| draw(&recipes[index]))).collect();
        let mut current = last.map(|(_, frame)| frame);
        for frame in drawn {
            if frame.is_some() {
                current = frame;
            }
            let frame = current.clone().expect("第一格一定會畫");
            if sender.send(Ok(frame)).is_err() {
                return Ok(());
            }
        }
        last = recipes.pop().zip(current);
    }
    Ok(())
}

/// 在背景先算好接下來幾張照片；取用順序只會往前。
struct Stills {
    count: usize,
    ahead: usize,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    next: usize,
    wanted: usize,
    closed: bool,
    ready: HashMap<usize, Result<Frame, String>>,
}

impl Stills {
    fn new(count: usize, ahead: usize) -> Self {
        Self {
            count,
            ahead,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    fn work(&self, make: impl Fn(usize) -> Result<Frame, String>, stopped: &(dyn Fn() -> bool + Sync)) {
        loop {
            let index = {
                let state = self.state.lock().unwrap();
                let mut state = self
                    .changed
                    .wait_while(state, |state| {
                        !state.closed && state.next < self.count && state.next > state.wanted + self.ahead
                    })
                    .unwrap();
                if state.closed || state.next >= self.count || stopped() {
                    return;
                }
                state.next += 1;
                state.next - 1
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(index)))
                .unwrap_or_else(|_| Err("處理照片時發生未預期的錯誤".into()));
            self.state.lock().unwrap().ready.insert(index, result);
            self.changed.notify_all();
        }
    }

    fn get(&self, index: usize, stopped: &(dyn Fn() -> bool + Sync)) -> Result<Frame, String> {
        let mut state = self.state.lock().unwrap();
        if index > state.wanted {
            state.wanted = index;
            state.ready.retain(|&known, _| known + 1 >= index);
            self.changed.notify_all();
        }
        loop {
            if let Some(result) = state.ready.get(&index) {
                return result.clone();
            }
            if state.closed || stopped() {
                return Err(crate::CANCELLED.into());
            }
            state = self
                .changed
                .wait_timeout(state, std::time::Duration::from_millis(100))
                .unwrap()
                .0;
        }
    }

    fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.changed.notify_all();
    }
}
