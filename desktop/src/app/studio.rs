//! 專案的聲音：在背景解開用到的音源、找出拍點，再混成一條交給播放器。

use super::App;
use crate::{
    model::{Document, Song},
    tasks::{self, part_of, Decoded},
};
use mirrorbeat::{
    beats,
    mix::{Mix, Part},
    peaks::Peaks,
    project::{Pulse, Sound},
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

/// 這一段的拍點都分析過了，或是用不到。
fn is_analysed(sound: &Sound) -> bool {
    sound.pulse.as_ref().map_or(!sound.leads, |pulse| pulse.is_known(sound.range))
}

/// 一次分析的結果。
struct Found<'a> {
    path: &'a Path,
    /// 要求分析的那一段。
    range: (f64, f64),
    bpm_hint: f64,
    /// None 是找不到拍點。
    pulse: Option<Pulse>,
}

impl Found<'_> {
    /// 換上新的拍點。asked 是使用者指定了 BPM；否則只補指定的 BPM 相同的那幾段。
    fn apply(&self, document: &mut Document, asked: bool) {
        // 舊專案只是換了分析方法，固定節奏的長度是使用者看過的，不能一打開就變。
        let outdated = |song: &Song| song.sound.pulse.as_ref().is_some_and(|pulse| !pulse.is_current());
        let renewed = document.songs.iter().any(|song| song.sound.path == self.path && outdated(song));
        let kept = !asked && renewed && document.setup.uniform;
        // 自己輸入過每張秒數的，不能因為拍點更準了就被改掉。
        let synced = document.beat_step().is_none_or(|step| (step - document.setup.step).abs() < 0.0005);
        let before = document.bpm();
        for song in document.songs.iter_mut().filter(|song| song.sound.path == self.path) {
            let sound = &mut song.sound;
            if !asked && self.bpm_hint != sound.bpm_hint {
                continue;
            }
            let here = self.range.0 <= sound.range.0 + 0.1 && sound.range.1 <= self.range.1 + 0.1;
            match (&self.pulse, &mut sound.pulse) {
                // 很長的音樂一次只分析一部分。同一首的兩段離得很遠時，別段的結果不能蓋掉這一段已經分析好的，
                // 否則兩段會輪流變成沒分析過，背景永遠停不下來。
                (Some(pulse), Some(old)) if !asked && old.is_known(sound.range) && !pulse.is_known(sound.range) => {}
                // 用不到拍點的也不必塞別段的，不然又要為它分析一次。
                (Some(pulse), None) if !sound.leads && !pulse.is_known(sound.range) => sound.bpm_hint = self.bpm_hint,
                (Some(pulse), old) => (*old, sound.bpm_hint) = (Some(pulse.clone()), self.bpm_hint),
                (None, _) if !here => {} // 只有要求的那一段確定分析不出來。
                (None, None) => sound.leads = false,
                // 拉長的部分分析不出來，就照原本的速度補，不再重試。
                // 用舊方法找到、現在卻分析不出來的也一樣。
                (None, Some(old)) => {
                    old.covers = (old.covers.0.min(sound.range.0), old.covers.1.max(sound.range.1));
                    old.version = beats::VERSION;
                }
            }
        }
        if synced && !kept && document.bpm() != before {
            document.sync_step();
        }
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
            if !is_analysed(sound) && self.studio.analysing.insert(sound.path.clone()) {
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

    /// 這首歌指定的 BPM，連同正在調整、還沒分析好的；0 是自動。
    pub(super) fn wanted_tempo(&self, song: &Song) -> f64 {
        let typed = self.tempo.filter(|(id, _)| *id == song.id).map(|(_, hint)| hint);
        typed.or_else(|| self.studio.tempo(&song.sound.path)).unwrap_or(song.sound.bpm_hint)
    }

    /// range 是要求分析的那一段。
    pub(super) fn use_pulse(&mut self, path: &Path, range: (f64, f64), bpm_hint: f64, pulse: Result<Pulse, String>) {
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
                (None, format!("{name} 找不到拍點，畫面不會跟著它換：{error}"))
            }
        };
        self.say(text);
        let found = Found { path, range, bpm_hint, pulse };
        if asked.is_some() {
            return found.apply(&mut self.document, true); // 改 BPM 是一步編輯，可以復原。
        }
        // 補上拍點不是編輯：不能多出一步復原，也不能變成還沒存檔。
        self.each_document(|document| found.apply(document, false));
    }

    /// 更新目前內容、復原紀錄、上次存檔與正在拖曳的內容。只用在不算編輯的事。
    pub(super) fn each_document(&mut self, change: impl Fn(&mut Document)) {
        let current = std::iter::once(&mut self.document);
        let others = self.history.documents_mut().chain(self.storage.documents_mut());
        current.chain(others).chain(self.timeline.documents_mut()).for_each(change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = 3600.0;

    /// 一小時的合輯，用了其中好幾段。
    fn pieces(ranges: &[(f64, f64)]) -> Document {
        let mut at = 0.0;
        let song = |&range: &(f64, f64)| {
            let sound = Sound { at, length: Some(HOUR), ..Sound::new("合輯".into(), "mix.wav".into(), range) };
            at = sound.end();
            Song::new(sound, None)
        };
        Document { songs: ranges.iter().map(song).collect(), ..Document::default() }
    }

    fn found(range: (f64, f64), bpm_hint: f64) -> Found<'static> {
        let covers = part_of(HOUR, range);
        let beats: Vec<f64> = (0..).map(|beat| covers.0 + f64::from(beat) * 0.5).take_while(|&beat| beat < covers.1).collect();
        Found { path: Path::new("mix.wav"), range, bpm_hint, pulse: Some(Pulse { bpm: 120.0, beats: beats.into(), covers, version: beats::VERSION }) }
    }

    /// 和背景一樣，一直分析到每一段都有拍點。回傳分析了幾次。
    fn finish(document: &mut Document) -> usize {
        for times in 0..20 {
            let Some(sound) = document.songs.iter().map(|song| &song.sound).find(|sound| !is_analysed(sound)) else {
                return times;
            };
            found(sound.range, sound.bpm_hint).apply(document, false);
        }
        panic!("分析停不下來");
    }

    #[test]
    fn distant_pieces_of_a_long_song_are_analysed_only_once() {
        let mut document = pieces(&[(60.0, 90.0), (3000.0, 3030.0), (1500.0, 1510.0)]);
        assert_eq!(finish(&mut document), 3);
        for Song { sound, .. } in &document.songs {
            let pulse = sound.pulse.as_ref().unwrap();
            assert!(pulse.is_known(sound.range) && sound.beats().len() > 10, "{:?}", pulse.covers);
        }
        // 指定 BPM 時每一段都換，再各補一次。
        found((60.0, 90.0), 90.0).apply(&mut document, true);
        assert!(document.songs.iter().all(|song| song.sound.bpm_hint == 90.0));
        assert_eq!(finish(&mut document), 2);
    }

    #[test]
    fn only_the_piece_without_beats_gives_up() {
        let mut document = pieces(&[(60.0, 90.0), (3000.0, 3030.0)]);
        Found { pulse: None, ..found((60.0, 90.0), 0.0) }.apply(&mut document, false);
        assert!(!document.songs[0].sound.leads && document.songs[1].sound.leads);
        assert_eq!(finish(&mut document), 1);
        // 拉長的部分找不到拍點：沿用原本的速度，不再重試。
        document.songs[1].sound.range.1 = 3400.0;
        Found { pulse: None, ..found((3000.0, 3400.0), 0.0) }.apply(&mut document, false);
        assert!(document.songs[1].sound.leads && finish(&mut document) == 0);
    }

    /// 換成用舊方法分析的拍點，就像剛打開舊專案。
    fn outdated(document: &mut Document) {
        for song in &mut document.songs {
            song.sound.pulse.as_mut().unwrap().version = 1;
        }
    }

    #[test]
    fn beats_found_by_an_older_method_are_renewed_once() {
        let mut document = pieces(&[(60.0, 90.0), (3000.0, 3030.0)]);
        assert_eq!(finish(&mut document), 2);
        outdated(&mut document);
        assert!(document.job(false).map(|_| ()).unwrap_err().contains("還在分析"));
        assert_eq!(finish(&mut document), 2, "離得很遠的兩段各重新分析一次");
        // 現在分析不出來的留著原本的拍點，也不再重試。
        outdated(&mut document);
        for range in [(60.0, 90.0), (3000.0, 3030.0)] {
            Found { pulse: None, ..found(range, 0.0) }.apply(&mut document, false);
        }
        assert_eq!(finish(&mut document), 0);
        assert!(document.songs.iter().all(|song| song.sound.leads && song.sound.beats().len() > 10));
    }

    #[test]
    fn renewed_beats_do_not_change_a_fixed_rhythm() {
        let renew = |uniform: bool| {
            let mut document = pieces(&[(60.0, 90.0)]);
            finish(&mut document);
            document.setup.uniform = uniform;
            outdated(&mut document);
            let mut other = found((60.0, 90.0), 0.0);
            other.pulse.as_mut().unwrap().bpm = 60.0;
            other.apply(&mut document, false);
            (document.bpm(), document.setup.step)
        };
        assert_eq!(renew(true), (Some(60.0), 1.0));
        assert_eq!(renew(false), (Some(60.0), 2.0));
    }

    #[test]
    fn new_beats_do_not_replace_typed_seconds() {
        let mut document = pieces(&[(60.0, 90.0)]);
        finish(&mut document);
        assert_eq!(document.setup.step, 1.0, "還沒改過就照音樂的速度");
        document.setup.step = 0.8;
        let mut faster = found((60.0, 90.0), 0.0);
        faster.pulse.as_mut().unwrap().bpm = 121.0;
        faster.apply(&mut document, false);
        assert_eq!((document.bpm(), document.setup.step), (Some(121.0), 0.8));
    }

    #[test]
    fn the_transport_shows_the_song_at_the_playhead() {
        let mut document = pieces(&[(0.0, 10.0), (100.0, 110.0), (200.0, 210.0)]);
        document.songs[1].sound.at = 8.0; // 和第一首重疊，8 到 18 秒。
        document.songs[2].sound.at = 25.0;
        let ids: Vec<u64> = document.songs.iter().map(|song| song.id).collect();
        let at = |document: &Document, time: f64| document.song_at(time).map(|song| song.id);
        for (time, place) in [(0.0, 0), (9.0, 0), (10.0, 1), (20.0, 1), (25.0, 2), (99.0, 2)] {
            assert_eq!(at(&document, time), Some(ids[place]), "第 {time} 秒");
        }
        document.songs[1].sound.leads = false; // 音效不算。
        assert_eq!(at(&document, 12.0), Some(ids[0]));
        assert!(at(&Document::default(), 0.0).is_none());
    }
}
