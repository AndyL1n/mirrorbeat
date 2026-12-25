//! 音樂素材庫的介面：歌曲在上層，剪好的片段在下層，可以試聽、拖到時間軸、編輯、改名與刪除。

use super::{file_dialog, open_with_system, takes_key, timeline::Dragged, App};
use crate::{
    model::Song,
    player::Player,
    tasks::{self, Cut, Editing, Message, Outbox, Source, Stereo},
    theme,
    trim::{clock, Trim},
};
use eframe::egui::{
    self, pos2, text::CCursorRange, vec2, Align, Align2, DragAndDrop, FontId, Key, Modifiers, Order, PointerButton,
    Pos2, Rect, RichText, Role, Sense, TextWrapMode, Ui, WidgetInfo, WidgetText,
};
use mirrorbeat::{
    audio, files,
    library::{Clip, Library, Track},
    project::Sound,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

const ROW: f32 = 26.0;

/// 素材庫裡的一首歌，或它底下的一個片段。
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    track: String,
    clip: Option<String>,
}

/// 背景工作回報的動靜。
pub enum Event {
    /// 重新讀到的清單。
    Listed(Vec<Track>),
    /// 改好了。
    Changed,
    /// 只存進素材庫的很多首：加入的數量、最後一首與失敗的原因。
    Added(usize, Option<String>, Vec<String>),
    /// 一起匯入的很多首，要接著放上時間軸；以及讀不出來的原因。
    Imported(Vec<Sound>, Vec<String>),
    /// 一段存好了，專案的音樂不變。
    Stored(String, Clip),
    /// 時間軸上的這些音樂收進來了。
    Kept(Vec<Kept>),
    /// 要刪除的歌裡專案還在用的原始音源，已經另外複製一份：原本的位置 → 新的位置。
    Moved(HashMap<PathBuf, PathBuf>),
    /// 時間軸上這些不在素材庫裡的檔案，各是哪一首歌的副本。
    Matched(Vec<(PathBuf, Option<String>)>),
    /// 音樂可以用，但沒有存進素材庫。
    NotStored(String),
    /// 試聽的聲音，以取消旗標辨認是哪一次。
    Sound(Arc<AtomicBool>, Result<Stereo, String>),
}

