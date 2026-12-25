//! 在背景算畫面。介面只登記想看的畫面，算好了再來拿，視窗不會因此停住。

use eframe::egui;
use mirrorbeat::{
    alignment::{placement, render, whole, Circle, Fill, Placement, Sampling, Size},
    photo::{open_photo, Photo},
};
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
};

const KEEP_PHOTOS: usize = 8;
const KEEP_FRAMES: usize = 48;

#[derive(Clone, PartialEq)]
pub enum View {
    /// 縮到指定大小的原圖。
    Source,
    /// 對齊後的成品畫格；目標圓是輸出像素。沒有主體圓就是整張放進畫面。
    Output {
        subject: Option<Circle>,
        target: Circle,
        canvas: Size,
        fill: Fill,
    },
}

impl View {
    /// 畫成 to 大小。source 的大小是 from，主體圓則是以 full（原圖）的像素記錄。
    pub fn draw(&self, source: &[u8], from: Size, full: Size, to: Size) -> Result<Vec<u8>, String> {
        let zoom = |circle: Circle, scale: f64| Circle {
            x: circle.x * scale,
            y: circle.y * scale,
            radius: circle.radius * scale,
        };
        let (geometry, fill) = match self {
            Self::Source => {
                let sampling = if from == to { Sampling::Original } else { Sampling::Area };
                (Placement { size: to, x: 0, y: 0, sampling }, Fill::Black)
            }
            Self::Output { subject: None, fill, .. } => (whole(from, to)?, *fill),
            Self::Output { subject: Some(subject), target, canvas, fill } => {
                let subject = zoom(*subject, f64::from(from.width) / f64::from(full.width));
                let target = zoom(*target, f64::from(to.width) / f64::from(canvas.width));
                (placement(from, to, subject, Some(target))?, *fill)
            }
        };
        Ok(render(source, from, to, &geometry, fill)?)
    }
}

#[derive(Clone, PartialEq)]
pub struct Want {
    pub path: Arc<PathBuf>,
    pub view: View,
    pub size: Size,
}

pub type Picture = Result<Arc<Vec<u8>>, String>;

type Loading = Arc<Mutex<Option<Result<Arc<Photo>, String>>>>;

#[derive(Default)]
struct State {
    wanted: Vec<Want>,
    working: Vec<Want>,
    ready: Vec<(Want, Picture)>,
    photos: Vec<(Arc<PathBuf>, Loading)>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    context: egui::Context,
}

pub struct Frames(Arc<Shared>);

impl Frames {
    pub fn new(context: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            context,
        });
        let workers = thread::available_parallelism().map_or(2, |count| count.get() / 2).clamp(2, 4);
        for _ in 0..workers {
            let shared = shared.clone();
            thread::spawn(move || loop {
                shared.work();
            });
        }
        Self(shared)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// 登記目前想要的畫面，依重要性排列；沒登記的舊工作不再排入。
    pub fn want(&self, wanted: Vec<Want>) {
        let mut state = self.lock();
        if state.wanted != wanted {
            state.wanted = wanted;
            self.0.changed.notify_all();
        }
    }

    pub fn get(&self, want: &Want) -> Option<Picture> {
        let state = self.lock();
        let found = state.ready.iter().rev().find(|(known, _)| known == want)?;
        Some(found.1.clone())
    }

    /// 同一張照片最近算好的成品畫格。拖曳中用它跟上滑鼠。
    pub fn latest(&self, path: &Arc<PathBuf>) -> Option<(Want, Arc<Vec<u8>>)> {
        let state = self.lock();
        state.ready.iter().rev().find_map(|(want, picture)| {
            let same = want.path == *path && matches!(want.view, View::Output { .. });
            Some((want.clone(), picture.clone().ok().filter(|_| same)?))
        })
    }
}

impl Shared {
    fn work(&self) {
        let (want, photo) = {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            loop {
                let next = state.wanted.iter().find(|want| {
                    !state.working.contains(want) && !state.ready.iter().any(|(known, _)| known == *want)
                });
                if let Some(want) = next.cloned() {
                    state.working.push(want.clone());
                    let photo = state.photo(&want.path);
                    break (want, photo);
                }
                state = self.changed.wait(state).unwrap_or_else(|error| error.into_inner());
            }
        };
        let picture = std::panic::catch_unwind(|| draw(&want, &photo))
            .unwrap_or_else(|_| Err("處理照片時發生未預期的錯誤".into()));
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.working.retain(|known| *known != want);
        state.ready.push((want, picture));
        while state.ready.len() > KEEP_FRAMES {
            let State { ready, wanted, .. } = &mut *state;
            let oldest = ready.iter().position(|(known, _)| !wanted.contains(known)).unwrap_or(0);
            drop(ready.remove(oldest));
        }
        self.context.request_repaint();
    }
}

impl State {
    fn photo(&mut self, path: &Arc<PathBuf>) -> Loading {
        if let Some(index) = self.photos.iter().position(|(known, _)| known == path) {
            let entry = self.photos.remove(index);
            self.photos.push(entry);
        } else {
            if self.photos.len() >= KEEP_PHOTOS {
                self.photos.remove(0);
            }
            self.photos.push((path.clone(), Loading::default()));
        }
        self.photos[self.photos.len() - 1].1.clone()
    }
}

fn draw(want: &Want, photo: &Loading) -> Picture {
    let photo = photo
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get_or_insert_with(|| open_photo(&want.path).map(Arc::new))
        .clone()?;
    Ok(Arc::new(want.view.draw(&photo.bgr, photo.size, photo.size, want.size)?))
}

pub fn image(bgr: &[u8], size: Size) -> egui::ColorImage {
    let pixels = bgr
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[blue, green, red]| egui::Color32::from_rgb(red, green, blue))
        .collect();
    egui::ColorImage::new([size.width as usize, size.height as usize], pixels)
}
