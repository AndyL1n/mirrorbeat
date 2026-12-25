//! 時間軸上影片的底片：每隔一小段取一張小圖，在背景一支接著一支解。

use crate::{frames, model::Media};
use eframe::egui::{self, TextureHandle, TextureId, TextureOptions};
use mirrorbeat::video::{self, Info};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Arc, Mutex, MutexGuard,
    },
    thread,
};

/// 小圖的高度，和最高的軌道差不多。
const HEIGHT: u32 = 64;
/// 一支影片最多幾張，再長就隔得比較開。
const MOST: usize = 200;

struct Strip {
    cancel: AtomicBool,
    /// 每張隔幾秒。
    step: f64,
    pictures: Mutex<BTreeMap<usize, TextureHandle>>,
}

impl Strip {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<usize, TextureHandle>> {
        self.pictures.lock().unwrap_or_else(|error| error.into_inner())
    }
}

struct Task {
    program: PathBuf,
    path: Arc<PathBuf>,
    info: Info,
    strip: Arc<Strip>,
}

pub struct Films {
    context: egui::Context,
    strips: HashMap<Arc<PathBuf>, Arc<Strip>>,
    queue: Option<Sender<Task>>,
}

impl Films {
    pub fn new(context: egui::Context) -> Self {
        Self { context, strips: HashMap::new(), queue: None }
    }

    /// 只留時間軸上有的影片，還沒有底片的排進去解。
    pub fn want<'a>(&mut self, program: Option<&Path>, media: impl Iterator<Item = &'a Arc<Media>>) {
        let wanted: HashMap<&Arc<PathBuf>, &Info> =
            media.filter_map(|media| Some((&media.path, media.video.as_ref()?))).collect();
        self.strips.retain(|path, strip| {
            let kept = wanted.contains_key(path);
            if !kept {
                strip.cancel.store(true, Ordering::Relaxed);
            }
            kept
        });
        let Some(program) = program else {
            return;
        };
        for (path, info) in wanted {
            if self.strips.contains_key(path) {
                continue;
            }
            let step = (info.seconds / MOST as f64).max(0.5);
            let strip = Arc::new(Strip { cancel: AtomicBool::new(false), step, pictures: Mutex::default() });
            self.strips.insert(path.clone(), strip.clone());
            let task = Task { program: program.to_owned(), path: path.clone(), info: info.clone(), strip };
            let context = &self.context;
            let _ = self.queue.get_or_insert_with(|| start(context.clone())).send(task);
        }
    }

    /// 影片第 time 秒附近的小圖；還沒有就是 None。
    pub fn get(&self, path: &Arc<PathBuf>, time: f64) -> Option<TextureId> {
        let strip = self.strips.get(path)?;
        let pictures = strip.lock();
        let index = (time.max(0.0) / strip.step) as usize;
        let (_, picture) = pictures.range(..=index).next_back().or_else(|| pictures.iter().next())?;
        Some(picture.id())
    }

    #[cfg(test)]
    pub fn count(&self, path: &Arc<PathBuf>) -> usize {
        self.strips.get(path).map_or(0, |strip| strip.lock().len())
    }
}

impl Drop for Films {
    fn drop(&mut self) {
        for strip in self.strips.values() {
            strip.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn start(context: egui::Context) -> Sender<Task> {
    let (sender, tasks) = mpsc::channel::<Task>();
    thread::spawn(move || {
        for Task { program, path, info, strip } in tasks {
            if strip.cancel.load(Ordering::Relaxed) {
                continue;
            }
            let count = ((info.seconds / strip.step).ceil() as usize).max(1);
            // 解不出來就一直用第一格的縮圖。step 由張數反推，兩邊才會一樣。
            let _ = video::strip(&program, &path, &info, count, HEIGHT, &strip.cancel, &mut |_, time, size, pixels| {
                let texture = context.load_texture("film", frames::image(&pixels, size), TextureOptions::LINEAR);
                strip.lock().insert((time / strip.step).round() as usize, texture);
                context.request_repaint();
            });
        }
    });
    sender
}
