//! 一份編輯中的作品與它的復原紀錄。這裡只有資料與計算，不碰畫面。

use mirrorbeat::{
    alignment::{Circle, Size},
    audio::Analysis,
    detect::Found,
    overlay,
    photo::TimeSource,
    planner::{self, Plan, Schedule},
    project::{self, Audio, Project, Setup},
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// 偵測信心低於這個值就提醒檢查。
const CONFIDENT: f64 = 0.5;

pub struct Photo {
    pub path: Arc<PathBuf>,
    pub name: String,
    pub size: Size,
    pub taken: Option<(chrono::NaiveDateTime, TimeSource)>,
    pub thumbnail: eframe::egui::TextureHandle,
}

#[derive(Clone)]
pub struct Item {
    pub photo: Arc<Photo>,
    pub found: Option<Found>,
    /// 停留拍數；0 是跟著「每張幾拍」。
    pub hold: u32,
    pub skip: bool,
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.photo, &other.photo)
            && self.found == other.found
            && self.hold == other.hold
            && self.skip == other.skip
    }
}

impl Item {
    /// 有主體圓，而且信心夠高或已經有人確認過。
    pub fn is_sure(&self) -> bool {
        self.found.is_some_and(|found| found.confidence >= CONFIDENT)
    }

    pub fn needs_review(&self) -> bool {
        !self.skip && !self.is_sure()
    }
}

#[derive(Clone, PartialEq)]
pub struct Music {
    pub title: String,
    pub source: PathBuf,
    pub range: (f64, f64),
    /// 擷取好的片段，分析、播放與輸出都用它。
    pub clip: Arc<PathBuf>,
    pub bpm: f64,
    pub beats: Arc<Vec<f64>>,
    pub duration: f64,
}

#[derive(Clone, Default, PartialEq)]
pub struct Document {
    pub items: Vec<Item>,
    pub music: Option<Music>,
    /// 指定的 BPM；0 是自動。
    pub bpm_hint: f64,
    /// 照片和音樂以外的全部設定。
    pub setup: Setup,
}

/// 音樂夠不夠放完所有照片。
pub struct Need {
    pub photos: usize,
    pub seconds: f64,
    pub fits: usize,
}

impl Music {
    /// 由專案檔還原。舊專案可能沒有完整的音源，那就只能在片段裡面重新選取。
    pub fn from_project(audio: Audio) -> Self {
        let analysis = audio.analysis.unwrap_or(Analysis {
            bpm: 120.0,
            duration: 0.0,
            beats: Vec::new(),
        });
        let whole = (0.0, analysis.duration);
        let range = audio.source.as_ref().and(audio.range).unwrap_or(whole);
        Self {
            title: audio.title,
            source: audio.source.unwrap_or_else(|| audio.path.clone()),
            range,
            clip: Arc::new(audio.path),
            bpm: analysis.bpm,
            beats: Arc::new(analysis.beats),
            duration: analysis.duration,
        }
    }
}

