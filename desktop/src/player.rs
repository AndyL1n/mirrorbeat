//! 播放聲音，並回報目前聽到哪裡，畫面才能跟著走。[`Monitor`] 播放整部作品混好的聲音，[`Player`] 試聽
//! 一首歌的其中一段，底下是同一套。
//!
//! 位置以聽得到的為準：聲音交給系統之後還要排隊，畫面不能搶在前面。開啟喇叭時會指定排隊的長度，Windows 上
//! 約 43 毫秒，這部分算得準，誤差在 1 毫秒內。少數裝置不接受指定的長度，系統也沒有說它用多長，就以
//! [`UNKNOWN`] 計算：寧可畫面慢一點，也不要比聲音早。再往後的驅動程式與耳機要花多久系統沒有說，一般是 10 到
//! 20 毫秒，藍牙更久。

use mirrorbeat::mix::{Mix, Part, Wave, CHANNELS, RATE};
use rodio::{cpal::BufferSize, ChannelCount, DeviceSinkBuilder, MixerDeviceSink, SampleRate, Source};
use std::{
    mem,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

/// 一次混 10 毫秒。跳到別處時，新舊聲音也用這麼長的時間交替。
const BLOCK: usize = 480 * CHANNELS;
/// 喇叭一次拿 1 毫秒，位置就準到這麼細。
const STEP: usize = 48 * CHANNELS;

/// 不知道系統排隊多長時，當作這麼多秒。和一般情況下要求的長度相同。
const UNKNOWN: f64 = 0.05;

/// 接下來要交給喇叭的聲音。介面和喇叭在不同的執行緒，都會用到。
struct State {
    mix: Mix,
    /// 混好的 10 毫秒，前 used 個已經交出去。
    block: Vec<f32>,
    used: usize,
    /// block 的開頭是影片的第幾格。
    start: u64,
    /// 換掉之前原本要接著播的聲音，疊在新的上面慢慢退掉，才不會「啪」的一聲。
    tail: Vec<f32>,
    /// 聲音交出去之後，要幾秒才聽得到。
    delay: f64,
    /// 這次播放從這一刻開始計時。
    began: Instant,
    /// 聽到的位置比計時慢幾秒；從影片的中間開始播就是負的。
    lag: f64,
    /// 從影片的第幾秒開始播。還聽不到之前，位置就停在這裡。
    from: f64,
}

impl State {
    fn new(mix: Mix, from: f64, delay: f64) -> Self {
        let start = frame(from);
        // 從中間開始播，等於從沒有聲音換過來。
        let tail = vec![0.0; if start > 0 { BLOCK } else { 0 }];
        Self { mix, block: Vec::new(), used: 0, start, tail, delay, began: now(), lag: delay - from, from }
    }

    fn clock(&self) -> f64 {
        (now() - self.began).as_secs_f64()
    }

    /// 接下來要交出影片的第幾格。
    fn upcoming(&self) -> u64 {
        self.start + (self.used / CHANNELS) as u64
    }

    fn take(&mut self, out: &mut [f32; STEP]) {
        if self.used == self.block.len() {
            self.fill();
        }
        out.copy_from_slice(&self.block[self.used..][..STEP]);
        self.used += STEP;
        // 系統的緩衝補滿之後，最後交出去的這一格要等前面的全部播完才聽得到。
        let lag = self.clock() + self.delay - self.upcoming() as f64 / f64::from(RATE);
        // 緩衝還沒補滿，或是電腦忙、晚幾毫秒才來拿，算出來都會太慢，所以以最快的那次為準，只慢慢往回
        // 修正。慢了超過整個緩衝就是聲音真的斷過，直接照新的算。
        self.lag = if lag > self.lag + self.delay { lag } else { lag.min(self.lag + 2e-5) };
    }

    fn fill(&mut self) {
        self.start = self.upcoming();
        self.used = 0;
        self.block.resize(BLOCK, 0.0);
        self.mix.read(self.start, &mut self.block);
        for (index, (new, old)) in self.block.iter_mut().zip(self.tail.drain(..)).enumerate() {
            let share = (index / CHANNELS * CHANNELS) as f32 / BLOCK as f32;
            *new = old + (*new - old) * share;
        }
    }

    /// 收回還沒交出去的聲音，之後可以換內容或位置。原本接下來的 10 毫秒留在 tail。
    fn recall(&mut self) {
        if self.block.is_empty() {
            return; // 上次收回之後還沒交出新的聲音，聽得到的仍然是那時留下的。
        }
        self.start = self.upcoming();
        self.tail = self.block.split_off(self.used);
        let ready = self.tail.len();
        self.tail.resize(BLOCK, 0.0);
        self.mix.read(self.start + (ready / CHANNELS) as u64, &mut self.tail[ready..]);
        self.block.clear();
        self.used = 0;
    }

    /// 從同一個位置接著播 mix。換下來的還給呼叫的人，放開鎖之後再丟：釋放整首歌要時間，喇叭等不了。
    fn replace(&mut self, mix: Mix) -> Mix {
        self.recall();
        mem::replace(&mut self.mix, mix)
    }

    fn jump(&mut self, to: f64) {
        self.recall();
        self.start = frame(to);
        self.from = to;
        self.lag = self.clock() + self.delay - to;
    }

    /// 現在聽到影片的第幾秒。沒有喇叭，或喇叭中途被拔掉，就照時間繼續走。
    fn position(&self) -> f64 {
        (self.clock() - self.lag).max(self.from)
    }
}

fn frame(seconds: f64) -> u64 {
    (seconds * f64::from(RATE)).round() as u64
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> Instant {
    #[cfg(test)]
    return CLOCK.get();
    #[cfg(not(test))]
    Instant::now()
}

#[cfg(test)]
thread_local!(static CLOCK: std::cell::Cell<Instant> = std::cell::Cell::new(Instant::now()));

/// 測試裡的時間不會自己走，要用這個往前撥；正在播放的位置跟著動。每個測試各走各的。
#[cfg(test)]
pub fn advance(seconds: f64) {
    CLOCK.set(now() + Duration::from_secs_f64(seconds));
}

/// 喇叭需要聲音時從這裡拿。播完之後是靜音，不會結束。
struct Feed {
    state: Arc<Mutex<State>>,
    step: [f32; STEP],
    used: usize,
}

impl Feed {
    fn new(state: Arc<Mutex<State>>) -> Self {
        Self { state, step: [0.0; STEP], used: STEP }
    }
}

impl Iterator for Feed {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.used == STEP {
            lock(&self.state).take(&mut self.step);
            self.used = 0;
        }
        self.used += 1;
        Some(self.step[self.used - 1])
    }
}

impl Source for Feed {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(CHANNELS as u16).expect("固定為雙聲道")
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).expect("固定的取樣率")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// 開啟的喇叭，與聲音交出去之後要幾秒才聽得到。測試不能出聲，沒有 device，只走時間。
#[derive(Default)]
struct Speaker {
    device: Option<MixerDeviceSink>,
    delay: f64,
}

/// 裝置的緩衝裝得下幾秒的聲音。
fn queued(buffer: &BufferSize, rate: u32) -> f64 {
    match buffer {
        BufferSize::Fixed(frames) => f64::from(*frames) / f64::from(rate),
        BufferSize::Default => UNKNOWN,
    }
}

#[cfg(test)]
thread_local!(static BUFFER: std::cell::Cell<Option<BufferSize>> = const { std::cell::Cell::new(None) });

fn open() -> Result<Speaker, String> {
    #[cfg(test)]
    return Ok(Speaker { device: None, delay: BUFFER.get().map_or(0.0, |buffer| queued(&buffer, RATE)) });
    #[cfg(not(test))]
    open_device()
}

#[cfg_attr(test, allow(dead_code))]
fn open_device() -> Result<Speaker, String> {
    let mut device = DeviceSinkBuilder::open_default_sink().map_err(|error| format!("無法開啟喇叭：{error}"))?;
    device.log_on_drop(false);
    let delay = queued(device.config().buffer_size(), device.config().sample_rate().get());
    Ok(Speaker { device: Some(device), delay })
}

/// 正在播放的這一次。
struct Run {
    state: Arc<Mutex<State>>,
    device: Option<MixerDeviceSink>,
}

impl Drop for Run {
    /// 先淡出再關閉喇叭，直接關掉會「啪」的一聲。在背景等，介面不會停住。
    fn drop(&mut self) {
        let silence = Mix::new(Vec::new(), 0.0, (0.0, 0.0));
        let (_old, delay) = {
            let mut state = lock(&self.state);
            (state.replace(silence), state.delay)
        };
        let Some(device) = self.device.take() else { return };
        let close = move || {
            thread::sleep(Duration::from_secs_f64(delay + 0.1));
            drop(device);
        };
        let _ = thread::Builder::new().spawn(close); // 開不了執行緒就是直接關掉。
    }
}

/// 播放整部作品。沒有聲音、沒有喇叭也照樣走時間，畫面才能預覽。
#[derive(Default)]
pub struct Monitor {
    mix: Option<Mix>,
    /// 沒在播放時停在第幾秒。超過結尾也留著：剪短之後又復原，就回到原本的位置。
    at: f64,
    /// 沒在播放時最遠可以停在第幾秒。時間軸上的東西可能比影片長。
    pub reach: f64,
    run: Option<Run>,
    /// 已經說過沒有喇叭可用。
    told: bool,
}

impl Monitor {
    /// 換成新的混音，播放中會從同一個位置無縫接上。None 是沒有內容，會暫停。
    pub fn set(&mut self, mix: Option<Mix>) {
        if self.mix == mix {
            return;
        }
        match (&self.run, &mix) {
            (Some(run), Some(mix)) => {
                let _old = lock(&run.state).replace(mix.clone());
            }
            _ => self.pause(),
        }
        self.mix = mix;
    }

    /// 從目前的位置開始，已經在結尾就從頭開始。沒有喇叭時照樣走時間，只有第一次會回報原因。
    pub fn play(&mut self) -> Result<(), String> {
        if self.duration() <= 0.0 || self.is_playing() {
            return Ok(());
        }
        self.begin(open())
    }

    fn begin(&mut self, speaker: Result<Speaker, String>) -> Result<(), String> {
        let Some(mix) = self.mix.clone() else { return Ok(()) };
        let silent = mix.is_silent();
        let at = self.position();
        let from = if at < mix.duration() { at } else { 0.0 };
        let (Speaker { device, delay }, problem) = match speaker {
            Ok(speaker) => (speaker, None),
            Err(error) => (Speaker::default(), Some(error)),
        };
        let state = Arc::new(Mutex::new(State::new(mix, from, delay)));
        if let Some(device) = &device {
            device.mixer().add(Feed::new(state.clone()));
        }
        self.run = Some(Run { state, device });
        match problem {
            Some(error) if !silent && !mem::replace(&mut self.told, true) => Err(error),
            _ => Ok(()),
        }
    }

    pub fn pause(&mut self) {
        if self.run.is_some() {
            self.at = self.position();
            self.run = None;
        }
    }

    /// 停止並回到開頭。
    pub fn stop(&mut self) {
        self.run = None;
        self.at = 0.0;
    }

    /// 移到第 position 秒；播放中就從那裡接著播。
    pub fn seek(&mut self, position: f64) {
        self.at = position.max(0.0); // NaN 也會變成 0。
        if let Some(run) = &self.run {
            lock(&run.state).jump(self.at.min(self.duration()));
        }
    }

    /// 現在聽到第幾秒，介於 0 與影片的長度之間；沒在播放時可以停到 reach。
    pub fn position(&self) -> f64 {
        match &self.run {
            Some(run) => lock(&run.state).position().min(self.duration()),
            None if self.mix.is_some() => self.at.min(self.duration().max(self.reach)),
            None => 0.0,
        }
    }

    fn duration(&self) -> f64 {
        self.mix.as_ref().map_or(0.0, Mix::duration)
    }

    pub fn is_playing(&self) -> bool {
        self.run.is_some() && self.position() < self.duration()
    }

    /// 播完就停在結尾；回傳是不是剛好播完。
    pub fn settle(&mut self) -> bool {
        let ended = self.run.is_some() && !self.is_playing();
        if ended {
            self.pause();
        }
        ended
    }
}

/// 試聽一首歌的其中一段。沒有喇叭就不播，每次都會說明原因。
#[derive(Default)]
pub struct Player {
    samples: Option<Arc<Vec<i16>>>,
    monitor: Monitor,
}

impl Player {
    pub fn load(&mut self, samples: Option<Arc<Vec<i16>>>) {
        self.stop();
        self.monitor.set(None); // 一首歌就有幾十 MB，不能留著。
        self.samples = samples;
    }

    pub fn is_playing(&self) -> bool {
        self.monitor.is_playing()
    }

    /// 聽到歌的第幾秒；停止時是 0。
    pub fn position(&self) -> f64 {
        self.monitor.position()
    }

    /// 從第 start 秒播到第 end 秒；None 是播到最後。
    pub fn play(&mut self, start: f64, end: Option<f64>) -> Result<(), String> {
        let samples = self.samples.clone().ok_or("還沒有可以播放的音樂")?;
        // 排在影片的開頭，影片的第幾秒就是歌的第幾秒。
        let wave = Wave { samples, start: 0.0 };
        let length = end.map_or(wave.end(), |end| end.min(wave.end()));
        let part = Part { wave, from: 0.0, at: 0.0, length, volume: 1.0, fade: (0.0, 0.0), music: true };
        self.stop();
        let mut monitor = Monitor::default();
        monitor.set(Some(Mix::new(vec![part], length, (0.0, 0.0))));
        monitor.seek(start);
        monitor.play()?;
        self.monitor = monitor;
        Ok(())
    }

    pub fn stop(&mut self) {
        self.monitor.stop();
    }

    /// 播完時收掉裝置並回到開頭；回傳是不是剛好播完。
    pub fn settle(&mut self) -> bool {
        let ended = self.monitor.settle();
        if ended {
            self.stop();
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 假的喇叭。和 Windows 一樣先拿滿整個緩衝，之後每 10 毫秒補上播掉的部分。
    struct Fake {
        feed: Feed,
        /// 裝置的緩衝裝得下幾格。
        buffer: usize,
        /// 拿到的聲音，從開始播的那一刻算起。
        taken: Vec<[f32; 2]>,
        /// 開始播之後過了幾毫秒。
        passed: usize,
        /// 電腦忙的時候，過幾毫秒才輪到它來拿。
        late: &'static [usize],
        /// 播掉 1 毫秒的聲音，電腦的時鐘走了幾秒。
        pace: f64,
    }

    impl Fake {
        /// 裝置的緩衝就是開啟喇叭時要求的長度。
        fn new(monitor: &Monitor) -> Self {
            Self::with_buffer(monitor, 2048)
        }

        /// 裝置真正的緩衝有多長，播放器不會知道，只能由它自己從設定算出來。
        fn with_buffer(monitor: &Monitor, buffer: usize) -> Self {
            let feed = Feed::new(monitor.run.as_ref().unwrap().state.clone());
            let mut fake = Self { feed, buffer, taken: Vec::new(), passed: 0, late: &[0], pace: 0.001 };
            fake.take(buffer);
            fake
        }

        fn take(&mut self, frames: usize) {
            let mut sample = || self.feed.next().unwrap();
            self.taken.extend((0..frames).map(|_| [sample(), sample()]));
        }

        fn pass(&mut self, milliseconds: usize) {
            for _ in 0..milliseconds {
                advance(self.pace);
                self.passed += 1;
                if self.passed % 10 == self.late[self.passed / 10 % self.late.len()] {
                    self.take(BLOCK / CHANNELS);
                }
            }
        }

        /// 忙到這麼久都沒有來拿：緩衝播完就沒有聲音，之後再一次補滿。
        fn stall(&mut self, milliseconds: usize) {
            advance(milliseconds as f64 / 1000.0);
            self.passed += milliseconds;
            let played = self.passed * STEP / CHANNELS;
            self.taken.resize(self.taken.len().max(played), [0.0; 2]);
            self.take(played + self.buffer - self.taken.len());
        }

        /// 現在聽到的那一格。
        fn heard(&self) -> [f32; 2] {
            self.taken[self.passed * STEP / CHANNELS]
        }
    }

    /// 每一格都寫著自己是第幾格，聽到什麼就知道播到哪裡。
    fn song(seconds: usize) -> Wave {
        let frames = 0..seconds * RATE as usize;
        let samples = frames.flat_map(|frame| [(frame % 30_000) as i16, (frame / 30_000) as i16 + 1]);
        Wave { samples: Arc::new(samples.collect()), start: 0.0 }
    }

    /// 聽到的是歌的第幾秒；正在淡入淡出或沒有聲音就讀不出來。
    fn time([low, high]: [f32; 2]) -> Option<f64> {
        let (low, high) = (low * 32768.0, high * 32768.0);
        let exact = low.fract() == 0.0 && high.fract() == 0.0 && high >= 1.0;
        exact.then(|| f64::from((high - 1.0) * 30_000.0 + low) / f64::from(RATE))
    }

    /// 從歌的第 from 秒開始，填滿整部影片。
    fn mix(wave: &Wave, from: f64, total: f64) -> Mix {
        let part = Part { wave: wave.clone(), from, at: 0.0, length: total, volume: 1.0, fade: (0.0, 0.0), music: true };
        Mix::new(vec![part], total, (0.0, 0.0))
    }

    fn read(mix: &Mix, frame: usize) -> [f32; 2] {
        let mut out = [0.0; 2];
        mix.read(frame as u64, &mut out);
        out
    }

    fn monitor(mix: Mix, from: f64) -> Monitor {
        BUFFER.set(Some(BufferSize::Fixed(2048)));
        let mut monitor = Monitor::default();
        monitor.set(Some(mix));
        monitor.seek(from);
        monitor.play().unwrap();
        monitor
    }

    #[test]
    fn the_position_is_what_can_be_heard() {
        let monitor = monitor(mix(&song(9), 0.0, 9.0), 2.0);
        assert_eq!(monitor.position(), 2.0);
        let mut fake = Fake::new(&monitor);
        assert_eq!(fake.heard(), [0.0; 2], "從中間開始要淡入");
        let mut last = 2.0;
        for step in 0..600 {
            fake.pass(3);
            if step == 200 {
                fake.late = &[0, 3, 0, 7, 9, 1, 0, 9, 9, 9, 9];
            }
            let position = monitor.position();
            assert!(position > last, "{last} 之後是 {position}");
            last = position;
            if fake.passed > 10 {
                let error = position - time(fake.heard()).unwrap();
                assert!(error.abs() < 0.001, "{position} 差了 {error}");
            }
        }
    }

    #[test]
    fn the_position_is_right_whenever_it_is_asked() {
        let monitor = monitor(mix(&song(9), 0.0, 9.0), 1.0);
        let mut fake = Fake::new(&monitor);
        let error = |fake: &Fake| monitor.position() - time(fake.heard()).unwrap();
        fake.pass(109);
        // 介面剛好在喇叭拿到一半時來問。
        advance(0.001);
        fake.passed += 1;
        for _ in 0..BLOCK / CHANNELS {
            fake.take(1);
            assert!(error(&fake).abs() < 0.001, "{}", error(&fake));
        }
        // 沒有斷、中間空了一小段、空了很久。
        for milliseconds in [30, 60, 500] {
            fake.stall(milliseconds);
            fake.pass(50);
            assert!(error(&fake).abs() < 0.001, "停了 {milliseconds} 毫秒之後差 {}", error(&fake));
        }
        // 音效卡的時鐘和電腦的不會剛好一樣快，播再久也不能越差越多。
        for pace in [0.001_005, 0.000_995] {
            fake.pace = pace;
            fake.pass(2000);
            assert!(error(&fake).abs() < 0.001, "{pace} 差了 {}", error(&fake));
        }
    }

    #[test]
    fn the_picture_never_leads_when_the_buffer_is_unknown() {
        BUFFER.set(Some(BufferSize::Default));
        // 由系統決定的緩衝，常見的是 22 毫秒，也有和指定的一樣長的。
        for buffer in [1056, 1440, 2048] {
            let mut monitor = Monitor::default();
            monitor.set(Some(mix(&song(9), 0.0, 9.0)));
            monitor.seek(1.0);
            monitor.play().unwrap();
            let mut fake = Fake::with_buffer(&monitor, buffer);
            for _ in 0..100 {
                fake.pass(13);
                let ahead = monitor.position() - time(fake.heard()).unwrap();
                assert!(ahead < 0.001, "緩衝 {buffer} 格時，畫面比聲音早 {ahead} 秒");
                assert!(ahead > -0.04, "緩衝 {buffer} 格時，畫面比聲音慢 {ahead} 秒");
            }
        }
    }

    #[test]
    fn the_playhead_can_rest_after_the_end() {
        let mut monitor = Monitor::default();
        monitor.set(Some(mix(&song(9), 0.0, 5.0)));
        monitor.reach = 8.0;
        for (wanted, position) in [(7.0, 7.0), (20.0, 8.0)] {
            monitor.seek(wanted);
            assert_eq!((monitor.position(), monitor.is_playing(), monitor.settle()), (position, false, false));
        }
        monitor.play().unwrap();
        assert_eq!((monitor.position(), monitor.is_playing()), (0.0, true), "後面沒有東西可以播，從頭開始");
    }

    #[test]
    fn a_change_is_heard_at_once_without_a_gap() {
        let song = song(9);
        let (before, middle, after) = (mix(&song, 0.0, 4.0), mix(&song, 2.0, 5.0), mix(&song, 4.0, 5.0));
        let mut monitor = monitor(before.clone(), 0.0);
        let mut fake = Fake::new(&monitor);
        fake.pass(503);
        let position = monitor.position();
        let changed = fake.taken.len().next_multiple_of(STEP / CHANNELS);
        monitor.set(Some(middle)); // 喇叭還沒來拿就又換了一次，這份完全聽不到。
        monitor.set(Some(after.clone()));
        assert_eq!(monitor.position(), position, "位置不能跳");
        fake.pass(300);
        for (index, heard) in fake.taken.iter().enumerate() {
            let (old, new) = (read(&before, index), read(&after, index));
            if index < changed {
                assert_eq!(*heard, old, "{index}");
            } else if index >= changed + BLOCK / CHANNELS {
                assert_eq!(*heard, new, "{index}"); // 每一格都在該在的時間，沒有少也沒有多。
            } else {
                let share = (index - changed) as f32 / (BLOCK / CHANNELS) as f32;
                let between = [0, 1].map(|side| old[side] + (new[side] - old[side]) * share);
                assert!((0..2).all(|side| (heard[side] - between[side]).abs() < 1e-6), "{index}");
            }
        }
        assert!((monitor.position() - (time(fake.heard()).unwrap() - 4.0)).abs() < 0.001);
        // 又改了，這次前一次的交替才進行到一半。
        fake.pass(7);
        monitor.set(Some(before.clone()));
        fake.take(100);
        monitor.set(Some(after));
        monitor.set(Some(before));
        fake.pass(43);
        let jump = fake.taken.windows(2).map(|pair| (pair[0][1] - pair[1][1]).abs()).fold(0.0, f32::max);
        assert!(jump < 2.0 / 32768.0, "{jump}");
    }

    #[test]
    fn seeking_while_playing_moves_at_once() {
        let mut monitor = monitor(mix(&song(9), 0.0, 9.0), 1.0);
        let mut fake = Fake::new(&monitor);
        fake.pass(700);
        monitor.seek(6.123_456);
        assert_eq!(monitor.position(), 6.123_456, "還聽不到之前停在那裡");
        fake.pass(20);
        assert_eq!(monitor.position(), 6.123_456);
        fake.pass(400);
        assert!((monitor.position() - time(fake.heard()).unwrap()).abs() < 0.001);
        assert!((6.49..6.53).contains(&monitor.position()));
        for (wanted, position) in [(-5.0, 0.0), (f64::NAN, 0.0), (99.0, 9.0)] {
            monitor.seek(wanted);
            assert_eq!(monitor.position(), position);
        }
    }

    #[test]
    fn pausing_fades_out_and_playing_continues_from_there() {
        let mut monitor = monitor(mix(&song(9), 0.0, 9.0), 0.0);
        let mut fake = Fake::new(&monitor);
        fake.pass(1234);
        let taken = fake.taken.len().next_multiple_of(STEP / CHANNELS);
        monitor.pause();
        let position = monitor.position();
        assert!((position - 1.234).abs() < 0.001 && !monitor.is_playing() && !monitor.settle());
        fake.pass(100);
        let fading = &fake.taken[taken..];
        assert!(fading[..BLOCK / CHANNELS].windows(2).all(|pair| (pair[0][1] - pair[1][1]).abs() < 1e-6));
        assert!(fading[BLOCK / CHANNELS..].iter().all(|frame| *frame == [0.0; 2]));
        assert_eq!(monitor.position(), position, "暫停之後不再前進");

        monitor.play().unwrap();
        let mut fake = Fake::new(&monitor);
        fake.pass(50);
        assert!((time(fake.heard()).unwrap() - position - 0.05).abs() < 0.001);
        monitor.stop();
        assert!(monitor.position() == 0.0 && !monitor.is_playing());
    }

    #[test]
    fn stops_at_the_end_once_and_starts_over() {
        let mut monitor = monitor(mix(&song(3), 0.0, 2.0), 1.5);
        let mut fake = Fake::new(&monitor);
        fake.pass(495);
        assert!(monitor.is_playing() && !monitor.settle(), "最後一點聲音還沒聽到");
        fake.pass(10);
        assert!(!monitor.is_playing());
        assert!(monitor.settle() && !monitor.settle(), "只說一次");
        assert_eq!(monitor.position(), 2.0);
        monitor.play().unwrap();
        assert_eq!((monitor.position(), monitor.is_playing()), (0.0, true));
    }

    #[test]
    fn the_position_stays_valid_when_the_project_changes() {
        let song = song(9);
        let mut monitor = Monitor::default();
        assert_eq!((monitor.position(), monitor.play(), monitor.is_playing()), (0.0, Ok(()), false));
        monitor.set(Some(mix(&song, 0.0, 9.0)));
        monitor.seek(7.0);
        monitor.set(Some(mix(&song, 0.0, 5.0)));
        assert_eq!(monitor.position(), 5.0);
        monitor.set(None);
        assert_eq!(monitor.position(), 0.0);
        monitor.set(Some(mix(&song, 1.0, 8.0)));
        assert_eq!(monitor.position(), 7.0, "復原之後回到原本的位置");

        monitor.play().unwrap();
        advance(0.5);
        monitor.set(Some(mix(&song, 0.0, 5.0)));
        assert_eq!((monitor.position(), monitor.is_playing()), (5.0, false));
        assert!(monitor.settle());
        monitor.seek(1.0);
        monitor.play().unwrap();
        advance(0.5);
        monitor.set(None);
        assert_eq!((monitor.position(), monitor.is_playing(), monitor.settle()), (0.0, false, false));
        monitor.set(Some(Mix::new(Vec::new(), 0.0, (0.0, 0.0))));
        assert_eq!((monitor.play(), monitor.is_playing()), (Ok(()), false));
        monitor.set(Some(mix(&song, 0.0, 5.0)));
        assert!((monitor.position() - 1.5).abs() < 1e-4);
    }

    #[test]
    fn time_goes_on_without_a_speaker() {
        let missing = || Err("無法開啟喇叭：找不到".to_owned());
        let mut monitor = Monitor::default();
        monitor.set(Some(Mix::new(Vec::new(), 5.0, (0.0, 0.0))));
        assert_eq!(monitor.begin(missing()), Ok(()), "沒有聲音的作品不需要喇叭");
        advance(1.0);
        monitor.set(Some(mix(&song(5), 0.0, 5.0)));
        assert!((monitor.position() - 1.0).abs() < 1e-4);
        monitor.pause();
        assert_eq!(monitor.begin(missing()).unwrap_err(), "無法開啟喇叭：找不到");
        advance(1.0);
        monitor.seek(3.0);
        advance(1.0);
        assert!(monitor.is_playing() && (monitor.position() - 4.0).abs() < 1e-4);
        monitor.pause();
        assert_eq!(monitor.begin(missing()), Ok(()), "只說一次");
        advance(9.0);
        assert!(monitor.settle() && monitor.position() == 5.0);
    }

    #[test]
    fn listens_to_a_part_of_one_song() {
        let samples = song(9).samples;
        BUFFER.set(Some(BufferSize::Fixed(2048)));
        let mut player = Player::default();
        assert!(player.play(0.0, None).unwrap_err().contains("還沒有"));
        assert!(!player.is_playing() && player.position() == 0.0);
        player.load(Some(samples.clone()));
        player.play(2.0, Some(3.0)).unwrap();
        let mut fake = Fake::new(&player.monitor);
        fake.pass(500);
        assert!(player.is_playing() && (player.position() - 2.5).abs() < 0.001);
        assert!((time(fake.heard()).unwrap() - 2.5).abs() < 0.001);
        fake.pass(600);
        assert_eq!(fake.heard(), [0.0; 2]);
        assert!(!player.is_playing() && player.settle() && !player.settle() && player.position() == 0.0);

        BUFFER.set(None);
        player.play(8.5, None).unwrap();
        advance(0.25);
        assert!(player.is_playing() && (player.position() - 8.75).abs() < 1e-4);
        player.load(None);
        assert!(!player.is_playing() && player.position() == 0.0);
        assert_eq!(Arc::strong_count(&samples), 1, "換歌之後不能還佔著記憶體");
    }
}
