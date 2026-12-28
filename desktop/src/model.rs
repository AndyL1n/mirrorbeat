//! 一份編輯中的作品與它的復原紀錄。這裡只有資料與計算，不碰畫面。

use mirrorbeat::{
    alignment::{Circle, Size},
    export::Job,
    job::Taken,
    overlay::Title,
    planner::Span,
    project::{Layer, Project, Pulse, Setup, Shot, Sound, MAX_HOLD},
    score::Score,
    video::Info,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// 偵測信心低於這個值就提醒檢查。
const CONFIDENT: f64 = 0.5;

/// 讀進來的一張照片或一支影片。用在好幾個地方時共用同一份。
pub struct Media {
    pub path: Arc<PathBuf>,
    pub name: String,
    pub size: Size,
    pub taken: Option<Taken>,
    pub thumbnail: eframe::egui::TextureHandle,
    /// 影片才有。
    pub video: Option<Info>,
}

/// 軌道上的片段各有一個代號，換了順序、分割或復原之後仍然認得。
pub fn new_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// 主畫面上的一個片段。
#[derive(Clone)]
pub struct Item {
    pub id: u64,
    pub media: Arc<Media>,
    pub shot: Shot,
}

/// 疊在主畫面上的子畫面。
#[derive(Clone)]
pub struct Cover {
    pub id: u64,
    pub media: Arc<Media>,
    pub layer: Layer,
}

/// 音樂軌上的一段。
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub id: u64,
    pub sound: Sound,
    /// 對應素材庫的歌曲與片段代號；不是從那裡來的就是 None。只在這台電腦有意義，不存進專案檔。
    pub library: Option<(String, String)>,
}

// 代號相同就一定是同一份素材，不必比對。
impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.shot == other.shot
    }
}

impl PartialEq for Cover {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.layer == other.layer
    }
}

impl Item {
    pub fn new(media: Arc<Media>, shot: Shot) -> Self {
        Self { id: new_id(), media, shot }
    }

    /// 有主體圓，而且信心夠高或已經有人確認過；不對齊主體的不需要圓。
    pub fn is_sure(&self) -> bool {
        self.shot.whole || self.shot.found.is_some_and(|found| found.confidence >= CONFIDENT)
    }

    pub fn needs_review(&self) -> bool {
        !self.shot.skip && !self.is_sure()
    }

    /// 對齊用的主體圓；整張放進畫面的沒有。
    pub fn subject(&self) -> Option<Circle> {
        self.shot.found.map(|found| found.circle).filter(|_| !self.shot.whole)
    }
}

impl Cover {
    pub fn new(media: Arc<Media>, layer: Layer) -> Self {
        Self { id: new_id(), media, layer }
    }

    pub fn end(&self) -> f64 {
        self.layer.at + self.layer.length
    }
}