impl Document {
    pub fn to_project(&self) -> Project {
        let photos = self.items.iter().map(|item| project::Photo {
            path: item.photo.path.to_path_buf(),
            name: item.photo.name.clone(),
            found: item.found,
            hold: item.hold,
            skip: item.skip,
        });
        Project {
            setup: self.setup.clone(),
            photos: photos.collect(),
            audio: self.music.as_ref().map(|music| Audio {
                path: music.clip.to_path_buf(),
                source: Some(music.source.clone()).filter(|source| source != &*music.clip),
                title: music.title.clone(),
                range: Some(music.range),
                bpm_hint: self.bpm_hint,
                analysis: (!music.beats.is_empty()).then(|| Analysis {
                    bpm: music.bpm,
                    duration: music.duration,
                    beats: music.beats.to_vec(),
                }),
            }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.music.is_none()
    }

    /// 這份作品用到的所有檔案。
    fn files(&self) -> impl Iterator<Item = &PathBuf> {
        let sounds = self.music.iter().flat_map(|music| [&*music.clip, &music.source]);
        self.items.iter().map(|item| &*item.photo.path).chain(sounds)
    }

    /// 主體半徑通常佔照片短邊的多少，點選定位時拿來當參考。
    pub fn usual_radius(&self) -> Option<f64> {
        let mut shares: Vec<f64> = self
            .items
            .iter()
            .filter_map(|item| {
                let Size { width, height } = item.photo.size;
                Some(item.found?.circle.radius / f64::from(width.min(height)))
            })
            .collect();
        shares.sort_by(f64::total_cmp);
        shares.get(shares.len() / 2).copied()
    }

    pub fn active(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| !item.skip)
    }

    fn short(&self) -> f64 {
        f64::from(self.setup.canvas.width.min(self.setup.canvas.height))
    }

    pub fn target_pixels(&self) -> Circle {
        Circle {
            x: self.setup.target.x * f64::from(self.setup.canvas.width),
            y: self.setup.target.y * f64::from(self.setup.canvas.height),
            radius: self.setup.target.radius * self.short(),
        }
    }

    pub fn set_target_pixels(&mut self, target: Circle) {
        self.setup.target = Circle {
            x: target.x / f64::from(self.setup.canvas.width),
            y: target.y / f64::from(self.setup.canvas.height),
            radius: target.radius / self.short(),
        };
    }

    /// 疊在畫面上的拍攝日期。只用相機寫進 EXIF 的時間，檔案時間多半不準。
    pub fn date_text(&self, item: &Item) -> String {
        match item.photo.taken {
            Some((time, TimeSource::Taken)) if self.setup.texts.date.on => {
                overlay::format_time(&self.setup.texts.date_format, time)
            }
            _ => String::new(),
        }
    }

    pub fn plan(&self) -> Result<Plan, String> {
        let music = self.music.as_ref().ok_or("請先匯入音樂")?;
        let holds: Vec<u32> = self.active().map(|item| item.hold).collect();
        let schedule = Schedule {
            duration: music.duration,
            photos: holds.len(),
            beats_per_photo: self.setup.beats_per_photo,
            holds: &holds,
            fill_audio: self.setup.fill_audio,
        };
        if self.setup.uniform {
            planner::uniform(&schedule, None, Some(self.setup.step), 0.0)
        } else {
            planner::align_to_beats(&schedule, &music.beats, self.setup.offset as isize, self.setup.fit)
        }
        .map_err(str::to_owned)
    }

    /// 節拍效果要踩的拍點。固定節奏時從切點推，才會和換照片的時刻一致。
    pub fn effect_beats(&self, total: f64) -> Vec<f64> {
        match &self.music {
            Some(music) if !self.setup.uniform => music.beats.to_vec(),
            _ => {
                let step = self.setup.step / f64::from(self.setup.beats_per_photo.max(1));
                (0..=(total / step) as u32).map(|index| f64::from(index) * step).collect()
            }
        }
    }

    /// 每張照片放完的時刻。拍點對齊要先有音樂才知道一拍多長，沒有就是空的。
    pub fn photo_ends(&self) -> Vec<f64> {
        let base = f64::from(self.setup.beats_per_photo.max(1));
        let beat = match &self.music {
            _ if self.setup.uniform => self.setup.step / base,
            Some(music) => 60.0 / music.bpm,
            None => return Vec::new(),
        };
        let mut end = 0.0;
        let next = |item: &Item| {
            end += beat * if item.hold == 0 { base } else { f64::from(item.hold) };
            end
        };
        self.active().map(next).collect()
    }

    pub fn need(&self) -> Option<Need> {
        let duration = self.music.as_ref()?.duration;
        let ends = self.photo_ends();
        let photos = ends.len();
        Some(Need {
            photos,
            seconds: *ends.last()?,
            fits: if !self.setup.uniform && self.setup.fit {
                photos // 鋪滿整首時一定每張都用得到。
            } else {
                ends.partition_point(|&end| end <= duration + 1e-6)
            },
        })
    }

    /// 每張已定位照片的縮放倍率；1.0 是原始像素。
    pub fn scales(&self) -> impl Iterator<Item = f64> + '_ {
        let radius = self.target_pixels().radius;
        self.active()
            .filter_map(|item| item.found)
            .map(move |found| radius / found.circle.radius)
    }

    /// 維持構圖，讓主體最大的那張剛好 100% 的畫布；沒有任何一張會被縮小。
    pub fn native_canvas(&self) -> Option<Size> {
        let largest = self
            .active()
            .filter_map(|item| item.found)
            .map(|found| found.circle.radius)
            .fold(0.0, f64::max);
        let scale = largest / self.target_pixels().radius;
        let side = |length: u32| (f64::from(length) * scale / 2.0).ceil() as u32 * 2;
        (largest > 0.0).then(|| Size {
            width: side(self.setup.canvas.width),
            height: side(self.setup.canvas.height),
        })
    }