/// 時間軸上的一段音樂，在素材庫裡對應哪一首的哪個片段。
pub struct Kept {
    song: u64,
    range: (f64, f64),
    place: (String, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Add,
    Listen,
    Replace,
    NewClip,
    EditClip,
    Rename,
    Remove,
    OpenFolder,
}

/// 前兩個直接放在清單下面，其他的收在「更多」與右鍵選單。
const BUTTONS: [(Act, &str, &str); 8] = [
    (Act::Add, "加到時間軸", "從播放位置新增一段音樂，還沒有音樂時從頭開始（也可以雙擊片段，或直接拖到時間軸）"),
    (Act::Listen, "▶ 試聽", "試聽選取的歌曲或片段（空白鍵）"),
    (Act::Replace, "替換主音樂…", "把時間軸上主要的音樂換成選取的歌曲或片段，換之前會先確認"),
    (Act::NewClip, "新增片段…", "從這首歌再剪一個片段（也可以雙擊歌名）"),
    (Act::EditClip, "編輯片段…", "調整這個片段的起訖點或名稱，也可以另存一份"),
    (Act::Rename, "重新命名", "修改曲名或片段名稱（F2）"),
    (Act::Remove, "刪除…", "從素材庫刪除（Delete）"),
    (Act::OpenFolder, "開啟檔案所在資料夾", "整首音樂存放的地方"),
];

struct Renaming {
    entry: Entry,
    name: String,
    /// 輸入框已經取得焦點。
    ready: bool,
}

#[derive(Default)]
pub(super) struct Shelf {
    /// None 是找不到使用者的資料夾，音樂就只留在專案裡。
    pub library: Option<Library>,
    /// 等照片讀完再匯入的音樂。
    pub waiting: Vec<PathBuf>,
    /// 等裝好 FFmpeg 再放進素材庫的音樂，不放上時間軸。
    pub storing: Vec<PathBuf>,
    /// 裡面有影片、要等裝好 FFmpeg 才能加入的檔案。
    pub dropped: Vec<PathBuf>,
    /// 等使用者確認要不要刪除。
    pub asking: Option<Entry>,
    /// 等使用者確認要不要換成主音樂。
    pub replacing: Option<Entry>,
    /// 左側顯示的是素材庫，不是照片。
    open: bool,
    /// None 是還沒有讀過。
    tracks: Option<Arc<Vec<Track>>>,
    /// 專案自己的副本是素材庫裡的哪一首；None 是都不是。專案檔不記這件事，因為素材庫只屬於這台電腦。
    copies: HashMap<PathBuf, Option<String>>,
    /// 正在比對的檔案。
    matching: HashSet<PathBuf>,
    /// 收合起來的歌曲。
    folded: HashSet<String>,
    chosen: Option<Entry>,
    /// 下一格要捲到選取的項目。
    reveal: bool,
    search: String,
    renaming: Option<Renaming>,
    /// 正在試聽（或還在解碼）的項目，與取消解碼的旗標。
    audition: Option<(Entry, Arc<AtomicBool>)>,
    player: Player,
    /// 專案的音樂上一格是不是正在播放。
    playing: bool,
    /// 視窗上一格是不是在前景。
    focused: bool,
    area: Option<Rect>,
}

/// 搜尋與改名的輸入框。識別碼固定：清單在背景重讀、列數變了，也不會失去焦點。
fn search_field() -> egui::Id {
    egui::Id::unique("music-search")
}

fn name_field() -> egui::Id {
    egui::Id::unique("music-name")
}

/// 正在素材庫的搜尋或改名欄位裡打字。
pub(super) fn is_typing(context: &egui::Context) -> bool {
    context.memory(|memory| memory.focused()).is_some_and(|id| id == search_field() || id == name_field())
}

/// 列表用的時間，四捨五入到秒。
fn minutes(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl Shelf {
    pub fn new(folder: Option<&Path>) -> Self {
        Self {
            library: folder.map(|folder| Library::new(folder.join("music"))),
            focused: true,
            ..Default::default()
        }
    }

    /// 選取這一項並捲到看得見的地方。
    pub fn select(&mut self, track: Option<&str>, clip: Option<&str>) {
        let Some(track) = track else {
            return;
        };
        if clip.is_some() {
            self.folded.remove(track);
        }
        self.chosen = Some(Entry {
            track: track.into(),
            clip: clip.map(str::to_owned),
        });
        self.reveal = true;
    }

    fn tracks(&self) -> &[Track] {
        self.tracks.as_deref().map_or(&[], Vec::as_slice)
    }

    fn find(&self, entry: &Entry) -> Option<(&Track, Option<&Clip>)> {
        let track = self.tracks().iter().find(|track| track.id == entry.track)?;
        match &entry.clip {
            Some(clip) => Some((track, Some(track.clip(clip)?))),
            None => Some((track, None)),
        }
    }

    /// 選取的項目。收合起來或被搜尋濾掉的不算，按鈕和快捷鍵才不會動到看不見的東西。
    fn chosen(&self) -> Option<(&Track, Option<&Clip>)> {
        self.find(self.chosen.as_ref()?).filter(|&(track, clip)| self.is_shown(&self.words(), track, clip))
    }

    fn is_listed(&self, entry: &Entry) -> bool {
        self.find(entry).is_some_and(|(track, clip)| self.is_shown(&self.words(), track, clip))
    }

    fn is_enabled(&self, act: Act) -> bool {
        match (act, self.chosen()) {
            (Act::Listen, chosen) => chosen.is_some() || self.audition.is_some(),
            (Act::EditClip, chosen) => chosen.is_some_and(|(_, clip)| clip.is_some()),
            (_, chosen) => chosen.is_some(),
        }
    }

    fn words(&self) -> Vec<String> {
        self.search.to_lowercase().split_whitespace().map(str::to_owned).collect()
    }

    /// 這一項要不要列出來。片段連同歌名一起比對；搜尋時一律展開，找到的片段才看得到。
    fn is_shown(&self, words: &[String], track: &Track, clip: Option<&Clip>) -> bool {
        let title = track.title.to_lowercase();
        let found = |text: &str| words.iter().all(|word| text.contains(word));
        let named = |clip: &Clip| found(&format!("{title} {}", clip.name.to_lowercase()));
        match clip {
            Some(clip) => named(clip) && (!words.is_empty() || !self.folded.contains(&track.id)),
            None => found(&title) || track.clips.iter().any(named),
        }
    }

    /// 目前列出來的項目：第幾首，以及底下的第幾個片段。
    fn lines(&self) -> Vec<(usize, Option<usize>)> {
        let words = self.words();
        let mut lines = Vec::new();
        for (index, track) in self.tracks().iter().enumerate() {
            if self.is_shown(&words, track, None) {
                lines.push((index, None));
                let clips = track.clips.iter().enumerate();
                let clips = clips.filter(|(_, clip)| self.is_shown(&words, track, Some(clip)));
                lines.extend(clips.map(|(place, _)| (index, Some(place))));
            }
        }
        lines
    }

    /// 時間軸上的這一段已經在素材庫裡。
    fn has(&self, song: &Song) -> bool {
        let stored = |place: &(String, String)| {
            self.tracks().iter().any(|track| track.id == place.0 && track.clip(&place.1).is_some())
        };
        song.library.as_ref().is_some_and(stored) || self.track_of(song).is_some()
    }

    /// 這一段用的是素材庫裡的哪一首：直接用裡面的檔案，或是專案自己的副本。
    fn track_of(&self, song: &Song) -> Option<&Track> {
        let library = self.library.as_ref()?;
        let copy = self.copies.get(&song.sound.path).and_then(Option::as_ref);
        self.tracks().iter().find(|track| copy == Some(&track.id) || library.source(track) == song.sound.path)
    }

    /// 這一段在素材庫裡的歌曲與片段。專案重新開啟之後沒有代號，用同一首裡起訖相同的片段。
    fn place_of(&self, song: &Song) -> Option<(String, Option<String>)> {
        if let Some((track, clip)) = &song.library {
            return Some((track.clone(), Some(clip.clone())));
        }
        let track = self.track_of(song)?;
        let is_copy = self.copies.contains_key(&song.sound.path);
        let clip = track.clips.iter().find(|clip| is_copy && clip.is_at(song.sound.range));
        Some((track.id.clone(), clip.map(|clip| clip.id.clone())))
    }

    /// 時間軸上還不知道在不在素材庫裡的檔案。
    fn unmatched(&self, songs: &[Song]) -> Vec<PathBuf> {
        let (Some(library), true) = (&self.library, self.tracks.is_some()) else {
            return Vec::new();
        };
        let is_new = |path: &&PathBuf| {
            !path.starts_with(library.root()) && !self.copies.contains_key(*path) && !self.matching.contains(*path)
        };
        songs.iter().map(|song| &song.sound.path).filter(is_new).cloned().collect()
    }

    /// 目前列出來的項目，由上到下。
    fn entries(&self) -> Vec<Entry> {
        let tracks = self.tracks();
        self.lines()
            .into_iter()
            .map(|(track, clip)| Entry {
                track: tracks[track].id.clone(),
                clip: clip.map(|clip| tracks[track].clips[clip].id.clone()),
            })
            .collect()
    }

    /// 選取往下（或往上）移動。
    fn step(&mut self, step: isize) {
        let entries = self.entries();
        let place = entries.iter().position(|entry| Some(entry) == self.chosen.as_ref());
        let next = place.map_or(0, |place| place.saturating_add_signed(step));
        self.choose(entries.into_iter().nth(next));
    }

    fn choose(&mut self, entry: Option<Entry>) {
        if entry.is_some() {
            self.chosen = entry;
            self.reveal = true;
        }
    }
}

impl App {
    // ------------------------------------------------------------ 匯入與選段

    /// 匯入音樂，都會加到時間軸：一首就先選取片段，很多首就整首一起放上去，一首接著一首。
    pub(super) fn import_music(&mut self, files: Vec<PathBuf>) {
        if !files.is_empty() && self.need_ffmpeg().is_none() {
            self.shelf.waiting = files; // 裝好 FFmpeg 之後接著匯入。
            return;
        }
        match &files[..] {
            [] => {}
            [file] => {
                let source = Source {
                    title: stem(file),
                    path: file.clone(),
                    ..Default::default()
                };
                self.open_track(source, true);
            }
            _ => {
                if let (Some(program), false) = (self.need_ffmpeg(), self.busy.is_some()) {
                    let cancel = self.start("匯入音樂");
                    tasks::import_songs(self.outbox.clone(), program, self.shelf.library.clone(), files, cancel);
                }
            }
        }
    }

    pub(super) fn import_waiting(&mut self) {
        let files = std::mem::take(&mut self.shelf.waiting);
        self.import_music(files);
    }

    /// 開啟選段視窗。keep 是先把整首存進素材庫。
    pub(super) fn open_track(&mut self, source: Source, keep: bool) {
        if self.busy.is_some() {
            return;
        }
        if let Some(program) = self.need_ffmpeg() {
            let library = self.shelf.library.clone().filter(|_| keep);
            let cancel = self.start("讀取音樂");
            tasks::open_track(self.outbox.clone(), program, library, source, cancel);
        }
    }

    /// 在整首的波形上重新框選時間軸的這一段。
    pub(super) fn trim_again(&mut self, song: u64) {
        let Some(known) = self.document.song(song).cloned() else {
            return;
        };
        let clip = self.shelf.place_of(&known).and_then(|(track, clip)| {
            let track = self.shelf.library.as_ref()?.track(&track)?;
            track.clip(&clip?).cloned()
        });
        let sound = known.sound;
        let source = Source {
            title: sound.title,
            path: sound.path,
            track: None,
            range: Some(sound.range),
            bpm_hint: Some(sound.bpm_hint),
            editing: clip.map(|clip| Editing {
                clip: clip.id,
                name: clip.name,
                replace: false,
            }),
            target: Some(song),
        };
        self.open_track(source, true);
    }

    /// 為選取的歌曲新增片段，或編輯選取的片段。
    fn trim_chosen(&mut self, edit: bool) {
        let (Some((track, clip)), Some(library)) = (self.shelf.chosen(), &self.shelf.library) else {
            return;
        };
        let clip = clip.filter(|_| edit);
        let source = Source {
            title: track.title.clone(),
            path: library.source(track),
            track: Some(track.id.clone()),
            range: clip.map(|clip| clip.range),
            bpm_hint: None,
            editing: clip.map(|clip| Editing {
                clip: clip.id.clone(),
                name: clip.name.clone(),
                replace: true,
            }),
            target: None,
        };
        self.open_track(source, true);
    }

    /// 剪片段時暫時用的檔案。
    fn new_clip(&mut self) -> Option<PathBuf> {
        if let Err(error) = std::fs::create_dir_all(&self.session) {
            self.warn("無法建立暫存資料夾", error.to_string());
            return None;
        }
        self.clips += 1;
        Some(self.session.join(format!("clip_{}.wav", self.clips)))
    }

    pub(super) fn accept_trim(&mut self, trim: Trim, store_only: bool) {
        let (Some(program), Some(path)) = (self.need_ffmpeg(), self.new_clip()) else {
            return;
        };
        let cut = Cut {
            length: trim.duration(),
            source: trim.source,
            range: trim.range,
            name: trim.name,
            replace: trim.replace,
            store_only,
        };
        let cancel = self.start(if store_only { "儲存片段" } else { "分析拍點" });
        tasks::cut_clip(self.outbox.clone(), program, self.shelf.library.clone(), cut, path, cancel);
    }

    /// 把素材庫的歌曲或片段放上時間軸；replace 是換掉主音樂，否則新增一段。
    /// 還不知道拍點也不必等：和拖曳一樣先放上去，再由背景分析，所以沒有 FFmpeg 也能用。
    fn place(&mut self, Entry { track, clip }: Entry, replace: bool) {
        let Some(library) = self.shelf.library.clone() else {
            return;
        };
        match tasks::stored_sound(&library, &track, clip.as_deref()) {
            Ok(sound) => {
                let main = self.document.main_song().map(|song| song.id).filter(|_| replace);
                let place = clip.map(|clip| (track, clip));
                match main {
                    Some(main) => self.change_song(main, sound, place, false),
                    None => self.add_song(sound, place, self.next_start(), 0),
                }
            }
            Err(error) => {
                self.reload_library(); // 可能是在另一個視窗刪掉的。
                self.warn("加入音樂", error);
            }
        }
    }

    /// 新增的音樂從哪裡開始。第一首多半是整支影片的配樂，從頭放，不管剛才在看哪一張照片。
    pub(super) fn next_start(&self) -> f64 {
        if self.document.songs.is_empty() { 0.0 } else { self.player.position() }
    }

    // ------------------------------------------------------------ 修改素材庫

    /// 在背景修改素材庫。不論成敗都重讀清單：一次加入很多首時，取消之前的已經存好了。
    fn change_library(
        &mut self,
        title: &'static str,
        work: impl FnOnce(&Library, &Outbox, &AtomicBool) -> Result<Event, String> + Send + 'static,
    ) {
        let (Some(library), false) = (self.shelf.library.clone(), self.busy.is_some()) else {
            return;
        };
        let cancel = self.begin_work(title);
        tasks::spawn(self.outbox.clone(), move |outbox| {
            let result = work(&library, outbox, &cancel);
            tasks::list_tracks(outbox, &library);
            result.map(Message::Library)
        });
    }

    /// 把音樂檔整首放進素材庫，不剪片段，也不放上時間軸。
    pub(super) fn add_music(&mut self, files: Vec<PathBuf>) {
        let Some(program) = self.need_ffmpeg() else {
            self.shelf.storing = files; // 裝好 FFmpeg 之後接著加入。
            return;
        };
        if self.shelf.library.is_none() {
            return self.warn("加入音樂", "找不到這個使用者的資料夾，沒有素材庫可以存放。請一次匯入一首。");
        }
        self.show_library(true);
        self.change_library("加入音樂", move |library, outbox, cancel| {
            let (mut count, mut last, mut failed) = (0, None, Vec::new());
            for (index, file) in files.iter().enumerate() {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                outbox.send(Message::Stage(format!("加入音樂 {} / {}：{name}", index + 1, files.len())));
                outbox.send(Message::Progress(index as f32 / files.len() as f32));
                match library.add(file, &program, None, None, cancel, &|_| {}) {
                    Ok(track) => {
                        count += 1;
                        last = Some(track.id);
                    }
                    Err(error) if error == mirrorbeat::CANCELLED => return Err(error),
                    Err(error) => failed.push(format!("{name}：{error}")),
                }
            }
            Ok(Event::Added(count, last, failed))
        });
    }

    /// 把時間軸上還沒收藏的音樂（例如從舊專案開啟的）收進素材庫。
    fn keep_music(&mut self) {
        let (Some(program), Some(piece)) = (self.need_ffmpeg(), self.new_clip()) else {
            return;
        };
        let songs: Vec<Song> = self.document.songs.iter().filter(|song| !self.shelf.has(song)).cloned().collect();
        self.change_library("收藏音樂", move |library, outbox, cancel| {
            let report = |text: &str| outbox.send(Message::Stage(text.into()));
            let mut kept = Vec::new();
            for Song { id, sound, .. } in songs {
                let known = library.find_copy(&sound.path, cancel);
                let add = || library.add(&sound.path, &program, Some(&sound.title), None, cancel, &report);
                let track = known.map_or_else(add, Ok)?;
                audio::extract(&program, &sound.path, sound.range, &piece, cancel)?;
                let clip = library.save_clip(&track.id, sound.range, &piece, "", None);
                let _ = std::fs::remove_file(&piece);
                if let (Some(pulse), None) = (&sound.pulse, &track.pulse) {
                    library.set_pulse(&track.id, sound.bpm_hint, pulse)?;
                }
                kept.push(Kept { song: id, range: sound.range, place: (track.id, clip?.id) });
            }
            Ok(Event::Kept(kept))
        });
    }

    fn rename(&mut self, Entry { track, clip }: Entry, name: String) {
        // 清單先換成新的名稱，才不會閃一下舊的；真正寫入後會再重讀一次。
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let tracks = self.shelf.tracks.as_mut().map(Arc::make_mut);
        let Some(found) = tracks.into_iter().flatten().find(|other| other.id == track) else {
            return;
        };
        let old = match &clip {
            Some(clip) => found.clips.iter_mut().find(|other| other.id == *clip).map(|clip| &mut clip.name),
            None => Some(&mut found.title),
        };
        if let Some(old) = old.filter(|old| !name.is_empty() && **old != name) {
            old.clone_from(&name);
            self.change_library("重新命名", move |library, _, _| {
                library.rename(&track, clip.as_deref(), &name).map(|()| Event::Changed)
            });
        }
    }

    fn remove(&mut self, Entry { track, clip }: Entry) {
        self.stop_audition();
        if let Some(clip) = clip {
            return self.change_library("刪除片段", move |library, _, _| {
                library.remove_clip(&track, &clip).map(|()| Event::Changed)
            });
        }
        // 專案（連同復原紀錄）正在用的原始音源先搬一份出來，之後還能重新選取、一起存進專案。
        self.history.commit(&self.document);
        let used = self.history.files();
        self.clips += 1;
        let (session, number) = (self.session.clone(), self.clips);
        self.change_library("刪除音樂", move |library, outbox, cancel| {
            let mut moved = HashMap::new();
            for path in used.into_iter().filter(|path| library.owner(path).as_deref() == Some(&*track)) {
                std::fs::create_dir_all(&session).map_err(|error| format!("無法建立暫存資料夾：{error}"))?;
                let mut target = session.join(format!("source_{number}_{}", moved.len()));
                target.set_extension(path.extension().unwrap_or_default());
                files::copy(&path, &target, cancel)?;
                moved.insert(path, target);
            }
            let result = library.remove(&track);
            // 不管刪除有沒有成功，專案都改用自己的那一份，不必再猜素材庫裡還剩下什麼。
            outbox.send(Message::Library(Event::Moved(moved)));
            result.map(|()| Event::Changed)
        });
    }

    pub(super) fn library_event(&mut self, event: Event) {
        let is_aside = matches!(
            event,
            Event::Listed(_) | Event::Matched(_) | Event::Moved(_) | Event::NotStored(_) | Event::Sound(..)
        );
        if !is_aside {
            self.busy = None;
        }
        match event {
            Event::Listed(mut tracks) => {
                for track in &mut tracks {
                    track.clips.sort_by(|first, second| {
                        first.range.0.total_cmp(&second.range.0).then(first.range.1.total_cmp(&second.range.1))
                    });
                }
                if tracks.iter().any(|track| !self.shelf.tracks().iter().any(|old| old.id == track.id)) {
                    self.shelf.copies.retain(|_, track| track.is_some()); // 多了別的歌，之前找不到的再比對一次。
                }
                self.shelf.tracks = Some(Arc::new(tracks));
            }
            Event::Matched(found) => {
                for (path, track) in found {
                    self.shelf.matching.remove(&path);
                    self.shelf.copies.insert(path, track);
                }
            }
            Event::Changed => {}
            Event::Added(count, last, failed) => {
                self.shelf.select(last.as_deref(), None);
                if count > 0 {
                    self.say(format!("已把 {count} 首音樂存進素材庫"));
                }
                if !failed.is_empty() {
                    self.warn("有些音樂沒有加入", failed.join("\n"));
                }
            }
            Event::Imported(sounds, failed) => {
                let mut at = self.next_start();
                let count = sounds.len();
                for sound in sounds {
                    let length = sound.seconds();
                    self.add_song(sound, None, at, 0);
                    at += length;
                }
                if count > 0 {
                    self.say(format!("已把 {count} 首音樂加到時間軸，一首接著一首"));
                }
                if !failed.is_empty() {
                    self.warn("有些音樂沒有加入", failed.join("\n"));
                }
            }
            Event::Stored(track, clip) => {
                self.shelf.select(Some(&track), Some(&clip.id));
                let (start, end) = clip.range;
                self.say(format!("已存到音樂素材庫：{}　[{} → {}]", clip.name, clock(start), clock(end)));
            }
            Event::Kept(kept) => {
                if let Some(Kept { place: (track, clip), .. }) = kept.first() {
                    self.shelf.select(Some(track), Some(clip));
                }
                self.each_document(|document| {
                    for Kept { song, range, place } in &kept {
                        if let Some(song) = document.song_mut(*song).filter(|song| song.sound.range == *range) {
                            song.library = Some(place.clone());
                        }
                    }
                });
                self.say("已把目前專案的音樂存進素材庫");
            }
            Event::Moved(moved) => {
                self.each_document(|document| {
                    for song in &mut document.songs {
                        if let Some(target) = moved.get(&song.sound.path) {
                            song.sound.path.clone_from(target);
                        }
                    }
                });
                for (from, to) in &moved {
                    self.studio.moved(from, to);
                    self.storage.moved(from, to);
                }
                self.renew_backup();
            }
            Event::NotStored(error) => {
                let text = format!("這首音樂可以照常使用，但沒有存進音樂素材庫：\n{error}");
                self.say(text.clone());
                self.warn("沒有存進素材庫", text);
            }
            Event::Sound(cancel, sound) => self.start_audition(&cancel, sound),
        }
    }

    // ------------------------------------------------------------ 試聽

    pub(super) fn stop_audition(&mut self) {
        if let Some((_, cancel)) = self.shelf.audition.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.shelf.player.load(None);
    }

    fn toggle_audition(&mut self) {
        if self.shelf.audition.is_some() {
            return self.stop_audition();
        }
        let (Some(entry), Some(library)) = (self.shelf.chosen.clone(), self.shelf.library.clone()) else {
            return;
        };
        let Some(program) = self.need_ffmpeg() else {
            return;
        };
        self.player.pause();
        let cancel = Arc::new(AtomicBool::new(false));
        self.shelf.audition = Some((entry.clone(), cancel.clone()));
        let outbox = self.outbox.clone();
        thread::spawn(move || {
            let file = match &entry.clip {
                Some(clip) => library.clip_file(&entry.track, clip, &program, &cancel),
                None => {
                    let track = library.track(&entry.track);
                    track.map(|track| library.source(&track)).ok_or_else(|| "這首歌已經不在素材庫裡".into())
                }
            };
            let sound = file.and_then(|file| audio::decode_opening(&program, &file, &cancel));
            outbox.send(Message::Library(Event::Sound(cancel, sound.map(Arc::new))));
        });
    }

    fn start_audition(&mut self, cancel: &Arc<AtomicBool>, sound: Result<Stereo, String>) {
        if !self.shelf.audition.as_ref().is_some_and(|(_, wanted)| Arc::ptr_eq(wanted, cancel)) {
            return; // 解碼的時候已經停止或換了別的。
        }
        let result = sound.and_then(|sound| {
            self.shelf.player.load(Some(sound));
            self.shelf.player.play(0.0, None)
        });
        if let Err(error) = result {
            self.stop_audition();
            self.warn("無法試聽", error);
        }
    }

    /// 在背景找出專案的副本各是素材庫裡的哪一首。
    fn match_copies(&mut self) {
        let paths = self.shelf.unmatched(&self.document.songs);
        let (Some(library), false) = (self.shelf.library.clone(), paths.is_empty()) else {
            return;
        };
        self.shelf.matching.extend(paths.iter().cloned());
        let outbox = self.outbox.clone();
        thread::spawn(move || {
            let find = |path: PathBuf| {
                let track = library.find_copy(&path, &AtomicBool::new(false));
                (path, track.map(|track| track.id))
            };
            outbox.send(Message::Library(Event::Matched(paths.into_iter().map(find).collect())));
        });
    }

    /// 每一格都要顧的事：試聽與專案的音樂不能疊在一起、播完要收尾、別的視窗可能改過素材庫。
    pub(super) fn watch_library(&mut self, ui: &Ui) {
        self.match_copies();
        // 輸入框跟著面板或那一列一起消失時，打好的名稱先存起來；不然那一列再出現時會卡在改名的樣子。
        let visible = self.is_library_visible();
        let gone = |renaming: &Renaming| !visible || !self.shelf.is_listed(&renaming.entry);
        let gone = self.shelf.renaming.as_ref().is_some_and(gone);
        // 別的工作還沒做完時存不進去，先等它。
        if let Some(renaming) = self.shelf.renaming.take_if(|_| gone && self.busy.is_none()) {
            self.rename(renaming.entry, renaming.name);
        }
        let playing = self.player.is_playing();
        if (playing && !self.shelf.playing) || self.shelf.player.settle() {
            self.stop_audition();
        }
        self.shelf.playing = playing;
        if self.shelf.player.is_playing() {
            self.context.request_repaint_after(Duration::from_millis(100));
        }
        let (focused, pressed) = ui.input(|input| {
            let pressed = input.pointer.any_pressed().then(|| input.pointer.interact_pos()).flatten();
            (input.focused, pressed)
        });
        if focused && !self.shelf.focused && self.shelf.open {
            self.reload_library();
        }
        self.shelf.focused = focused;
        // 按在選單或對話框上不算：刪掉一首之後，方向鍵還是給素材庫。
        let panel = |pointer: &Pos2| ui.ctx().layer_id_at(*pointer).is_none_or(|layer| layer.order == Order::Background);
        if let Some(pointer) = pressed.filter(panel) {
            self.materials = self.shelf.area.is_some_and(|area| area.contains(pointer));
            if self.materials && !self.shelf.open {
                self.pick = None; // 按在照片清單上，刪除鍵就不能再對著時間軸上的標題或音樂。
            }
        }
    }

    fn reload_library(&self) {
        if let Some(library) = self.shelf.library.clone() {
            let outbox = self.outbox.clone();
            thread::spawn(move || tasks::list_tracks(&outbox, &library));
        }
    }

    // ------------------------------------------------------------ 面板

    /// 音樂素材庫是不是正顯示在左側。
    pub(super) fn is_library_visible(&self) -> bool {
        self.shelf.open && self.settings.library_open
    }

    /// 檔案拖到這裡就當成音樂：音樂素材庫的清單，或時間軸的音樂軌。
    pub(super) fn is_music_area(&self, pointer: Pos2) -> bool {
        let listed = self.is_library_visible() && self.shelf.area.is_some_and(|area| area.contains(pointer));
        listed || self.timeline.is_music(pointer)
    }

    /// 方向鍵、刪除鍵這些現在是不是給左側的清單；不是的話就給時間軸。
    pub(super) fn is_list_active(&self) -> bool {
        self.materials && self.settings.library_open
    }

    pub(super) fn show_library(&mut self, open: bool) {
        if open && !self.settings.library_open {
            self.toggle_library(); // 左側面板收起來了，先展開。
        }
        self.shelf.open = open;
        self.materials = true;
        if open {
            self.reload_library();
        } else {
            self.pick = None; // 切到照片分頁，按鍵就給照片。
        }
    }

    /// 面板收起來了，原本的位置不再算是清單。
    pub(super) fn forget_list_area(&mut self) {
        self.shelf.area = None;
    }

    /// 左側面板：主畫面的素材與音樂素材庫共用，以上方的分頁切換。
    pub(super) fn side_panel(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.horizontal(|ui| {
            for (open, title) in [(false, "照片與影片"), (true, "音樂素材庫")] {
                let tab = ui.selectable_label(self.shelf.open == open, RichText::new(title).size(14.0));
                if tab.on_hover_text("切換照片與音樂素材庫（Ctrl+M）").clicked() {
                    self.show_library(open);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| self.close_library_button(ui));
        });
        ui.separator();
        self.shelf.area = Some(ui.available_rect_before_wrap());
        if self.shelf.open {
            self.library_panel(ui, frame);
        } else {
            self.photo_panel(ui, frame);
        }
    }

    fn library_panel(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let Some(tracks) = self.shelf.tracks.clone().filter(|_| self.shelf.library.is_some()) else {
            if self.shelf.library.is_none() {
                ui.weak("找不到這個使用者的資料夾，音樂只會留在目前的專案裡。");
            }
            return;
        };
        let clips: usize = tracks.iter().map(|track| track.clips.len()).sum();
        let empty = tracks.is_empty();
        if empty {
            ui.weak("還沒有音樂。匯入的音樂都會自動存到這裡，之後可以重複使用。");
        } else {
            ui.label(RichText::new(format!("{} 首音樂、{clips} 個片段", tracks.len())).strong());
            let field = egui::TextEdit::singleline(&mut self.shelf.search).id(search_field()).hint_text("搜尋曲名或片段");
            ui.add(field.desired_width(f32::INFINITY));
        }
        let actions = egui::Panel::bottom("library-actions").show_separator_line(false).frame(egui::Frame::NONE);
        actions.show(ui, |ui| {
            self.library_actions(ui, frame);
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if !empty {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.library_rows(ui));
            }
        });
    }

    fn library_actions(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.add_space(4.0);
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            act = self.act_buttons(ui, &BUTTONS[..2]);
            let some = self.shelf.chosen().is_some();
            ui.add_enabled_ui(some, |ui| {
                let more = egui::Button::new("更多").wrap_mode(TextWrapMode::Extend);
                let menu = egui::containers::menu::MenuButton::from_button(more);
                menu.ui(ui, |ui| act = self.act_buttons(ui, &BUTTONS[2..]).or(act));
            });
        });
        ui.horizontal_wrapped(|ui| {
            let add = ui.button("加入音樂檔…").on_hover_text("把整首音樂存進素材庫，可以一次選很多個");
            if add.clicked() {
                let dialog = file_dialog(frame).set_title("加入音樂到素材庫");
                let files = dialog.add_filter("音樂與影片", &audio::EXTENSIONS).pick_files();
                if let Some(files) = files.filter(|files| !files.is_empty()) {
                    self.add_music(files);
                }
            }
            if ui.button("從 YouTube…").on_hover_text("貼上影片連結，下載的聲音會存進素材庫").clicked() {
                self.ask_youtube();
            }
            let hover = "時間軸上有音樂還不在素材庫裡，把整首和用到的片段存進來";
            if self.can_keep() && ui.button("＋ 收藏目前專案的音樂").on_hover_text(hover).clicked() {
                self.keep_music();
            }
        });
        ui.add_space(4.0);
        if let Some(act) = act {
            self.act(act);
        }
    }