impl Song {
    pub fn new(sound: Sound, library: Option<(String, String)>) -> Self {
        Self { id: new_id(), sound, library }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Document {
    pub items: Vec<Item>,
    pub covers: Vec<Cover>,
    pub songs: Vec<Song>,
    /// 軌道上的片段以外的全部設定，連同文字。
    pub setup: Setup,
}

/// 主畫面排好的時間。
#[derive(Clone, Default)]
pub struct Plan {
    pub score: Score,
    /// 完全排不出來的原因，例如略過太多拍。
    pub error: Option<String>,
    /// 要輸出的片段依序是第幾個；前面的在 score.spans，放不下的在 score.rest。
    order: Vec<usize>,
}

impl Plan {
    /// 成品的長度。
    pub fn total(&self) -> f64 {
        self.score.total()
    }

    /// 每個片段是第幾個、什麼時候、會不會輸出。
    pub fn places(&self) -> impl Iterator<Item = (usize, &Span, bool)> {
        let spans = self.score.spans.iter().map(|span| (span, true));
        let spans = spans.chain(self.score.rest.iter().map(|span| (span, false)));
        self.order.iter().zip(spans).map(|(&index, (span, used))| (index, span, used))
    }

    /// 第 index 個片段的時間；標了不輸出的沒有。
    pub fn span(&self, index: usize) -> Option<(Span, bool)> {
        self.places().find(|(place, ..)| *place == index).map(|(_, span, used)| (span.clone(), used))
    }

    /// 時間表上第 place 段是第幾個片段。
    pub fn item(&self, place: usize) -> Option<usize> {
        self.order.get(place).copied()
    }

    /// 這時候畫面上是第幾個片段。
    pub fn item_at(&self, time: f64) -> Option<usize> {
        let place = self.score.spans.partition_point(|span| span.end <= time + 1e-6);
        self.order.get(place.min(self.score.spans.len().checked_sub(1)?)).copied()
    }

    /// 音樂放完之後的 time 這時候，輪到哪個放不下的片段。
    pub fn left_over_at(&self, time: f64) -> Option<usize> {
        let here = |span: &Span| (span.start - 1e-6..span.end - 1e-6).contains(&time);
        self.places().find(|(_, span, used)| !used && here(span)).map(|(index, ..)| index)
    }
}

impl Document {
    pub fn to_project(&self) -> Project {
        Project {
            setup: self.setup.clone(),
            shots: self.items.iter().map(|item| item.shot.clone()).collect(),
            layers: self.covers.iter().map(|cover| cover.layer.clone()).collect(),
            sounds: self.songs.iter().map(|song| song.sound.clone()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.covers.is_empty() && self.songs.is_empty() && self.setup.texts.titles.is_empty()
    }

    /// 這份作品用到的所有檔案。
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        let items = self.items.iter().map(|item| &item.shot.path);
        let covers = self.covers.iter().map(|cover| &cover.layer.path);
        items.chain(covers).chain(self.songs.iter().map(|song| &song.sound.path))
    }

    /// 主體半徑通常佔照片短邊的多少，點選定位時拿來當參考。
    pub fn usual_radius(&self) -> Option<f64> {
        let mut shares: Vec<f64> = self
            .items
            .iter()
            .filter_map(|item| {
                let Size { width, height } = item.media.size;
                Some(item.subject()?.radius / f64::from(width.min(height)))
            })
            .collect();
        shares.sort_by(f64::total_cmp);
        shares.get(shares.len() / 2).copied()
    }

    pub fn active(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| !item.shot.skip)
    }

    fn short(&self) -> f64 {
        f64::from(self.setup.canvas.width.min(self.setup.canvas.height))
    }

    pub fn target_pixels(&self) -> Circle {
        self.setup.target_pixels()
    }

    pub fn set_target_pixels(&mut self, target: Circle) {
        self.setup.target = Circle {
            x: target.x / f64::from(self.setup.canvas.width),
            y: target.y / f64::from(self.setup.canvas.height),
            radius: target.radius / self.short(),
        };
    }

    pub fn date_text(&self, item: &Item) -> String {
        self.setup.date_text(item.media.taken)
    }

    // ------------------------------------------------------------ 時間

    pub fn plan(&self) -> Plan {
        let order: Vec<usize> = (0..self.items.len()).filter(|&index| !self.items[index].shot.skip).collect();
        let shots: Vec<&Shot> = order.iter().map(|&index| &self.items[index].shot).collect();
        let rhythm = self.setup.rhythm(self.songs.iter().map(|song| &song.sound));
        match self.setup.arrange(&shots, rhythm.as_ref()) {
            Ok(score) => Plan { score, error: None, order },
            Err(error) => Plan { score: self.setup.unplaced(&shots, rhythm.as_ref()), error: Some(error), order },
        }
    }

    /// 輸出工作。規則和命令列共用，見 [`mirrorbeat::job`]。
    pub fn job(&self, fast: bool) -> Result<Job, String> {
        if self.songs.iter().any(|song| self.guides(song) && !song.sound.pulse.as_ref().is_some_and(Pulse::is_current)) {
            return Err("音樂的拍點還在分析，等時間軸上的「分析拍點中…」消失之後再輸出一次".into());
        }
        let taken: HashMap<&PathBuf, Taken> =
            self.items.iter().filter_map(|item| Some((&item.shot.path, item.media.taken?))).collect();
        self.to_project().job(fast, &|shot| taken.get(&shot.path).copied())
    }

    /// 照片是不是跟著這一段音樂換。
    pub fn guides(&self, song: &Song) -> bool {
        self.setup.guides(&song.sound)
    }

    /// 一共有幾條音樂軌。
    pub fn music_tracks(&self) -> u32 {
        self.songs.iter().map(|song| song.sound.track + 1).max().unwrap_or(0)
    }

    /// 照片改成只跟著第 track 條音樂軌的節拍；None 是全部的音樂。
    pub fn set_beat_track(&mut self, track: Option<u32>) {
        let before = self.bpm();
        let synced = self.is_synced();
        self.setup.beat_track = track;
        if let Some(track) = track {
            // 那一軌的音樂全都關著的話，選了也沒有拍點可以跟。
            if !self.songs.iter().any(|song| self.guides(song)) {
                self.songs.iter_mut().filter(|song| song.sound.track == track).for_each(|song| song.sound.leads = true);
            }
        }
        if synced && self.bpm() != before {
            self.sync_step();
        }
    }

    /// 主要的音樂：最早開始、照片跟著它換的那一首；都沒有的話就是最早的一段。
    pub fn main_song(&self) -> Option<&Song> {
        self.songs.iter().min_by(|first, second| {
            (!self.guides(first)).cmp(&!self.guides(second)).then(first.sound.at.total_cmp(&second.sound.at))
        })
    }

    /// time 這時候照片跟著哪一首：先開始的那首還沒放完就聽它的，空檔則沿用前一首。
    pub fn song_at(&self, time: f64) -> Option<&Song> {
        let started = || self.songs.iter().filter(|song| self.guides(song) && song.sound.at <= time + 1e-6);
        let playing = started().filter(|song| time < song.sound.end());
        let playing = playing.min_by(|first, second| first.sound.at.total_cmp(&second.sound.at));
        let before = || started().max_by(|first, second| first.sound.end().total_cmp(&second.sound.end()));
        playing.or_else(before).or_else(|| self.main_song())
    }

    /// 主要音樂的速度。
    pub fn bpm(&self) -> Option<f64> {
        self.main_song()?.sound.pulse.as_ref().map(|pulse| pulse.bpm)
    }

    /// 用了速度是 bpm 的音樂之後，一個接一個放的話，每個片段放完的時刻。target 是要換掉的那一段，None 是新增一段。
    /// 不知道 bpm 就看目前的音樂；拍點對齊要知道一拍多長，都沒有就是空的。
    pub fn photo_ends(&self, bpm: Option<f64>, target: Option<u64>) -> Vec<f64> {
        let base = f64::from(self.setup.beats_per_photo.max(1));
        let old = self.bpm();
        // 成為主要的音樂而且速度不同時，每張的秒數會跟著重算，見 sync_step。
        let is_main = old.is_none() || (target.is_some() && target == self.main_song().map(|song| song.id));
        let step = bpm.filter(|_| is_main && bpm != old).map_or(self.setup.step, |bpm| self.step_for(bpm));
        let beat = match bpm.or(old) {
            _ if self.setup.uniform => step / base,
            Some(bpm) => 60.0 / bpm,
            None => return Vec::new(),
        };
        let mut end = 0.0;
        let next = |item: &Item| {
            let hold = f64::from(item.shot.hold);
            let rest = item.shot.footage.map(|footage| footage.rest());
            end += match (item.shot.seconds, rest) {
                (Some(seconds), _) => seconds,
                (None, Some(rest)) if hold == 0.0 && !self.setup.uniform => (rest / beat).floor().max(1.0) * beat,
                (None, rest) => (beat * if hold == 0.0 { base } else { hold }).min(rest.unwrap_or(f64::MAX)),
            };
            end
        };
        self.active().map(next).collect()
    }

    /// 由 BPM 與每張幾拍推出的每張秒數；沒有分析過的音樂就算不出來。
    pub fn beat_step(&self) -> Option<f64> {
        self.bpm().map(|bpm| self.step_for(bpm))
    }

    /// 每張的秒數還是照 BPM 算出來的，沒有自己輸入過；還不知道 BPM 也算。
    pub fn is_synced(&self) -> bool {
        self.beat_step().is_none_or(|step| (step - self.setup.step).abs() < 0.0005)
    }

    /// 每張的秒數改成照 BPM 算。
    pub fn sync_step(&mut self) {
        self.setup.step = self.beat_step().unwrap_or(self.setup.step);
    }

    fn step_for(&self, bpm: f64) -> f64 {
        let step = 60.0 / bpm * f64::from(self.setup.beats_per_photo);
        ((step * 1000.0).round() / 1000.0).clamp(0.05, 10.0)
    }

    /// 主畫面的每個片段都改回同樣的長度，不留自己的拍數與秒數。
    pub fn even_out(&mut self) {
        for item in &mut self.items {
            (item.shot.hold, item.shot.seconds) = (0, None);
        }
    }

    /// 每個片段都固定成現在的拍數。「鋪滿整首」時改了其中一個，其他的才不會跟著變。回傳有沒有取消鋪滿。
    pub fn fix_holds(&mut self, plan: &Plan) -> bool {
        // 沒有拍點可以跟時本來就沒有鋪滿，以後加了音樂再鋪。
        if !self.setup.fit || self.setup.uniform || !plan.score.follows {
            return false;
        }
        let holds = plan.score.holds();
        for ((index, _, used), hold) in plan.places().zip(holds) {
            let shot = &mut self.items[index].shot;
            if used && shot.seconds.is_none() {
                shot.hold = hold.min(MAX_HOLD);
            }
        }
        self.setup.fit = false;
        true
    }

    // ------------------------------------------------------------ 畫面

    /// 每張已定位照片的縮放倍率；1.0 是原始像素。
    pub fn scales(&self) -> impl Iterator<Item = f64> + '_ {
        let radius = self.target_pixels().radius;
        self.active().filter_map(Item::subject).map(move |subject| radius / subject.radius)
    }

    /// 維持構圖，讓主體最大的那張剛好 100% 的畫布；沒有任何一張會被縮小。
    /// 主體很小時最短邊停在 MIN_SIDE，這時主體會比 100% 大一點。
    pub fn native_canvas(&self) -> Option<Size> {
        let largest = self.active().filter_map(Item::subject).map(|subject| subject.radius).fold(0.0, f64::max);
        let shortest = f64::from(self.setup.canvas.width.min(self.setup.canvas.height));
        let scale = (largest / self.target_pixels().radius).max(f64::from(MIN_SIDE) / shortest);
        let side = |length: u32| (f64::from(length) * scale / 2.0).ceil() as u32 * 2;
        (largest > 0.0).then(|| Size {
            width: side(self.setup.canvas.width),
            height: side(self.setup.canvas.height),
        })
    }

    pub fn sort_by_time(&mut self) {
        self.items.sort_by_cached_key(|item| {
            let time = item.media.taken.map_or(chrono::NaiveDateTime::MAX, |(time, _)| time);
            (time, item.media.name.to_lowercase())
        });
    }

    // ------------------------------------------------------------ 軌道

    /// 從第 wanted 條音樂軌往下，第一條在這段時間空著的。except 是正在搬動的那一段。
    pub fn free_music_track(&self, wanted: u32, (start, end): (f64, f64), except: Option<u64>) -> u32 {
        let songs = self.songs.iter().filter(|song| Some(song.id) != except);
        free(songs.map(|song| (song.sound.track, song.sound.at, song.sound.end())), wanted, start, end)
    }

    /// 從第 wanted 條子畫面軌往上，第一條在這段時間空著的。
    pub fn free_cover_track(&self, wanted: u32, (start, end): (f64, f64), except: Option<u64>) -> u32 {
        let covers = self.covers.iter().filter(|cover| Some(cover.id) != except);
        free(covers.map(|cover| (cover.layer.track, cover.layer.at, cover.end())), wanted, start, end)
    }

    /// 換上搬動之後的一段音樂。source 是搬動之前的節拍來源；那一軌只有這一段的話，換了軌道也還是跟著它。
    pub fn place_song(&mut self, id: u64, sound: Sound, from: u32, source: Option<u32>) {
        let alone = !self.songs.iter().any(|song| song.id != id && song.sound.track == from);
        self.setup.beat_track = if source == Some(from) && alone { Some(sound.track) } else { source };
        if let Some(song) = self.song_mut(id) {
            song.sound = sound;
        }
    }

    /// 拿掉中間空著的軌道。
    pub fn close_gaps(&mut self) {
        let used: HashSet<u32> = self.songs.iter().map(|song| song.sound.track).collect();
        // 節拍來源跟著換編號；那一軌的音樂都刪掉了，就回到全部的音樂。
        let source = self.setup.beat_track.filter(|track| used.contains(track));
        self.setup.beat_track = source.map(|source| (0..source).filter(|track| used.contains(track)).count() as u32);
        for song in &mut self.songs {
            song.sound.track = (0..song.sound.track).filter(|track| used.contains(track)).count() as u32;
        }
        let used: HashSet<u32> = self.covers.iter().map(|cover| cover.layer.track).collect();
        for cover in &mut self.covers {
            cover.layer.track = (0..cover.layer.track).filter(|track| used.contains(track)).count() as u32;
        }
    }

    pub fn item_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.id == id)
    }

    pub fn cover(&self, id: u64) -> Option<&Cover> {
        self.covers.iter().find(|cover| cover.id == id)
    }

    pub fn cover_mut(&mut self, id: u64) -> Option<&mut Cover> {
        self.covers.iter_mut().find(|cover| cover.id == id)
    }

    pub fn song(&self, id: u64) -> Option<&Song> {
        self.songs.iter().find(|song| song.id == id)
    }

    pub fn song_mut(&mut self, id: u64) -> Option<&mut Song> {
        self.songs.iter_mut().find(|song| song.id == id)
    }

    pub fn titles_mut(&mut self) -> &mut Vec<Title> {
        &mut self.setup.texts.titles
    }
}

