//! 專案的聲音：在背景解開用到的音源、找出拍點，再混成一條交給播放器。

use super::App;
use crate::{
    model::{Document, Song},
    tasks::{self, part_of, Decoded},
};
use mirrorbeat::{
    mix::{Mix, Part},
    peaks::Peaks,
    project::Pulse,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// 同時解開幾份音源。
const AT_ONCE: usize = 3;

enum Source {
    Working(Arc<AtomicBool>, (f64, f64)),
    Ready(Decoded, (f64, f64)),
    /// 解不開；專案不再用到它之前都不重試。
    Failed,
}

#[derive(Default)]
pub(super) struct Studio {
    sources: HashMap<PathBuf, Source>,
    /// 正在找拍點的音源。
    analysing: HashSet<PathBuf>,
    /// 使用者改了指定的 BPM，等分析好才換上去。
    tempos: HashMap<PathBuf, f64>,
    /// 播放器裡的聲音是照哪一份內容混的；None 是要重混。
    mixed: Option<Document>,
}

/// 這份作品要解開哪些音源：用到的範圍與整份的長度。
fn needed(document: &Document) -> HashMap<PathBuf, ((f64, f64), f64)> {
    let mut needed: HashMap<PathBuf, ((f64, f64), f64)> = HashMap::new();
    let mut add = |path: &PathBuf, range: (f64, f64), length: f64| {
        let ((start, end), _) = needed.entry(path.clone()).or_insert((range, length));
        (*start, *end) = (start.min(range.0), end.max(range.1));
    };
    for Song { sound, .. } in &document.songs {
        add(&sound.path, sound.range, sound.length.unwrap_or(sound.range.1));
    }
    let shots = document.items.iter().map(|item| (&item.media, item.shot.footage));
    for (media, footage) in shots.chain(document.covers.iter().map(|cover| (&cover.media, cover.layer.footage))) {
        let audible = media.video.as_ref().is_some_and(|video| video.sound);
        if let Some(footage) = footage.filter(|footage| audible && footage.loudness() > 0.0) {
            add(&media.path, (footage.start, footage.length), footage.length);
        }
    }
    needed
}

impl Studio {
    /// 畫波形用的資料；還在解開就是 None。
    pub fn peaks(&self, path: &Path) -> Option<&Peaks> {
        match self.sources.get(path)? {
            Source::Ready(decoded, _) => Some(&decoded.peaks),
            _ => None,
        }
    }

    pub fn is_analysing(&self, path: &Path) -> bool {
        self.analysing.contains(path)
    }

    /// 使用者剛改、還在等分析的 BPM。
    pub fn tempo(&self, path: &Path) -> Option<f64> {
        self.tempos.get(path).copied()
    }

    /// 還有音源在解開或分析。
    #[cfg(test)]
    pub fn is_working(&self) -> bool {
        !self.analysing.is_empty() || self.sources.values().any(|source| matches!(source, Source::Working(..)))
    }

    /// 檔案換了位置，解好的聲音照用；還在解的就重來。
    pub fn moved(&mut self, from: &Path, to: &Path) {
        match self.sources.remove(from) {
            Some(source @ Source::Ready(..)) => _ = self.sources.insert(to.to_owned(), source),
            Some(Source::Working(cancel, _)) => cancel.store(true, Ordering::Relaxed), // 不然會一直占著舊檔案。
            _ => {}
        }
    }

    /// 停下所有背景工作，下次用到再重新解開。
    pub fn clear(&mut self) {
        for source in self.sources.values() {
            if let Source::Working(cancel, _) = source {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        *self = Self::default();
    }
}

impl App {
    /// 內容變了就補解缺少的音源並重新混音。每一格都會呼叫。
    pub(super) fn sync_sound(&mut self) {
        if self.studio.mixed.as_ref() == Some(&self.document) {
            return;
        }
        if let Some(program) = self.ffmpeg.clone() {
            self.decode_missing(&program);
            self.analyse_missing(&program);
        }
        let length = self.length();
        let fade = if self.document.setup.fade_on { self.document.setup.fade } else { (0.0, 0.0) };
        let spans = &self.plan().score.spans.clone();
        let parts = self.document.to_project().parts(spans, length);
        let ready = parts.into_iter().filter_map(|part| match self.studio.sources.get(&part.path) {
            Some(Source::Ready(decoded, _)) => Some(Part {
                wave: decoded.wave.clone(),
                from: part.from,
                at: part.at,
                length: part.length,
                volume: part.volume,
                fade: part.fade,
                music: part.music,
            }),
            _ => None,
        });
        self.player.set((length > 0.0).then(|| Mix::new(ready.collect(), length, fade)));
        self.studio.mixed = Some(self.document.clone());
    }

    fn decode_missing(&mut self, program: &Path) {
        let needed = needed(&self.document);
        let sources = &mut self.studio.sources;
        sources.retain(|path, source| {
            let kept = needed.contains_key(path);
            if let (false, Source::Working(cancel, _)) = (kept, source) {
                cancel.store(true, Ordering::Relaxed);
            }
            kept
        });
        let mut working = sources.values().filter(|source| matches!(source, Source::Working(..))).count();
        for (path, (range, length)) in needed {
            let enough = match sources.get(&path) {
                Some(Source::Working(_, part) | Source::Ready(_, part)) => {
                    part.0 <= range.0 + 0.1 && range.1 <= part.1 + 0.1
                }
                Some(Source::Failed) => true,
                None => false,
            };
            if enough || working >= AT_ONCE {
                continue; // 解好一份就會再看一次。
            }
            let (cancel, part) = (Arc::new(AtomicBool::new(false)), part_of(length, range));
            let old = sources.insert(path.clone(), Source::Working(cancel.clone(), part));
            if let Some(Source::Working(cancel, _)) = old {
                cancel.store(true, Ordering::Relaxed);
            }
            tasks::decode_wave(self.outbox.clone(), program.to_owned(), path, part, cancel);
            working += 1;
        }
    }

    pub(super) fn use_wave(&mut self, path: PathBuf, cancel: &Arc<AtomicBool>, decoded: Result<Decoded, String>) {
        let Some(source) = self.studio.sources.get_mut(&path) else {
            return; // 解開的時候已經不用了。
        };
        let part = match source {
            Source::Working(wanted, part) if Arc::ptr_eq(wanted, cancel) => *part,
            _ => return,
        };
        self.studio.mixed = None;
        match decoded {
            Ok(decoded) => *source = Source::Ready(decoded, part),
            Err(error) => {
                *source = Source::Failed;
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.say(format!("{name} 不能播放：{error}"));
            }
        }
    }

    // ------------------------------------------------------------ 拍點

    /// 還沒分析，或拉長到沒分析過的地方，就在背景補上。
    fn analyse_missing(&mut self, program: &Path) {
        for Song { sound, .. } in &self.document.songs {
            let known = match &sound.pulse {
                Some(pulse) => pulse.is_known(sound.range),
                None => !sound.leads,
            };
            if !known && self.studio.analysing.insert(sound.path.clone()) {
                let library = self.shelf.library.clone();
                tasks::analyse(self.outbox.clone(), program.to_owned(), library, sound, sound.bpm_hint);
            }
        }
    }

    /// 用指定的 BPM 重新分析；0 是自動。
    pub(super) fn set_tempo(&mut self, song: u64, bpm_hint: f64) {
        let Some(sound) = self.document.song(song).map(|song| song.sound.clone()) else {
            return;
        };
        if let Some(program) = self.need_ffmpeg() {
            self.studio.tempos.insert(sound.path.clone(), bpm_hint);
            self.studio.analysing.insert(sound.path.clone());
            tasks::analyse(self.outbox.clone(), program, self.shelf.library.clone(), &sound, bpm_hint);
        }
    }

    pub(super) fn use_pulse(&mut self, path: &Path, bpm_hint: f64, pulse: Result<Pulse, String>) {
        let asked = self.studio.tempos.get(path).copied();
        if asked.is_some_and(|asked| asked != bpm_hint) {
            return; // 使用者又改了一次，等後面那次的結果。
        }
        self.studio.analysing.remove(path);
        self.studio.tempos.remove(path);
        self.studio.mixed = None;
        let (pulse, text) = match pulse {
            Ok(pulse) => {
                let text = format!("拍點分析完成：{:.1} BPM，{} 個拍點", pulse.bpm, pulse.beats.len());
                (Some(pulse), text)
            }
            Err(error) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                (None, format!("{name} 找不到拍點，照片不會跟著它換：{error}"))
            }
        };
        self.say(text);
        let update = |document: &mut Document, hint: Option<f64>| {
            let before = document.bpm();
            for song in document.songs.iter_mut().filter(|song| song.sound.path == path) {
                let sound = &mut song.sound;
                if hint.is_none_or(|hint| hint == sound.bpm_hint) {
                    match (&pulse, &mut sound.pulse) {
                        (Some(pulse), old) => (*old, sound.bpm_hint) = (Some(pulse.clone()), bpm_hint),
                        (None, None) => sound.leads = false,
                        // 拉長的部分分析不出來，就照原本的速度補，不再重試。
                        (None, Some(old)) => old.covers = (old.covers.0.min(sound.range.0), old.covers.1.max(sound.range.1)),
                    }
                }
            }
            if document.bpm() != before {
                document.sync_step();
            }
        };
        if asked.is_some() {
            return update(&mut self.document, None); // 改 BPM 是一步編輯，可以復原。
        }
        // 補上拍點不是編輯：不能多出一步復原，也不能變成還沒存檔。
        self.each_document(|document| update(document, Some(bpm_hint)));
    }

    /// 更新目前內容、復原紀錄、上次存檔與正在拖曳的內容。只用在不算編輯的事。
    pub(super) fn each_document(&mut self, change: impl Fn(&mut Document)) {
        let current = std::iter::once(&mut self.document);
        let others = self.history.documents_mut().chain(self.storage.documents_mut());
        current.chain(others).chain(self.timeline.documents_mut()).for_each(change);
    }
}