    /// 沒有主音樂就沒有東西可以替換。
    fn can(&self, act: Act) -> bool {
        self.shelf.is_enabled(act) && (act != Act::Replace || self.document.main_song().is_some())
    }

    /// 對選取的項目能做的事。回傳按了哪一個。
    fn act_buttons(&self, ui: &mut Ui, buttons: &[(Act, &str, &str)]) -> Option<Act> {
        let mut act = None;
        for &(kind, text, hover) in buttons {
            let button = egui::Button::new(self.label(kind, text));
            if ui.add_enabled(self.can(kind), button).on_hover_text(hover).clicked() {
                act = Some(kind);
            }
        }
        act
    }

    fn label(&self, act: Act, text: &str) -> RichText {
        match act {
            Act::Add if self.shelf.is_enabled(act) => RichText::new(text).strong(),
            Act::Listen if self.shelf.audition.is_some() => RichText::new("■ 停止試聽"),
            _ => RichText::new(text),
        }
    }

    /// 時間軸上有還沒收進素材庫的音樂。正在比對的先不算，按鈕才不會閃一下。
    fn can_keep(&self) -> bool {
        let is_matching = |song: &Song| self.shelf.matching.contains(&song.sound.path);
        self.document.songs.iter().any(|song| !is_matching(song) && !self.shelf.has(song))
    }