/// 第一條在 start 到 end 之間空著的軌道，從 wanted 開始找。
fn free(taken: impl Iterator<Item = (u32, f64, f64)>, wanted: u32, start: f64, end: f64) -> u32 {
    const TOUCH: f64 = 1e-6; // 頭尾剛好相接不算重疊。
    let busy: HashSet<u32> = taken
        .filter(|&(_, from, to)| from < end - TOUCH && to > start + TOUCH)
        .map(|(track, ..)| track)
        .collect();
    (wanted..).find(|track| !busy.contains(track)).unwrap_or(wanted)
}

/// 輸出畫布最短的邊長。
pub const MIN_SIDE: u32 = 64;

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

    /// 上一次停下來的樣子，也就是正在進行的這次編輯之前。
    pub fn settled(&self) -> &Document {
        &self.settled
    }

    /// 這個樣子已經停下來，算完成一步。
    pub fn is_settled(&self, document: &Document) -> bool {
        self.settled == *document
    }

    /// 每一份紀錄。只用來更新不算編輯的事，例如檔案換了位置、拍點分析好了。
    pub fn documents_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.undo.iter_mut().chain(&mut self.redo).chain([&mut self.settled, &mut self.seen])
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

    /// 現在按復原會退回哪件事。還沒算完成一步的編輯也算，因為按下去時它會先成為一步。
    pub fn undo_name(&self, document: &Document) -> Option<&'static str> {
        if !self.is_settled(document) {
            return Some(describe(&self.settled, document));
        }
        self.undo.last().map(|before| describe(before, &self.settled))
    }

    pub fn redo_name(&self, document: &Document) -> Option<&'static str> {
        self.redo.last().filter(|_| self.is_settled(document)).map(|after| describe(&self.settled, after))
    }

    pub fn undo(&mut self, document: &mut Document) -> Option<&'static str> {
        self.commit(document);
        let name = self.undo_name(document)?;
        let before = self.undo.pop()?;
        self.redo.push(std::mem::replace(&mut self.settled, before));
        self.apply(document);
        Some(name)
    }

    pub fn redo(&mut self, document: &mut Document) -> Option<&'static str> {
        self.commit(document);
        let name = self.redo_name(document)?;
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