    /// 由 BPM 與每張幾拍推出固定節奏的每張秒數。
    pub fn sync_step(&mut self) {
        if let Some(music) = &self.music {
            let step = 60.0 / music.bpm * f64::from(self.setup.beats_per_photo);
            self.setup.step = ((step * 1000.0).round() / 1000.0).clamp(0.05, 10.0);
        }
    }

    pub fn sort_by_time(&mut self) {
        self.items.sort_by_cached_key(|item| {
            let time = item.photo.taken.map_or(chrono::NaiveDateTime::MAX, |(time, _)| time);
            (time, item.photo.name.to_lowercase())
        });
    }
}

/// 復原紀錄。停手一段時間後的樣子才算一步，所以一次拖曳就是一步。
pub struct History {
    undo: Vec<Document>,
    redo: Vec<Document>,
    settled: Document,
    seen: Document,
    since: Instant,
}

impl History {
    pub fn new(document: &Document) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            settled: document.clone(),
            seen: document.clone(),
            since: Instant::now(),
        }
    }

    /// 每次畫面更新時呼叫。holding 是滑鼠還按著或背景工作還沒結束。
    pub fn observe(&mut self, document: &Document, holding: bool) {
        if *document != self.seen {
            self.seen = document.clone();
            self.since = Instant::now();
        } else if !holding && self.since.elapsed() > Duration::from_millis(300) {
            self.commit(document);
        }
    }

    /// 復原與重做還用得到的檔案。
    pub fn files(&self) -> HashSet<PathBuf> {
        let states = self.undo.iter().chain(&self.redo).chain([&self.settled]);
        states.flat_map(Document::files).cloned().collect()
    }

    pub fn is_pending(&self) -> bool {
        self.seen != self.settled
    }

    pub fn commit(&mut self, document: &Document) {
        if *document != self.settled {
            self.undo.push(std::mem::replace(&mut self.settled, document.clone()));
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.seen = document.clone();
        }
    }

    pub fn undo_name(&self) -> Option<&'static str> {
        self.undo.last().map(|before| describe(before, &self.settled))
    }

    pub fn redo_name(&self) -> Option<&'static str> {
        self.redo.last().map(|after| describe(&self.settled, after))
    }

    pub fn undo(&mut self, document: &mut Document) -> Option<&'static str> {
        self.commit(document);
        let name = self.undo_name()?;
        let before = self.undo.pop()?;
        self.redo.push(std::mem::replace(&mut self.settled, before));
        self.apply(document);
        Some(name)
    }

    pub fn redo(&mut self, document: &mut Document) -> Option<&'static str> {
        self.commit(document);
        let name = self.redo_name()?;
        let after = self.redo.pop()?;
        self.undo.push(std::mem::replace(&mut self.settled, after));
        self.apply(document);
        Some(name)
    }

    fn apply(&mut self, document: &mut Document) {
        *document = self.settled.clone();
        self.seen = self.settled.clone();
    }
}

/// 兩個狀態之間做了什麼，給按鈕提示與狀態列用。
fn describe(before: &Document, after: &Document) -> &'static str {
    let same_photos = |a: &Item, b: &Item| Arc::ptr_eq(&a.photo, &b.photo);
    let pairs = || before.items.iter().zip(&after.items);
    if before.items.len() != after.items.len() {
        if after.items.len() > before.items.len() {
            "加入照片"
        } else {
            "移除照片"
        }
    } else if !pairs().all(|(a, b)| same_photos(a, b)) {
        "調整照片順序"
    } else if pairs().any(|(a, b)| a.found != b.found) {
        "主體定位"
    } else if before.items != after.items {
        "個別照片設定"
    } else if before.music != after.music {
        "音樂"
    } else if before.setup.target != after.setup.target {
        "成品中的主體位置與大小"
    } else if before.setup.texts != after.setup.texts {
        "文字"
    } else if (before.setup.effects, before.setup.fade_on, before.setup.fade) != (after.setup.effects, after.setup.fade_on, after.setup.fade) {
        "節拍效果與音樂淡化"
    } else if (before.setup.canvas, before.setup.fill, before.setup.fps, before.setup.crf)
        != (after.setup.canvas, after.setup.fill, after.setup.fps, after.setup.crf)
    {
        "輸出設定"
    } else {
        "剪輯設定"
    }
}