    fn library_rows(&mut self, ui: &mut Ui) {
        let lines = self.shelf.lines();
        if lines.is_empty() {
            ui.weak("找不到符合的音樂或片段");
        }
        let used: Vec<_> = self.document.songs.iter().filter_map(|song| self.shelf.place_of(song)).collect();
        let tracks = self.shelf.tracks.clone().unwrap_or_default();
        let mut act = None;
        ui.spacing_mut().item_spacing.y = 1.0;
        for (track, clip) in lines {
            let track = &tracks[track];
            let clip = clip.map(|clip| &track.clips[clip]);
            let used = used.iter().any(|(id, place)| {
                // 收合起來時看不到片段，就標在歌名上。
                let hidden = clip.is_none() && self.shelf.search.is_empty() && self.shelf.folded.contains(id);
                *id == track.id && (hidden || clip.map(|clip| &clip.id) == place.as_ref())
            });
            act = self.library_row(ui, track, clip, used).or(act);
        }
        self.shelf.reveal = false;
        if let Some(act) = act {
            self.act(act);
        }
    }

    fn library_row(&mut self, ui: &mut Ui, track: &Track, clip: Option<&Clip>, used: bool) -> Option<Act> {
        let entry = Entry {
            track: track.id.clone(),
            clip: clip.map(|clip| clip.id.clone()),
        };
        let name = clip.map_or(&track.title, |clip| &clip.name);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
        let chosen = self.shelf.chosen.as_ref() == Some(&entry);
        response.widget_info(|| WidgetInfo::selected(Role::TreeItem, true, chosen, name));
        if chosen && self.shelf.reveal {
            response.scroll_to_me(None);
        }
        let renaming = self.shelf.renaming.as_ref().is_some_and(|renaming| renaming.entry == entry);
        // 正在改名的那一列捲出畫面也要照畫，輸入框才不會不見、打好的字也不會丟掉。
        if !renaming && !ui.is_rect_visible(rect) {
            return None;
        }
        let visuals = ui.visuals();
        let (color, weak) = (if used { theme::WAVE } else { visuals.text_color() }, visuals.weak_text_color());
        if chosen {
            ui.painter().rect_filled(rect, 4.0, visuals.selection.bg_fill.gamma_multiply(0.55));
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 4.0, visuals.widgets.hovered.weak_bg_fill);
        }
        let left = rect.left() + if clip.is_some() { 34.0 } else { 20.0 };
        if renaming {
            self.name_field(ui, rect.with_min_x(left));
            return None;
        }