/// 其中一段在原地變短，而且多出來的那段剛好接在它後面，就是分割出來的。每一段是名稱、開始與結束。
fn is_split<T: PartialEq>(before: &[(T, f64, f64)], after: &[(T, f64, f64)]) -> bool {
    const TOUCH: f64 = 1e-6;
    let cut = |(name, at, end): &(T, f64, f64)| {
        let shorter = before.iter().any(|old| old.0 == *name && old.1 == *at && old.2 > *end + TOUCH);
        shorter && after.iter().any(|next| next.0 == *name && (next.1 - end).abs() < TOUCH)
    };
    before.len() + 1 == after.len() && after.iter().any(cut)
}

/// 兩個狀態之間做了什麼，給按鈕提示與狀態列用。
fn describe(before: &Document, after: &Document) -> &'static str {
    /// 數量變多、變少或不變時的名稱。
    fn counted(before: usize, after: usize, names: [&'static str; 2]) -> Option<&'static str> {
        match after.cmp(&before) {
            std::cmp::Ordering::Greater => Some(names[0]),
            std::cmp::Ordering::Less => Some(names[1]),
            std::cmp::Ordering::Equal => None,
        }
    }
    let (old, new) = (&before.setup, &after.setup);
    // 在主畫面與子畫面之間搬動時兩邊都變了，要最先看。
    let moved = before.covers.len() != after.covers.len() && before.items.len() != after.items.len();
    if moved {
        return if after.covers.len() > before.covers.len() { "移到子畫面" } else { "移到主畫面" };
    }
    let known = |item: &&Item| before.items.iter().any(|other| other.id == item.id);
    let fresh = after.items.iter().find(|item| !known(item));
    if before.items.len() + 1 == after.items.len()
        && fresh.is_some_and(|item| before.items.iter().any(|other| Arc::ptr_eq(&other.media, &item.media)))
    {
        return "分割片段";
    }
    if let Some(name) = counted(before.items.len(), after.items.len(), ["加入照片與影片", "移除片段"]) {
        return name;
    }
    if before.items != after.items {
        let pairs = || before.items.iter().zip(&after.items);
        return if !pairs().all(|(a, b)| a.id == b.id) {
            "調整順序"
        } else if pairs().any(|(a, b)| a.shot.found != b.shot.found) {
            "主體定位"
        } else if pairs().any(|(a, b)| (a.shot.hold, a.shot.seconds) != (b.shot.hold, b.shot.seconds)) {
            "片段長度"
        } else {
            "片段設定"
        };
    }
    let covers = |document: &Document| -> Vec<_> {
        document.covers.iter().map(|cover| (cover.layer.path.clone(), cover.layer.at, cover.end())).collect()
    };
    let songs = |document: &Document| -> Vec<_> {
        document.songs.iter().map(|song| (song.sound.path.clone(), song.sound.at, song.sound.end())).collect()
    };
    // 一直顯示到結尾的標題沒有結束的時間。
    let titles = |document: &Document| -> Vec<_> {
        let end = |title: &Title| if title.seconds > 0.0 { title.at + title.seconds } else { f64::INFINITY };
        document.setup.texts.titles.iter().map(|title| (title.text.clone(), title.at, end(title))).collect()
    };
    if is_split(&covers(before), &covers(after)) {
        return "分割子畫面";
    } else if is_split(&songs(before), &songs(after)) {
        return "分割音樂";
    } else if is_split(&titles(before), &titles(after)) {
        return "分割標題";
    }
    if let Some(name) = counted(before.covers.len(), after.covers.len(), ["加入子畫面", "移除子畫面"]) {
        return name;
    }
    if let Some(name) = counted(before.songs.len(), after.songs.len(), ["加入音樂", "移除音樂"]) {
        return name;
    }
    if let Some(name) = counted(old.texts.titles.len(), new.texts.titles.len(), ["加入標題", "移除標題"]) {
        return name;
    }
    let tracks = |document: &Document| document.songs.iter().map(|song| song.sound.track).collect::<Vec<_>>();
    if before.covers != after.covers {
        "調整子畫面"
    } else if old.beat_track != new.beat_track && tracks(before) == tracks(after) {
        "節拍來源"
    } else if before.songs != after.songs {
        "音樂"
    } else if old.target != new.target {
        "成品中的主體位置與大小"
    } else if old.texts != new.texts {
        "文字"
    } else if old.effects != new.effects {
        "節拍效果與轉場"
    } else if (old.fade_on, old.fade) != (new.fade_on, new.fade) {
        "音樂淡入淡出"
    } else if (old.canvas, old.fill, old.fps, old.crf) != (new.canvas, new.fill, new.fps, new.crf) {
        "輸出設定"
    } else {
        "剪輯設定"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(track: u32, at: f64, bpm: f64) -> Song {
        let beats: Vec<f64> = (0..20).map(|beat| f64::from(beat) * 60.0 / bpm).collect();
        let pulse = Pulse { bpm, beats: beats.into(), covers: (0.0, 5.0), version: mirrorbeat::beats::VERSION };
        let sound = Sound::new(format!("{bpm}"), "song.wav".into(), (0.0, 5.0));
        Song::new(Sound { track, at, pulse: Some(pulse), ..sound }, None)
    }

    #[test]
    fn the_source_of_the_beats_follows_its_only_song() {
        let mut document = Document { songs: vec![song(0, 0.0, 120.0), song(1, 0.0, 80.0)], ..Document::default() };
        document.set_beat_track(Some(1));
        let id = document.songs[1].id;
        let moved = |track| Sound { track, ..song(0, 0.0, 80.0).sound };
        // 拖到第 3 軌又拖回來，每一步都從一開始的樣子算起。
        for (track, expected) in [(2, 2), (0, 0), (1, 1), (2, 2)] {
            document.place_song(id, moved(track), 1, Some(1));
            assert_eq!(document.setup.beat_track, Some(expected));
        }
        document.close_gaps();
        assert_eq!((document.setup.beat_track, document.songs[1].sound.track), (Some(1), 1));
        // 那一軌還有別首就留在原地。
        document.songs.push(song(1, 6.0, 80.0));
        document.place_song(id, moved(2), 1, Some(1));
        assert_eq!(document.setup.beat_track, Some(1));
        document.setup.beat_track = None;
        document.place_song(id, moved(0), 2, None);
        assert_eq!(document.setup.beat_track, None);
    }

    #[test]
    fn choosing_a_track_makes_its_beats_usable() {
        let mut document = Document { songs: vec![song(0, 0.0, 120.0), song(1, 0.0, 80.0)], ..Document::default() };
        document.sync_step();
        document.songs[1].sound.leads = false;
        document.set_beat_track(Some(1));
        assert!(document.songs[1].sound.leads, "關著的話選了也沒有拍點");
        assert_eq!((document.bpm(), document.setup.step), (Some(80.0), 1.5), "每張的秒數照新的速度");
        // 自己輸入過的秒數要留著。
        document.setup.step = 0.7;
        document.set_beat_track(None);
        assert_eq!((document.bpm(), document.setup.step), (Some(120.0), 0.7));
    }
}
