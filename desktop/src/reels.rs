//! 影片的即時預覽。介面每一格登記現在看得到與接下來會用到的影片，畫面在背景解好了再來拿。
//!
//! 播放時往前多解一小段，剪接點之後的影片也先打開，才不會停頓；拉動播放頭時只解最新的位置，
//! 好了之前先顯示最接近的一格。解碼的工作由 [`LANES`] 條執行緒分擔，每條最多開一個 FFmpeg；
//! 該由誰讀哪裡都在 [`State::plan`] 決定。放掉 [`Reels`]，全部的 FFmpeg 就跟著結束。

#[cfg(test)]
mod tests;

use eframe::egui;
use mirrorbeat::{
    alignment::Size,
    ffmpeg::Stopper,
    video::{Info, Reader},
    CANCELLED,
};
use std::{
    collections::BTreeMap,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// 同時最多開幾支影片。4K 的影片每支要用掉五百多 MB 記憶體。
const LANES: usize = 4;
/// 往前準備幾秒的畫面，與每支影片最多為此用掉多少記憶體。
const AHEAD: f64 = 0.4;
const AHEAD_BYTES: usize = 40 << 20;
/// 看過的畫面總共留這麼多，往回拉的時候不必重新解碼。
const KEEP_BYTES: usize = 256 << 20;
/// 還差不到這麼多秒就繼續往下讀，比重新開檔快。
const SKIP: f64 = 0.8;
/// 往回拉時從更早的地方讀起，接下來要看的幾格就都有了。
const BACK: f64 = 0.3;
/// 播放中才開檔時從稍後的地方讀起，第一格出來時剛好趕上播放頭；最多晚這麼多秒。
const LATE: f64 = 1.2;
/// 停這麼久才算停下來，開始準備完全準確的一格與後面的畫面。
const SETTLED: Duration = Duration::from_millis(120);
/// 用不到的影片先留著，可能馬上又要看。
const UNUSED: Duration = Duration::from_millis(1500);
/// 停著不動這麼久就放開檔案，使用者才能搬動或改名。
const RESTING: Duration = Duration::from_secs(10);

/// 想看的一個畫面。
#[derive(Clone, PartialEq)]
pub struct Want {
    pub path: Arc<PathBuf>,
    pub info: Info,
    /// 影片裡的第幾秒。
    pub time: f64,
    pub playing: bool,
    pub size: Size,
    /// 專案每秒幾格，影片的格數更多時就不必每一格都解。
    pub rate: u32,
}

pub struct Reels {
    shared: Arc<Shared>,
    lanes: Vec<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    context: egui::Context,
}

impl Reels {
    pub fn new(context: egui::Context) -> Self {
        let state = Mutex::new(State::new(Instant::now()));
        let shared = Shared { state, changed: Condvar::new(), context };
        Self { shared: Arc::new(shared), lanes: Vec::new() }
    }

    /// 登記現在想要的全部畫面，依重要性排列。接下來會出現的影片也列進來，playing 是 false，
    /// time 是它的第一個時刻。
    pub fn want(&mut self, program: Option<&Path>, wanted: Vec<Want>) {
        if self.lanes.is_empty() {
            if wanted.is_empty() {
                return;
            }
            let lane = |me| {
                let shared = self.shared.clone();
                thread::spawn(move || shared.work(me))
            };
            self.lanes = (0..LANES).map(lane).collect();
        }
        let mut state = self.shared.lock();
        if state.program.as_deref() != program {
            state.program = program.map(Path::to_path_buf);
            state.films.iter_mut().for_each(|film| film.trouble = None);
        }
        state.aim(&wanted, Instant::now());
        drop(state);
        self.shared.changed.notify_all();
    }

    /// 那個時刻的畫面；還沒解好就是同一支影片最接近的一格。畫面沒有換時是同一個 Arc。
    pub fn get(&self, want: &Want) -> Option<Arc<Vec<u8>>> {
        let mut state = self.shared.lock();
        state.clock += 1;
        let State { films, clock, .. } = &mut *state;
        let film = films.iter_mut().find(|film| film.shows(want))?;
        let index = film.best(film.place(want.time), want.playing)?;
        let picture = film.pictures.get_mut(&index)?;
        picture.used = *clock;
        Some(picture.pixels.clone())
    }

    /// 畫面讀不出來的原因。過一會兒會自己再試。
    pub fn problem(&self, want: &Want) -> Option<String> {
        let state = self.shared.lock();
        let film = state.films.iter().find(|film| film.shows(want))?;
        Some(film.trouble.as_ref()?.error.clone())
    }

    /// 關閉專案時：立刻停止解碼並放開所有檔案與記憶體。
    pub fn clear(&mut self) {
        let mut state = self.shared.lock();
        state.targets.clear();
        let films = std::mem::take(&mut state.films);
        state.stop(|_| true);
        drop(state);
        self.shared.changed.notify_all();
        drop(films);
    }
}

impl Drop for Reels {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.closed = true;
        state.stop(|_| true);
        drop(state);
        self.shared.changed.notify_all();
        for lane in self.lanes.drain(..) {
            let _ = lane.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn work(&self, me: usize) {
        let mut reader: Option<Reader> = None;
        loop {
            let mut state = self.lock();
            let step = loop {
                match state.plan(me, Instant::now()) {
                    Step::Rest(None) => state = self.changed.wait(state).unwrap_or_else(|error| error.into_inner()),
                    Step::Rest(Some(until)) => {
                        let rest = until.saturating_duration_since(Instant::now());
                        let woken = self.changed.wait_timeout(state, rest);
                        state = woken.unwrap_or_else(|error| error.into_inner()).0;
                    }
                    step => break step,
                }
            };
            drop(state);
            // 這一條剛剛接下或放下了工作，其他條要重新分配。
            self.changed.notify_all();
            // 以下都可能要等 FFmpeg，不能鎖著狀態，介面才不會停住。
            let mut pixels = Vec::new();
            let result = match step {
                Step::End => return,
                Step::Close | Step::Rest(_) => {
                    reader = None;
                    continue;
                }
                Step::Open(order) => {
                    drop(reader.take());
                    let Order { program, path, info, first, step, size } = &*order;
                    match Reader::open_frames(program, path, info, *first, *step, *size) {
                        Ok(opened) => {
                            let mut state = self.lock();
                            state.lanes[me].stopper = Some(opened.stopper());
                            state.lanes[me].busy = false;
                            reader = Some(opened);
                            continue;
                        }
                        Err(error) => Err(error),
                    }
                }
                Step::Read => {
                    let read = || reader.as_mut().map_or(Ok(false), |reader| reader.next(&mut pixels));
                    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err("處理畫面時發生未預期的錯誤".into()))
                }
            };
            let mut state = self.lock();
            let news = state.finish(me, result, pixels, Instant::now());
            let ended = state.lanes[me].film.is_none();
            let old = state.forget();
            drop(state);
            self.changed.notify_all();
            if news {
                self.context.request_repaint();
            }
            if ended {
                reader = None;
            }
            drop(old);
        }
    }
}

/// 一條執行緒接下來要做的事。
enum Step {
    /// 等到有變化，或等到那個時刻。
    Rest(Option<Instant>),
    Open(Box<Order>),
    Read,
    Close,
    End,
}

struct Order {
    program: PathBuf,
    path: Arc<PathBuf>,
    info: Info,
    first: i64,
    step: u32,
    size: Size,
}

struct State {
    program: Option<PathBuf>,
    targets: Vec<Target>,
    films: Vec<Film>,
    lanes: [Lane; LANES],
    /// 每次使用都加一，用來找最久沒看的畫面。
    clock: u64,
    closed: bool,
    /// 一共開過幾次檔案。
    #[cfg(test)]
    opened: usize,
}

/// 現在要看的一個畫面，時間換算成第幾格。
#[derive(Clone)]
struct Target {
    film: u64,
    first: i64,
    /// 每隔幾格取一格。
    step: i64,
    /// 往前準備到哪一格。
    last: i64,
    playing: bool,
    backwards: bool,
    /// 什麼時候開始要看這一格。
    since: Instant,
}

impl Target {
    /// 播放頭已經停在這裡，要的是完全準確的一格；還在拉動時差不到專案的一格就好。
    fn is_settled(&self, now: Instant) -> bool {
        !self.playing && now >= self.since + SETTLED
    }
}

/// 一支影片在某個大小的畫面，以第幾格為準。
struct Film {
    id: u64,
    path: Arc<PathBuf>,
    size: Size,
    known: Info,
    /// 實際用來開檔的資訊；顯示卡不能用時會和登記的不同。
    info: Info,
    pictures: BTreeMap<i64, Picture>,
    /// 從這一格起沒有畫面，至少是 1。
    end: i64,
    /// 檔案比說的短時，下一次往前找幾格；大於 1 表示還在找真正的結尾。
    back: i64,
    /// 開檔到第一格出來大約幾秒。
    opening: f64,
    trouble: Option<Trouble>,
}

struct Picture {
    pixels: Arc<Vec<u8>>,
    used: u64,
}

struct Trouble {
    error: String,
    wait: Duration,
    retry: Instant,
}

/// 一條執行緒的狀況。
struct Lane {
    /// 開著哪一支影片。
    film: Option<u64>,
    /// 下一次會讀到第幾格。
    next: i64,
    step: i64,
    /// 正在等 FFmpeg。
    busy: bool,
    /// 開檔之後還沒有讀到第一格。
    fresh: bool,
    stopper: Option<Stopper>,
    /// 上次有進展的時刻。
    used: Instant,
}

impl Lane {
    fn idle(now: Instant) -> Self {
        Self { film: None, next: 0, step: 1, busy: false, fresh: false, stopper: None, used: now }
    }
}

impl Film {
    fn new(id: u64, want: &Want) -> Self {
        let info = want.info.clone();
        Self {
            id,
            path: want.path.clone(),
            size: want.size,
            known: info.clone(),
            end: info.frame_at(info.last_moment()).max(0) + 1,
            info,
            pictures: BTreeMap::new(),
            back: 1,
            opening: 0.3,
            trouble: None,
        }
    }

    fn shows(&self, want: &Want) -> bool {
        self.path == want.path && self.size == want.size && self.known == want.info
    }

    fn bytes(&self) -> usize {
        self.size.width as usize * self.size.height as usize * 3
    }

    fn frames(&self, seconds: f64) -> i64 {
        (seconds * self.info.rate).ceil() as i64
    }

    /// 那個時刻是第幾格；超過結尾就是最後一格。
    fn place(&self, time: f64) -> i64 {
        self.info.frame_at(time).clamp(0, self.end - 1)
    }

    /// 目前最適合拿來顯示的是哪一格。播放中寧可晚一點，不能先看到後面的再跳回來。
    fn best(&self, index: i64, playing: bool) -> Option<i64> {
        let before = self.pictures.range(..=index).next_back().map(|(&found, _)| found);
        let after = self.pictures.range(index..).next().map(|(&found, _)| found);
        match (before, after) {
            (Some(before), Some(after)) if !playing && after - index < index - before => Some(after),
            (before, after) => before.or(after),
        }
    }
}

impl State {
    fn new(now: Instant) -> Self {
        Self {
            program: None,
            targets: Vec::new(),
            films: Vec::new(),
            lanes: std::array::from_fn(|_| Lane::idle(now)),
            clock: 0,
            closed: false,
            #[cfg(test)]
            opened: 0,
        }
    }

    fn film(&self, id: u64) -> Option<&Film> {
        self.films.iter().find(|film| film.id == id)
    }

    fn is_wanted(&self, film: Option<u64>) -> bool {
        self.targets.iter().any(|target| Some(target.film) == film)
    }

    /// 結束符合條件、正在執行的 FFmpeg；那一條會馬上發現並重新找工作。
    fn stop(&self, chosen: impl Fn(&Lane) -> bool) {
        for lane in self.lanes.iter().filter(|lane| chosen(lane)) {
            if let Some(stopper) = &lane.stopper {
                stopper.stop();
            }
        }
    }

    /// 換上新的目標。
    fn aim(&mut self, wanted: &[Want], now: Instant) {
        let before = std::mem::take(&mut self.targets);
        for (place, want) in wanted.iter().enumerate() {
            let known = self.films.iter().position(|film| film.shows(want));
            self.clock += 1;
            let index = known.unwrap_or_else(|| {
                self.films.push(Film::new(self.clock, want));
                self.films.len() - 1
            });
            let film = &mut self.films[index];
            let first = film.place(want.time);
            // 59.94 fps 的影片在 30 fps 的專案裡也是每兩格取一格。
            let step = ((film.info.rate / f64::from(want.rate.max(1)) + 0.05) as i64).max(1);
            let room = (AHEAD_BYTES / film.bytes().max(1)).max(2) as i64;
            let last = first + (film.frames(AHEAD) / step).clamp(2, room) * step;
            // 要看的畫面不管有沒有人來拿，都不能算成很久沒用。
            for (_, picture) in film.pictures.range_mut(first - step..=last) {
                picture.used = self.clock;
            }
            let mut target =
                Target { film: film.id, first, step, last, playing: want.playing, backwards: false, since: now };
            let is_same = |old: &&Target| old.film == film.id && old.first == first && old.playing == want.playing;
            if let Some(old) = before.iter().find(is_same) {
                (target.since, target.backwards) = (old.since, old.backwards);
            } else if let Some(old) = before.get(place).filter(|old| old.film == film.id && !old.playing) {
                target.backwards = first < old.first;
            }
            self.targets.push(target);
        }
        // 還在開檔、但已經沒有人要看的影片不必等它。
        self.stop(|lane| lane.fresh && !self.is_wanted(lane.film));
        let (targets, lanes) = (&self.targets, &self.lanes);
        self.films.retain(|film| {
            let is_open = lanes.iter().any(|lane| lane.film == Some(film.id));
            is_open || !film.pictures.is_empty() || targets.iter().any(|target| target.film == film.id)
        });
    }

    /// 這個目標目前要準備到哪一格；還在拉動時只要看到的那一格。
    fn horizon(&self, target: &Target, now: Instant) -> i64 {
        let last = if target.playing || target.is_settled(now) { target.last } else { target.first };
        self.film(target.film).map_or(last, |film| last.min(film.end - 1))
    }

    /// 從要看的那一格往後，第一個還沒有的畫面。
    fn missing(&self, target: &Target, now: Instant) -> Option<i64> {
        let film = self.film(target.film)?;
        if self.program.is_none() || film.trouble.as_ref().is_some_and(|trouble| now < trouble.retry) {
            return None;
        }
        let mut index = target.first.min(film.end - 1);
        if target.is_settled(now) && !film.pictures.contains_key(&index) {
            return Some(index);
        }
        while index <= self.horizon(target, now) {
            // 前後相差不到一步的畫面，在專案裡看起來就是同一格。
            match film.pictures.range(index - target.step + 1..=index).next_back() {
                Some((found, _)) => index = found + target.step,
                None => return Some(index),
            }
        }
        None
    }

    /// 這一條繼續讀下去，是不是很快就能讀到需要的畫面。
    fn reaches(&self, lane: &Lane, target: &Target, need: Option<i64>, now: Instant) -> bool {
        let Some(film) = self.film(target.film) else {
            return false;
        };
        if lane.film != Some(film.id) || lane.step != target.step {
            return false;
        }
        let Some(need) = need else {
            // 都準備好了，停在後面等的就是它。
            return (target.first..=target.last + target.step).contains(&lane.next);
        };
        let behind = need - lane.next;
        if target.playing {
            return (-film.frames(LATE)..=film.frames(SKIP)).contains(&behind);
        }
        let exact = target.is_settled(now) && need == target.first;
        (0..=film.frames(SKIP)).contains(&behind) && (!exact || behind % target.step == 0)
    }

    /// 正在開檔，第一格出來時還有人要看。
    fn is_opening(&self, lane: usize) -> bool {
        self.lanes[lane].fresh && self.is_wanted(self.lanes[lane].film)
    }

    /// 決定第 me 條接下來做什麼。每一條都用同一套規則、同一份狀態來算，不會搶同一件工作。
    fn plan(&mut self, me: usize, now: Instant) -> Step {
        if self.closed {
            return Step::End;
        }
        let needs: Vec<Option<i64>> = self.targets.iter().map(|target| self.missing(target, now)).collect();
        let mut servers = self.nearby(&needs, now);
        for (index, need) in needs.iter().enumerate() {
            let Some(need) = need.filter(|_| servers[index].is_none()) else {
                continue;
            };
            let Some(lane) = self.spare(index, &needs, &servers, now) else {
                continue;
            };
            if lane == me {
                return self.open(me, index, need, now);
            }
            for server in servers.iter_mut().filter(|server| **server == Some(lane)) {
                *server = None;
            }
            servers[index] = Some(lane);
        }

        let lane = &self.lanes[me];
        let settling = self.targets.iter().filter(|target| !target.playing).map(|target| target.since + SETTLED);
        let settling = settling.filter(|&moment| moment > now).min();
        let Some(id) = lane.film else {
            return Step::Rest(settling);
        };
        let mine = || self.targets.iter().zip(&servers).filter(|(_, server)| **server == Some(me));
        let searching = self.film(id).is_some_and(|film| film.back > 1);
        let more = mine().any(|(target, _)| searching || lane.next <= self.horizon(target, now));
        if more || self.is_opening(me) {
            self.lanes[me].busy = true;
            return Step::Read;
        }
        let until = lane.used + if mine().next().is_some() { RESTING } else { UNUSED };
        if until <= now || self.film(id).is_none() {
            self.lanes[me] = Lane::idle(now);
            return Step::Close;
        }
        Step::Rest(Some(settling.map_or(until, |moment| moment.min(until))))
    }

    /// 每個目標先交給已經讀到附近的那一條；沒有就是 None。
    fn nearby(&self, needs: &[Option<i64>], now: Instant) -> Vec<Option<usize>> {
        let mut servers: Vec<Option<usize>> = Vec::with_capacity(needs.len());
        for (target, &need) in self.targets.iter().zip(needs) {
            let near = |lane: &usize| self.reaches(&self.lanes[*lane], target, need, now);
            let next = |lane: &usize| self.lanes[*lane].next;
            let free = (0..LANES).filter(|lane| !servers.contains(&Some(*lane)));
            // 同一支影片切成兩段時，前一段讀下去就是後一段，不必另外再開一個。
            let shared = (0..LANES).filter(|lane| {
                need.is_some_and(|need| (0..=target.last - target.first).contains(&(need - next(lane))))
            });
            let server = free.filter(near).max_by_key(next).or_else(|| shared.filter(near).max_by_key(next));
            servers.push(server);
        }
        servers
    }

    /// 替第 index 個目標找一條可以重新開檔的。
    fn spare(&self, index: usize, needs: &[Option<i64>], servers: &[Option<usize>], now: Instant) -> Option<usize> {
        let target = &self.targets[index];
        let is_free = |lane: usize| !servers.contains(&Some(lane));
        let same = |lane: usize| self.lanes[lane].film == Some(target.film);
        let old = |lane: &usize| is_free(*lane) && self.is_opening(*lane) && same(*lane);
        if target.is_settled(now) {
            // 停下來之後，之前的位置就不必再等，處理器全部留給現在這一格。
            (0..LANES).filter(old).filter_map(|lane| self.lanes[lane].stopper.as_ref()).for_each(Stopper::stop);
        } else if (0..LANES).filter(old).count() >= 2 {
            return None; // 拉動時讓前面的先出來，畫面才會一直更新；它們好了之後再開最新的位置。
        }
        let rank = |lane: usize| {
            let Lane { film, busy, used, .. } = &self.lanes[lane];
            if *busy || self.is_opening(lane) {
                return None;
            }
            let order = match film {
                _ if !is_free(lane) => {
                    // 已經準備好、還沒輪到的影片可以讓出來，從最不重要的開始。
                    let mut serving = (0..servers.len()).rev().filter(|&other| servers[other] == Some(lane));
                    let last = serving.clone().next()?;
                    let is_idle = serving.all(|other| needs[other].is_none() && !self.targets[other].playing);
                    is_idle.then_some(3 + servers.len() - last)?
                }
                Some(film) if *film == target.film => 0, // 換個位置就好，不必多開一個。
                None => 1,
                Some(_) => 2,
            };
            Some((order, *used, lane))
        };
        (0..LANES).filter_map(rank).min().map(|(.., lane)| lane)
    }

    fn open(&mut self, me: usize, index: usize, need: i64, now: Instant) -> Step {
        let target = &self.targets[index];
        let (Some(film), Some(program)) = (self.film(target.film), self.program.clone()) else {
            return Step::Rest(None);
        };
        let first = if target.playing {
            need.max(target.first + film.frames(film.opening.min(LATE)))
        } else if target.backwards && !target.is_settled(now) {
            let back = (film.frames(BACK).min(need) / target.step) * target.step;
            need - back
        } else {
            need
        };
        let first = first.min(film.end - 1);
        let order = Order {
            program,
            path: film.path.clone(),
            info: film.info.clone(),
            first,
            step: target.step as u32,
            size: film.size,
        };
        let (film, step) = (Some(film.id), target.step);
        self.lanes[me] = Lane { film, next: first, step, busy: true, fresh: true, ..Lane::idle(now) };
        #[cfg(test)]
        {
            self.opened += 1;
        }
        Step::Open(Box::new(order))
    }

    /// 記下讀到的結果。回傳介面是不是有新的東西可以顯示。
    fn finish(&mut self, me: usize, result: Result<bool, String>, pixels: Vec<u8>, now: Instant) -> bool {
        let State { lanes, films, targets, clock, .. } = self;
        let lane = &mut lanes[me];
        let Some(film) = films.iter_mut().find(|film| Some(film.id) == lane.film) else {
            *lane = Lane::idle(now);
            return false;
        };
        let (index, fresh) = (lane.next, lane.fresh);
        let error = match result {
            Ok(true) => {
                if fresh {
                    // 估得太久會讓畫面白白停住，所以變快時馬上採用，變慢時只加一半。
                    let opening = (now - lane.used).as_secs_f64();
                    film.opening = opening.min((film.opening + opening) / 2.0);
                }
                (lane.next, lane.busy, lane.fresh, lane.used) = (index + lane.step, false, false, now);
                film.end = film.end.max(index + 1);
                film.trouble = None;
                // 已經有的不換掉，介面才不會以為畫面變了。
                film.pictures.entry(index).or_insert_with(|| Picture { pixels: Arc::new(pixels), used: *clock });
                let mut shown = targets.iter().filter(|target| target.film == film.id);
                return shown.any(|target| film.best(target.first.min(film.end - 1), target.playing) == Some(index));
            }
            Ok(false) if !fresh => {
                (film.end, film.back) = (film.end.min(index).max(1), 1);
                None
            }
            // 檔案比說的短：越找越前面，不能一格一格試；找到之後一直讀到真正的結尾。
            Ok(false) if index > 0 => {
                film.end = (index - film.back).max(1);
                film.back *= 4;
                None
            }
            Ok(false) => Some("影片裡沒有可以使用的畫面".into()),
            Err(error) if error == CANCELLED => None,
            Err(_) if fresh && film.info.avoid_graphics() => None, // 馬上改用處理器再試一次。
            Err(error) => Some(error),
        };
        *lane = Lane::idle(now);
        let Some(error) = error else {
            return false;
        };
        let wait = film.trouble.take().map_or(Duration::from_secs(2), |trouble| trouble.wait * 2);
        let wait = wait.min(Duration::from_secs(60));
        film.trouble = Some(Trouble { error, wait, retry: now + wait });
        true
    }

    /// 超過記憶體的上限時拿掉最久沒看的畫面。交給呼叫的人釋放，才不會鎖著狀態做。
    fn forget(&mut self) -> Vec<Arc<Vec<u8>>> {
        let mut old = Vec::new();
        let mut total: usize = self.films.iter().map(|film| film.pictures.len() * film.bytes()).sum();
        while total > KEEP_BYTES {
            let is_needed = |film: u64, index: i64| {
                let near = |target: &Target| (target.first - target.step..=target.last).contains(&index);
                self.targets.iter().any(|target| target.film == film && near(target))
            };
            let pictures = self.films.iter().enumerate().flat_map(|(place, film)| {
                let spare = film.pictures.iter().filter(|(&index, _)| !is_needed(film.id, index));
                spare.map(move |(&index, picture)| (picture.used, place, index))
            });
            let Some((_, place, index)) = pictures.min() else {
                break;
            };
            total -= self.films[place].bytes();
            old.extend(self.films[place].pictures.remove(&index).map(|picture| picture.pixels));
        }
        old
    }
}