        let listening = self.shelf.audition.as_ref().is_some_and(|(playing, _)| *playing == entry);
        let time = match clip {
            _ if listening => format!("▶ {}", minutes(self.shelf.player.position())),
            Some(clip) => format!("{}–{}", minutes(clip.range.0), minutes(clip.range.1)),
            None => minutes(track.duration),
        };
        // 面板很窄時把位置留給名稱；正在使用的片段另外有顏色。
        let time = if used && rect.width() > 240.0 { format!("使用中　{time}") } else { time };
        let time_color = if used || listening { theme::WAVE } else { weak };
        let corner = pos2(rect.right() - 6.0, rect.center().y);
        let time = ui.painter().text(corner, Align2::RIGHT_CENTER, time, FontId::proportional(12.0), time_color);
        let text = WidgetText::from(RichText::new(name).color(color));
        let width = (time.left() - 8.0 - left).max(0.0);
        let text = text.into_galley(ui, Some(TextWrapMode::Truncate), width, FontId::proportional(13.5));
        ui.painter().galley(pos2(left, rect.center().y - text.size().y / 2.0), text, color);

        if clip.is_none() && !track.clips.is_empty() {
            self.fold_button(ui, rect, track);
        }
        let mut act = None;
        if response.clicked() || response.secondary_clicked() {
            self.shelf.chosen = Some(entry.clone());
        }
        if response.drag_started_by(PointerButton::Primary) {
            let length = clip.map_or(track.duration, |clip| clip.range.1 - clip.range.0);
            let title = track.title.clone();
            let Entry { track, clip } = entry.clone();
            self.shelf.chosen = Some(entry);
            DragAndDrop::set_payload(ui.ctx(), Dragged { track, clip, title, length });
        }
        if response.double_clicked() {
            act = Some(if clip.is_some() { Act::Add } else { Act::NewClip });
        }
        response.context_menu(|ui| act = self.act_buttons(ui, &BUTTONS).or(act));
        let details = match clip {
            Some(clip) => {
                let (start, end) = clip.range;
                let bpm = clip.analysis.as_ref().map(|analysis| format!("\n{:.1} BPM", analysis.bpm));
                let range = format!("{} → {}（{:.1} 秒）", clock(start), clock(end), end - start);
                format!("{name}\n{range}{}", bpm.unwrap_or_default())
            }
            None => {
                let origin = if track.youtube.is_empty() { "" } else { "\n來源：YouTube" };
                format!("{name}\n長度 {}　{} 個片段{origin}", minutes(track.duration), track.clips.len())
            }
        };
        let details = details + if used { "\n目前的專案正在使用" } else { "" };
        if !DragAndDrop::has_any_payload(ui.ctx()) {
            response.on_hover_text(details + "\n拖到時間軸就能放在任何位置");
        }
        act
    }

    fn fold_button(&mut self, ui: &mut Ui, row: Rect, track: &Track) {
        let area = Rect::from_center_size(pos2(row.left() + 10.0, row.center().y), vec2(14.0, 14.0));
        let folded = self.shelf.folded.contains(&track.id) && self.shelf.search.is_empty();
        let button = ui.interact(area.expand(3.0), ui.scope_id().with(("fold", &track.id)), Sense::click());
        let name = format!("{} {}", if folded { "展開" } else { "收合" }, track.title);
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        if button.clicked() {
            self.toggle_fold(&track.id);
        }
        egui::collapsing_header::paint_default_icon(ui, if folded { 0.0 } else { 1.0 }, &button.with_new_rect(area));
    }

    fn toggle_fold(&mut self, track: &str) {
        if !self.shelf.folded.remove(track) {
            self.shelf.folded.insert(track.into());
            // 片段收起來了，改選它的歌曲。
            if let Some(chosen) = self.shelf.chosen.as_mut().filter(|chosen| chosen.track == track) {
                chosen.clip = None;
            }
        }
    }

    fn name_field(&mut self, ui: &mut Ui, area: Rect) {
        let Some(renaming) = &mut self.shelf.renaming else {
            return;
        };
        let field = egui::TextEdit::singleline(&mut renaming.name).id(name_field()).char_limit(200);
        let field = ui.put(area.shrink(1.0), field);
        if !renaming.ready {
            renaming.ready = true;
            field.request_focus();
            field.scroll_to_me(Some(Align::Center));
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field.id) {
                state.cursor.set_char_range(Some(CCursorRange::select_all_str(&renaming.name)));
                state.store(ui.ctx(), field.id);
            }
        } else if field.lost_focus() {
            let cancelled = ui.input(|input| input.key_pressed(Key::Escape));
            if let Some(renaming) = self.shelf.renaming.take().filter(|_| !cancelled) {
                self.rename(renaming.entry, renaming.name);
            }
        }
    }

    // ------------------------------------------------------------ 操作

    fn act(&mut self, act: Act) {
        if !self.can(act) {
            return;
        }
        match act {
            Act::Add => {
                if let Some(entry) = self.shelf.chosen.clone() {
                    self.place(entry, false);
                }
            }
            Act::Replace => self.shelf.replacing = self.shelf.chosen.clone(),
            Act::Listen => self.toggle_audition(),
            Act::NewClip => self.trim_chosen(false),
            Act::EditClip => self.trim_chosen(true),
            Act::Rename => {
                let name = self.shelf.chosen().map(|(track, clip)| clip.map_or(&track.title, |clip| &clip.name).clone());
                if let (Some(entry), Some(name)) = (self.shelf.chosen.clone(), name) {
                    self.shelf.reveal = true;
                    self.shelf.renaming = Some(Renaming { entry, name, ready: false });
                }
            }
            Act::Remove => self.shelf.asking = self.shelf.chosen.clone(),
            Act::OpenFolder => {
                if let (Some(library), Some((track, _))) = (&self.shelf.library, self.shelf.chosen()) {
                    open_with_system(&library.source(track), true);
                }
            }
        }
    }

    /// 剛才點的是素材庫時，方向鍵、空白鍵與刪除鍵都給它；點過別的地方就留給時間軸。
    pub(super) fn library_shortcuts(&mut self, ui: &Ui) {
        let pressed = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::M) {
            self.show_library(!self.is_library_visible());
        }
        if !self.is_library_visible() || !self.is_list_active() || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        // 沒有選取、或是選取的被搜尋濾掉時，這些鍵也要收下，不能漏給時間軸或專案。
        for (key, step) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1)] {
            if pressed(Modifiers::NONE, key) {
                self.shelf.step(step);
            }
        }
        for (key, last) in [(Key::Home, false), (Key::End, true)] {
            if pressed(Modifiers::NONE, key) {
                let mut entries = self.shelf.entries().into_iter();
                self.shelf.choose(if last { entries.next_back() } else { entries.next() });
            }
        }
        pressed(Modifiers::COMMAND, Key::A); // 素材庫一次只選一項。
        for (key, fold) in [(Key::ArrowLeft, true), (Key::ArrowRight, false)] {
            let chosen = self.shelf.chosen().map(|(track, clip)| (track.id.clone(), clip.is_some()));
            if let (true, Some((track, clip))) = (pressed(Modifiers::NONE, key), chosen) {
                if fold && clip {
                    self.shelf.select(Some(&track), None);
                } else if self.shelf.folded.contains(&track) != fold {
                    self.toggle_fold(&track);
                }
            }
        }
        let default = if self.shelf.chosen().is_some_and(|(_, clip)| clip.is_some()) { Act::Add } else { Act::NewClip };
        let keys = [(Key::Delete, Act::Remove), (Key::F2, Act::Rename), (Key::Enter, default), (Key::Space, Act::Listen)];
        for (key, act) in keys {
            // 沒有東西可以試聽時，空白鍵照樣播放作品。
            if (key != Key::Space || self.shelf.is_enabled(act)) && pressed(Modifiers::NONE, key) {
                self.step(|app| app.act(act));
            }
        }
    }

    pub(super) fn remove_dialog(&mut self) {
        let Some(entry) = self.shelf.asking.clone() else {
            return;
        };
        let text = match self.shelf.find(&entry) {
            Some((_, Some(clip))) => format!("要從素材庫刪除片段「{}」嗎？\n原始的整首音樂會留著。", clip.name),
            Some((track, None)) => {
                let clips = match track.clips.len() {
                    0 => String::new(),
                    count => format!("和底下 {count} 個片段"),
                };
                format!("要從素材庫刪除「{}」嗎？\n整首音樂{clips}都會刪掉。", track.title)
            }
            None => {
                self.shelf.asking = None;
                return;
            }
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("remove-music")).show(&self.context.clone(), |ui| {
            ui.set_width(420.0);
            ui.heading("刪除音樂");
            ui.label(text);
            ui.add_space(4.0);
            ui.label("目前的專案和已經存檔的專案不受影響。這個動作無法復原。");
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("刪除").clicked() {
                    answer = Some(true);
                }
                if ui.button("取消").clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() {
            answer = answer.or(Some(false));
        }
        if let Some(agreed) = answer {
            self.shelf.asking = None;
            if agreed {
                self.remove(entry);
            }
        }
    }

    /// 換掉主音樂之前先確認：原本的那一首可能調整了很久。
    pub(super) fn replace_dialog(&mut self) {
        let Some(entry) = self.shelf.replacing.clone() else {
            return;
        };
        let new = self.shelf.find(&entry).map(|(track, clip)| match clip {
            Some(clip) => format!("{}（{}）", track.title, clip.name),
            None => track.title.clone(),
        });
        let (Some(new), Some(old)) = (new, self.document.main_song().map(|song| song.sound.title.clone())) else {
            self.shelf.replacing = None;
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("replace-music")).show(&self.context.clone(), |ui| {
            ui.set_width(420.0);
            ui.heading("替換主音樂");
            ui.label(format!("要把時間軸上的「{old}」換成「{new}」嗎？"));
            ui.add_space(4.0);
            ui.label("開始的時間、音量、靜音與淡入淡出會沿用，其他音樂不變。之後可以復原。");
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.add(theme::primary("替換")).clicked() {
                    answer = Some(true);
                }
                if ui.button("取消").clicked() {
                    answer = Some(false);
                }
            });
        });
        if takes_key(&modal, Key::Enter) {
            answer = answer.or(Some(true));
        }
        if modal.should_close() {
            answer = answer.or(Some(false));
        }
        if let Some(agreed) = answer {
            self.shelf.replacing = None;
            if agreed {
                self.step(|app| app.place(entry, true));
            }
        }
    }

    /// 存專案時，裡面的檔案一定要複製一份的資料夾。
    pub(super) fn library_folder(&self) -> Option<PathBuf> {
        self.shelf.library.as_ref().map(|library| library.root().to_owned())
    }
}

#[cfg(test)]
impl App {
    pub fn library(&self) -> &Library {
        self.shelf.library.as_ref().expect("測試一定有資料夾")
    }

    pub fn trim_mut(&mut self) -> &mut Trim {
        self.trim.as_mut().expect("選段視窗沒有開啟")
    }

    /// 選取的歌曲與片段代號。
    pub fn chosen_music(&self) -> Option<(String, Option<String>)> {
        self.shelf.chosen.clone().map(|entry| (entry.track, entry.clip))
    }

    /// 等於「加入音樂檔…」選好了檔案。
    pub fn store_music(&mut self, files: Vec<PathBuf>) {
        self.add_music(files);
    }

    /// 換掉搜尋的字，輸入框的焦點不變。
    pub fn search_music(&mut self, text: &str) {
        self.shelf.search = text.into();
    }

    pub fn is_listed(&self) -> bool {
        self.shelf.tracks.is_some()
    }

    pub fn is_auditioning(&self) -> bool {
        self.shelf.player.is_playing()
    }

    pub fn is_playing(&self) -> bool {
        self.player.is_playing()
    }

    pub fn session(&self) -> &Path {
        &self.session
    }

    pub fn settings_mut(&mut self) -> &mut crate::settings::Settings {
        &mut self.settings
    }
}
