//! 把時間軸上的每一段聲音混成一條。預覽與輸出都用這一份，聽到的就是輸出的。
//!
//! 一律是 48 kHz 雙聲道，左右交錯。每一格的結果只和它在影片裡的位置有關，和從哪裡開始讀、一次讀多少
//! 無關，所以播放時可以隨時跳到別處，輸出可以分批寫，兩邊一個位元都不差。

use crate::{
    audio::{fade_gain, fade_lengths},
    CANCELLED,
};
use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    ops::Range,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

/// 在歌的中間下刀，波形會從零突然跳上去，聽起來是「啪」的一聲。這樣的頭尾各用 3 毫秒接上，長度不變。
const RAMP: i64 = 144;

/// 太大聲時以 10 毫秒為單位決定要壓低多少：20 毫秒前開始壓，200 毫秒後才完全放開，聽不出忽大忽小。
const WINDOW: i64 = 480;
const ATTACK: i64 = 2;
const RELEASE: i64 = 20;

/// 解開的一段聲音。波形是共用的，複製很便宜。
#[derive(Clone, Debug)]
pub struct Wave {
    /// 左右交錯。
    pub samples: Arc<Vec<i16>>,
    /// 第一格在原始檔裡的秒數；整首都解開就是 0。
    pub start: f64,
}

impl Wave {
    /// 最後一格結束時在原始檔裡的秒數。
    pub fn end(&self) -> f64 {
        self.start + (self.samples.len() / CHANNELS) as f64 / f64::from(RATE)
    }
}

impl PartialEq for Wave {
    /// 只看是不是同一份，不逐格比較。
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.samples, &other.samples) && self.start == other.start
    }
}

/// 影片裡的一段聲音，單位都是秒。
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub wave: Wave,
    /// 從原始檔的哪裡開始。
    pub from: f64,
    /// 放在影片的哪裡。可以比影片早開始或晚結束，多出來的聽不到。
    pub at: f64,
    pub length: f64,
    /// 1 是原本的音量，可以更大。
    pub volume: f64,
    pub fade: (f64, f64),
    /// 音樂軌上的。整部影片的淡入淡出只對它有作用，不會連影片的原聲一起變小。
    pub music: bool,
}

/// 排好位置的一段。除了淡化，單位都是格，從影片的開頭算起。
///
/// 音量怎麼變只看時間，不看波形解開了多少：預覽用整首歌的波形，輸出只解用到的部分，結果要一樣。
#[derive(Clone, Debug, PartialEq)]
struct Voice {
    wave: Wave,
    start: i64,
    end: i64,
    /// 真正聽得到的範圍，不包括超出影片的部分。
    heard: Range<i64>,
    /// 影片的第幾格加上它，就是原始檔的第幾格。
    offset: i64,
    volume: f32,
    /// 秒。
    fade: (f64, f64),
    /// 整部影片的淡入與淡出，還有影片的長度，都是秒；不跟著淡化的是 0。
    whole: ((f64, f64), f64),
    /// 開頭從多大聲升上來；None 是一開始就到位。
    rise: Option<f32>,
    /// 結尾要不要降到沒有聲音。
    fall: bool,
    /// 音量固定不變的範圍。
    steady: Range<i64>,
}

fn frame(seconds: f64) -> i64 {
    // 上限約 11 天，再怎麼加減都不會溢位；NaN 會變成 0。
    (seconds.clamp(-1e6, 1e6) * f64::from(RATE)).round() as i64
}

fn seconds(frames: i64) -> f64 {
    frames as f64 / f64::from(RATE)
}

impl Voice {
    fn new(part: Part, frames: i64, fade: (f64, f64)) -> Option<Self> {
        let fade = if part.music { fade } else { (0.0, 0.0) };
        // 用頭尾各自的位置算，前後相接的兩段才不會因為四捨五入多一格或少一格。
        let (start, end) = (frame(part.at), frame(part.at + part.length));
        let heard = start.max(0)..end.min(frames);
        if heard.is_empty() || !part.volume.is_finite() || part.volume <= 0.0 {
            return None;
        }
        let offset = frame(part.from) - start;
        // 有淡入淡出就不必再處理；歌曲本來的開頭也不動，第一個音才不會變鈍。
        let opening = heard.start + offset <= 0;
        let faded = |own: f64, cut: bool, whole: f64, edge: bool| (own > 0.0 && !cut) || (whole > 0.0 && edge);
        let rise = !opening && !faded(part.fade.0, heard.start > start, fade.0, heard.start == 0);
        let fall = !faded(part.fade.1, heard.end < end, fade.1, heard.end == frames);
        Some(Self {
            rise: rise.then_some(0.0),
            fall,
            steady: 0..0,
            volume: part.volume.min(100.0) as f32,
            fade: part.fade,
            whole: (fade, seconds(frames)),
            wave: part.wave,
            start,
            end,
            heard,
            offset,
        })
    }

    /// 接著往下播同一首歌（例如從中間切開），聽起來不能有接縫。輸出時兩段是分開解的，認不出是不是同
    /// 一個檔案；但兩首不同的歌剛好接在同一個時間點、一格不差，幾乎不會發生。
    fn continues(&self, before: &Self) -> bool {
        self.start == before.end
            && (self.offset - before.offset).abs() <= 1 // 秒數換成格時的四捨五入。
            && self.whole == before.whole
            && before.fade.1 <= 0.0
            && self.fade.0 <= 0.0
    }

    fn settle(&mut self) {
        let (fade_in, fade_out) = fade_lengths(self.fade, seconds(self.end - self.start));
        let rate = f64::from(RATE);
        let from = self.heard.start + if self.rise.is_some() { RAMP } else { 0 };
        let to = self.heard.end - if self.fall { RAMP } else { 0 };
        let from = from.max(self.start + (fade_in * rate).ceil() as i64);
        let to = to.min(self.end - (fade_out * rate).ceil() as i64);
        let (whole, total) = self.whole;
        let (fade_in, fade_out) = fade_lengths(whole, total);
        let from = from.max((fade_in * rate).ceil() as i64);
        let to = to.min(((total - fade_out) * rate).floor() as i64);
        self.steady = from..to.max(from);
    }

    fn gain(&self, frame: i64) -> f32 {
        let length = seconds(self.end - self.start);
        let own = fade_gain(seconds(frame - self.start), self.fade, length);
        // 兩種淡化重疊時取比較小聲的，相乘的話會掉得比設定的快。
        let whole = fade_gain(seconds(frame), self.whole.0, self.whole.1);
        let mut gain = self.volume * own.min(whole) as f32;
        if let Some(level) = self.rise {
            let share = (frame - self.heard.start) as f32 / RAMP as f32;
            gain = level + (gain - level) * share.min(1.0);
        }
        if self.fall {
            gain *= ((self.heard.end - frame) as f32 / RAMP as f32).min(1.0);
        }
        gain
    }

    /// 加進從 start 開始的這幾格；沒有波形的地方就是沒有聲音。
    fn add(&self, start: i64, out: &mut [[f32; CHANNELS]]) {
        let samples = self.wave.samples.as_chunks::<CHANNELS>().0;
        let offset = self.offset - frame(self.wave.start);
        let from = self.heard.start.max(start).max(-offset);
        let to = self.heard.end.min(start + out.len() as i64).min(samples.len() as i64 - offset);
        if from >= to {
            return;
        }
        let steady = self.steady.start.clamp(from, to)..self.steady.end.clamp(from, to);
        for (range, constant) in [(from..steady.start, false), (steady.clone(), true), (steady.end..to, false)] {
            let place = |frame: i64, origin: i64| (frame + origin) as usize;
            let samples = &samples[place(range.start, offset)..place(range.end, offset)];
            let out = &mut out[place(range.start, -start)..place(range.end, -start)];
            let volume = self.volume / 32768.0;
            for ((out, sample), frame) in out.iter_mut().zip(samples).zip(range) {
                let gain = if constant { volume } else { self.gain(frame) / 32768.0 };
                for (out, sample) in out.iter_mut().zip(sample) {
                    *out += f32::from(*sample) * gain;
                }
            }
        }
    }
}

/// 一部影片的聲音。複製很便宜，每次修改就重新組一份。
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    voices: Arc<[Voice]>,
    frames: i64,
}

impl Mix {
    /// total 是影片的長度，fade 是整部影片的音樂淡入與淡出，都是秒。parts 的順序不影響結果。
    pub fn new(parts: Vec<Part>, total: f64, fade: (f64, f64)) -> Self {
        let frames = frame(total).max(0);
        let mut voices: Vec<Voice> = parts.into_iter().filter_map(|part| Voice::new(part, frames, fade)).collect();
        voices.sort_by_key(|voice| (voice.start, voice.end));
        for index in 0..voices.len() {
            let (earlier, voice) = voices.split_at_mut(index);
            let voice = &mut voice[0];
            if let Some(before) = earlier.iter_mut().find(|before| voice.continues(before)) {
                voice.offset = before.offset;
                voice.rise = (voice.volume != before.volume).then_some(before.volume);
                before.fall = false;
            }
        }
        voices.iter_mut().for_each(Voice::settle);
        Self { voices: voices.into(), frames }
    }

    /// 影片的秒數。
    pub fn duration(&self) -> f64 {
        seconds(self.frames)
    }

    /// 完全沒有聲音。
    pub fn is_silent(&self) -> bool {
        self.voices.is_empty()
    }

    /// 從影片的第 start 格開始填滿 out，左右交錯，介於 -1 到 1；影片結束之後是靜音。
    pub fn read(&self, start: u64, out: &mut [f32]) {
        out.fill(0.0);
        let start = start.min(1 << 62) as i64;
        if self.is_silent() || start >= self.frames {
            return;
        }
        let out = out.as_chunks_mut::<CHANNELS>().0;
        self.sum(start, out);
        self.limit(start, out);
    }

    fn sum(&self, start: i64, out: &mut [[f32; CHANNELS]]) {
        for voice in &*self.voices {
            voice.add(start, out);
        }
    }

    /// 幾段疊在一起可能超過能表示的範圍，直接削掉會破音，所以把那附近的音量壓低。
    /// 沒有超過的地方完全不動：單獨一首歌和原檔一個位元都不差。
    fn limit(&self, start: i64, out: &mut [[f32; CHANNELS]]) {
        let windows = start / WINDOW..(start + out.len() as i64 - 1) / WINDOW + 1;
        let base = windows.start - 1 - RELEASE;
        let excess: Vec<f32> = (base..windows.end + 1 + ATTACK).map(|window| self.excess(window)).collect();
        if excess.iter().all(|&excess| excess == 0.0) {
            return;
        }
        // 每個太大聲的地方像山一樣向兩旁降低，取最高的那座；它自己那裡一定壓得夠低。
        let level = |window: i64| {
            let reduction = (window - RELEASE..=window + ATTACK).map(|loud| {
                let away = if loud <= window {
                    (window - loud) as f32 / (RELEASE + 1) as f32
                } else {
                    (loud - window) as f32 / (ATTACK + 1) as f32
                };
                excess[(loud - base) as usize] * (1.0 - away)
            });
            1.0 - reduction.fold(0.0, f32::max)
        };
        for window in windows {
            // 交界取低的一邊，再用直線連起來，中間不會超過這一窗允許的音量。
            let (before, own, after) = (level(window - 1), level(window), level(window + 1));
            let (from, to) = (before.min(own), own.min(after));
            let origin = window * WINDOW;
            let range = (origin.max(start) - start) as usize..(origin + WINDOW - start).min(out.len() as i64) as usize;
            for (index, frame) in out[range.clone()].iter_mut().enumerate() {
                let share = (start + (range.start + index) as i64 - origin) as f32 / WINDOW as f32;
                let gain = from + (to - from) * share;
                *frame = frame.map(|value| (value * gain).clamp(-1.0, 1.0));
            }
        }
    }

    /// 這 10 毫秒要壓低多少才不會超過；0 是不必。
    fn excess(&self, window: i64) -> f32 {
        let start = window * WINDOW;
        let voices = self.voices.iter().filter(|voice| voice.heard.start < start + WINDOW && voice.heard.end > start);
        // 接在大聲的一段後面時，開頭還是前一段的音量。
        if voices.map(|voice| voice.volume.max(voice.rise.unwrap_or_default())).sum::<f32>() <= 1.0 {
            return 0.0; // 就算全部同時最大聲也不會超過，不必真的去混。
        }
        let mut frames = [[0.0; CHANNELS]; WINDOW as usize];
        self.sum(start, &mut frames);
        let peak = frames.as_flattened().iter().fold(1.0_f32, |peak, value| peak.max(value.abs()));
        1.0 - 1.0 / peak
    }

    /// 寫成 16 位元的 WAV，輸出影片時交給 FFmpeg。檔案必須還不存在；取消或失敗不會留下寫到一半的檔案。
    pub fn write_wav(&self, path: &Path, cancel: &AtomicBool) -> Result<(), String> {
        let explain = |error: io::Error| format!("無法寫入混好的聲音：{error}");
        let bytes = u32::try_from(self.frames * 4).ok().filter(|bytes| *bytes <= u32::MAX - 36);
        let bytes = bytes.ok_or("影片太長，聲音最多只能有 6 小時")?;
        let file = File::create_new(path).map_err(explain)?;
        self.write(BufWriter::new(file), bytes, cancel).map_err(|error| {
            let _ = fs::remove_file(path);
            if cancel.load(Ordering::Relaxed) { CANCELLED.into() } else { explain(error) }
        })
    }

    fn write(&self, mut file: impl Write, bytes: u32, cancel: &AtomicBool) -> io::Result<()> {
        file.write_all(b"RIFF")?;
        file.write_all(&(36 + bytes).to_le_bytes())?;
        file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        file.write_all(&RATE.to_le_bytes())?;
        file.write_all(&(RATE * 4).to_le_bytes())?;
        file.write_all(b"\x04\0\x10\0data")?;
        file.write_all(&bytes.to_le_bytes())?;
        let frames = self.frames as u64;
        let mut block = vec![0.0; RATE as usize * CHANNELS];
        for start in (0..frames).step_by(RATE as usize) {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            block.truncate((frames - start) as usize * CHANNELS);
            self.read(start, &mut block);
            // 轉成整數時超過範圍會停在最大值，不會繞回另一頭。
            let data: Vec<u8> = block.iter().flat_map(|value| ((value * 32768.0).round() as i16).to_le_bytes()).collect();
            file.write_all(&data)?;
        }
        file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process};

    const SECOND: usize = RATE as usize;

    /// 聽起來像雜音、每格都不同的波形；最大聲是 peak。
    fn noise(length: f64, peak: i32, seed: u32) -> Wave {
        let mut state = seed | 1;
        let sample = |_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 16) as i16 as i32 * peak / 32768) as i16
        };
        wave((0..(length * f64::from(RATE)) as usize * CHANNELS).map(sample).collect())
    }

    fn wave(samples: Vec<i16>) -> Wave {
        Wave { samples: Arc::new(samples), start: 0.0 }
    }

    fn part(wave: &Wave, from: f64, at: f64, length: f64) -> Part {
        Part { wave: wave.clone(), from, at, length, volume: 1.0, fade: (0.0, 0.0), music: true }
    }

    fn mix(parts: &[Part], total: f64) -> Mix {
        Mix::new(parts.to_vec(), total, (0.0, 0.0))
    }

    fn whole(mix: &Mix) -> Vec<f32> {
        let mut out = vec![9.0; mix.frames as usize * CHANNELS];
        mix.read(0, &mut out);
        out
    }

    /// 波形的第 frame 格。
    fn original(wave: &Wave, frame: usize) -> [f32; 2] {
        [0, 1].map(|side| f32::from(wave.samples[frame * CHANNELS + side]) / 32768.0)
    }

    fn at(out: &[f32], frame: usize) -> [f32; 2] {
        [out[frame * CHANNELS], out[frame * CHANNELS + 1]]
    }

    #[test]
    fn sounds_are_placed_to_the_sample() {
        let song = noise(4.0, 32_767, 1);
        let out = whole(&mix(&[part(&song, 0.5, 1.25, 2.0)], 5.0));
        assert_eq!(out.len(), 5 * SECOND * CHANNELS);
        let (start, end) = (SECOND * 5 / 4, SECOND * 13 / 4);
        for frame in 0..5 * SECOND {
            let inside = (start..end).contains(&frame);
            let expected = if inside { original(&song, frame - start + SECOND / 2) } else { [0.0; 2] };
            // 頭尾 3 毫秒是接上去的，其他每一格都和原檔相同。
            let near = |edge: usize| frame.abs_diff(edge) < RAMP as usize + 1;
            if inside && (near(start) || near(end)) {
                assert!((0..2).all(|side| at(&out, frame)[side].abs() <= expected[side].abs()), "{frame}");
            } else {
                assert_eq!(at(&out, frame), expected, "{frame}");
            }
        }
        assert_eq!(at(&out, start), [0.0; 2]);
        assert!(at(&out, end - 1)[0].abs() < 0.01);
    }

    #[test]
    fn the_first_note_of_a_song_keeps_its_attack() {
        let song = wave(vec![30_000; 2 * SECOND * CHANNELS]);
        let out = whole(&mix(&[part(&song, 0.0, 0.5, 1.0)], 2.0));
        assert_eq!(at(&out, SECOND / 2), original(&song, 0));
        // 影片在歌的中間結束，最後一格也要接近沒有聲音。
        let out = whole(&mix(&[part(&song, 0.0, 0.0, 2.0)], 1.0));
        assert!(at(&out, 0)[0] > 0.9 && at(&out, SECOND - 1)[0] < 0.01);
    }

    #[test]
    fn overlapping_sounds_are_added() {
        let (one, two) = (noise(3.0, 12_000, 1), noise(3.0, 12_000, 2));
        let quiet = Part { volume: 0.5, ..part(&two, 1.0, 0.25, 2.0) };
        let out = whole(&mix(&[part(&one, 0.0, 0.0, 3.0), quiet], 3.0));
        for frame in (SECOND / 2..2 * SECOND).step_by(7) {
            let (a, b) = (original(&one, frame), original(&two, frame + SECOND * 3 / 4));
            let expected = [0, 1].map(|side| a[side] + b[side] * 0.5);
            assert!((0..2).all(|side| (at(&out, frame)[side] - expected[side]).abs() < 1e-6), "{frame}");
        }
    }

    #[test]
    fn reading_in_blocks_of_any_size_gives_the_same_sound() {
        let songs = [noise(6.0, 32_767, 1), noise(4.0, 32_767, 2), noise(5.0, 20_000, 3)];
        let parts = [
            part(&songs[0], 0.0, -0.7, 6.0),
            Part { volume: 1.7, fade: (0.4, 0.3), ..part(&songs[1], 0.3, 1.1, 2.03) },
            Part { volume: 0.8, fade: (0.0, 2.0), ..part(&songs[2], 2.5, 2.9, 9.0) },
            part(&songs[1], 3.5, 3.123_456, 0.004), // 比頭尾要接的長度還短。
        ];
        let mix = Mix::new(parts.to_vec(), 5.5, (0.25, 1.5));
        let expected = whole(&mix);
        for size in [1, 7, 144, 480, 1000, 4801, 100_000] {
            // 一格一格讀很慢，挑一段就好。
            let (mut start, end) = if size < 100 { (SECOND, SECOND + 3000) } else { (size / 3, 5 * SECOND) };
            while start < end {
                let mut block = vec![9.0; size * CHANNELS];
                mix.read(start as u64, &mut block);
                let known = &expected[start * CHANNELS..((start + size) * CHANNELS).min(expected.len())];
                assert!(block[..known.len()] == *known, "從 {start} 讀 {size} 格");
                assert!(block[known.len()..].iter().all(|&value| value == 0.0), "影片結束之後是靜音");
                start += size;
            }
        }
    }

    #[test]
    fn fades_are_straight_lines_like_the_exported_ones() {
        let song = wave(vec![16_384; 8 * SECOND * CHANNELS]);
        let one = Part { fade: (0.5, 1.25), volume: 0.8, ..part(&song, 1.0, 0.5, 3.0) };
        let check = |mix: &Mix, gain: &dyn Fn(f64) -> f64| {
            let out = whole(mix);
            for frame in (0..mix.frames as usize).step_by(5) {
                let expected = 0.5 * gain(frame as f64 / f64::from(RATE));
                assert!((f64::from(at(&out, frame)[1]) - expected).abs() < 1e-6, "{frame}");
            }
        };
        let own = |time: f64| if (0.5..3.5).contains(&time) { 0.8 * fade_gain(time - 0.5, (0.5, 1.25), 3.0) } else { 0.0 };
        check(&mix(std::slice::from_ref(&one), 4.0), &own);
        // 和整部影片的淡化重疊時取比較小聲的，不會相乘。
        let both = |time: f64| own(time).min(0.8 * fade_gain(time, (0.75, 0.75), 4.0));
        check(&Mix::new(vec![one.clone()], 4.0, (0.75, 0.75)), &both);
        // 影片的原聲不跟著音樂淡化。
        check(&Mix::new(vec![Part { music: false, ..one }], 4.0, (0.75, 0.75)), &own);
        let long = part(&song, 1.0, 0.0, 6.0);
        check(&Mix::new(vec![long], 5.0, (9.0, 1.0)), &|time| fade_gain(time, (9.0, 1.0), 5.0));
    }

    #[test]
    fn a_song_that_was_split_sounds_the_same() {
        let song = noise(9.0, 32_767, 5);
        let uncut = whole(&mix(&[part(&song, 1.234_567, 0.777_777, 6.0)], 7.0));
        let cut = [2.345_671_7, 3.456_789_1]; // 第一刀換成格時，兩邊的四捨五入剛好差一格。
        let pieces = [
            part(&song, 1.234_567 + cut[1], 0.777_777 + cut[1], 6.0 - cut[1]),
            part(&song, 1.234_567, 0.777_777, cut[0]),
            part(&song, 1.234_567 + cut[0], 0.777_777 + cut[0], cut[1] - cut[0]),
        ];
        assert!(whole(&mix(&pieces, 7.0)) == uncut);
        // 輸出時每一段只解開自己用到的部分，結果和預覽相同。
        let apart = pieces.map(|part| {
            let first = (part.from * f64::from(RATE)) as usize - 3;
            let last = ((part.from + part.length) * f64::from(RATE)) as usize + 3;
            let samples = song.samples[first * CHANNELS..last.min(9 * SECOND) * CHANNELS].to_vec();
            Part { wave: Wave { samples: samples.into(), start: first as f64 / f64::from(RATE) }, ..part }
        });
        assert!(whole(&mix(&apart, 7.0)) == uncut);

        // 其中一段調小聲：從前一段的音量滑過去，不會先掉到沒有聲音。
        let steady = wave(vec![16_384; 9 * SECOND * CHANNELS]);
        let quiet = Part { volume: 0.5, ..part(&steady, 3.0, 2.0, 2.0) };
        let out = whole(&mix(&[part(&steady, 1.0, 0.0, 2.0), quiet], 4.0));
        let around = &out[(2 * SECOND - 500) * CHANNELS..(2 * SECOND + 500) * CHANNELS];
        assert!(around.iter().all(|value| (0.25..=0.5).contains(value)));
        assert!(around.windows(2).all(|pair| pair[1] <= pair[0]));

        // 接的是別的地方就不是同一段，兩邊都要收好。
        let out = whole(&mix(&[part(&steady, 1.0, 0.0, 2.0), part(&steady, 5.0, 2.0, 2.0)], 4.0));
        assert!(at(&out, 2 * SECOND - 1)[0] < 0.01 && at(&out, 2 * SECOND)[0] == 0.0);
    }

    #[test]
    fn loud_sounds_are_turned_down_instead_of_distorted() {
        let tone = |pitch: f64| {
            let value = |frame: usize| ((frame as f64 / f64::from(RATE) * pitch * std::f64::consts::TAU).sin() * 32_767.0) as i16;
            wave((0..6 * SECOND * CHANNELS).map(|index| value(index / CHANNELS)).collect())
        };
        let (one, two) = (tone(220.0), tone(331.0));
        // 第 2 到 3 秒重疊。
        let out = whole(&mix(&[part(&one, 0.0, 0.0, 6.0), part(&two, 0.0, 2.0, 1.0)], 6.0));
        assert!(out.iter().all(|value| value.abs() <= 1.0));
        let gain = |frame: usize| {
            let second = if (2 * SECOND..3 * SECOND).contains(&frame) { original(&two, frame - 2 * SECOND)[0] } else { 0.0 };
            let sum = original(&one, frame)[0] + second;
            let joint = frame.abs_diff(3 * SECOND) < 200; // 第二段的結尾有另外接過。
            (sum.abs() > 0.3 && !joint).then(|| at(&out, frame)[0] / sum)
        };
        // 沒有重疊的地方不動，重疊的地方音量減少，中間慢慢過渡。
        let far = (0..SECOND * 19 / 10).chain(SECOND * 33 / 10..6 * SECOND);
        assert!(far.into_iter().all(|frame| at(&out, frame) == original(&one, frame) || frame > 6 * SECOND - 200));
        let gains: Vec<(usize, f32)> = (0..6 * SECOND - 200).filter_map(|frame| Some((frame, gain(frame)?))).collect();
        let lowest = gains.iter().map(|(_, gain)| *gain).fold(1.0, f32::min);
        assert!((0.49..0.56).contains(&lowest), "{lowest}");
        for pair in gains.windows(2) {
            let ((from, one), (to, two)) = (pair[0], pair[1]);
            assert!((one - two).abs() <= 0.0005 * (to - from) as f32 + 1e-3, "{from} {one} → {to} {two}");
        }

        // 從大聲的一段滑到小聲的一段，剛切過去時還是大聲的，也不能超過。
        let sudden = wave((0..4 * SECOND * CHANNELS).map(|index| if index < 2 * SECOND * CHANNELS { 900 } else { 32_767 }).collect());
        let [loud, quiet] = [(0.0, 1.5), (2.0, 0.5)].map(|(from, volume)| Part { volume, ..part(&sudden, from, from, 2.0) });
        assert!(whole(&mix(&[loud, quiet], 4.0)).iter().all(|value| value.abs() <= 1.0));

        // 放大也一樣；只有一首、沒有放大時和原檔完全相同。
        let loud = Part { volume: 3.0, ..part(&one, 0.0, 0.0, 5.0) };
        assert!(whole(&mix(&[loud], 5.0)).iter().all(|value| value.abs() <= 1.0));
        let song = noise(2.0, 32_768, 9);
        let out = whole(&mix(&[part(&song, 0.0, 0.0, 2.0)], 2.0));
        assert!((0..2 * SECOND - 200).all(|frame| at(&out, frame) == original(&song, frame)));
    }

    #[test]
    fn strange_numbers_are_silent_and_never_crash() {
        let song = noise(1.0, 32_767, 3);
        let half = Wave { start: 10.0, ..song.clone() };
        let endless = f64::INFINITY;
        for (from, at, length, volume) in [
            (0.0, 5.0, 1.0, 1.0),                 // 整段在影片後面
            (0.0, -3.0, 1.0, 1.0),                // 整段在影片前面
            (50.0, 0.0, 1.0, 1.0),                // 超出歌的長度
            (0.0, 0.0, -1.0, 1.0),
            (0.0, 0.0, 1.0, 0.0),
            (0.0, 0.0, 1.0, f64::NAN),
            (f64::NAN, f64::NAN, f64::NAN, 1.0),
            (-endless, 0.0, 1.0, 1.0),
            (0.0, 1e300, 1e300, 1.0),
        ] {
            let mix = mix(&[Part { volume, ..part(&song, from, at, length) }], 2.0);
            assert!(whole(&mix).iter().all(|&value| value == 0.0), "{from} {at} {length} {volume}");
        }
        // 只解開一部分的歌：沒有解開的地方是靜音，其餘在正確的位置。
        let out = whole(&mix(&[part(&half, 9.5, 0.0, 2.0)], 2.0));
        assert_eq!((at(&out, SECOND / 2 - 1), at(&out, SECOND)), ([0.0; 2], original(&song, SECOND / 2)));
        assert!((song.end(), half.end()) == (1.0, 11.0));

        for total in [0.0, -1.0, f64::NAN] {
            let mix = mix(&[part(&song, 0.0, 0.0, 1.0)], total);
            assert!(mix.duration() == 0.0 && mix.is_silent());
            mix.read(0, &mut []);
            let mut out = [1.0; 8];
            mix.read(u64::MAX, &mut out);
            assert_eq!(out, [0.0; 8]);
        }
        assert!(mix(&[part(&song, 0.0, -endless, endless)], endless).duration() > 1e5);
    }

    #[test]
    fn the_same_arrangement_is_recognised() {
        let song = noise(1.0, 9000, 3);
        let copy = wave(song.samples.to_vec());
        let one = mix(&[part(&song, 0.0, 0.0, 1.0)], 2.0);
        assert!(one == mix(&[part(&song, 0.0, 0.0, 1.0)], 2.0));
        assert!(one != mix(&[part(&song, 0.0, 0.1, 1.0)], 2.0) && one != mix(&[part(&copy, 0.0, 0.0, 1.0)], 2.0));
        assert!(one != mix(&[part(&song, 0.0, 0.0, 1.0)], 2.5) && one != mix(&[], 2.0));
    }

    #[test]
    fn writes_a_sound_file_that_is_complete_or_not_there() {
        let folder = env::temp_dir().join(format!("mirrorbeat_mix_{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("混音.wav");
        let go = AtomicBool::new(false);
        let song = noise(3.0, 32_767, 4);
        let mix = mix(&[part(&song, 0.5, 0.25, 2.0), part(&song, 0.0, 1.0, 1.0)], 2.75);
        mix.write_wav(&path, &go).unwrap();
        let data = fs::read(&path).unwrap();
        let frames = 2 * SECOND + SECOND * 3 / 4;
        assert_eq!(data.len(), 44 + frames * 4);
        assert_eq!(data[4..8], (36 + frames as u32 * 4).to_le_bytes());
        assert_eq!(data[40..44], (frames as u32 * 4).to_le_bytes());
        let written = data[44..].as_chunks::<2>().0.iter().map(|bytes| i16::from_le_bytes(*bytes));
        assert!(written.zip(whole(&mix)).all(|(one, two)| f32::from(one) == (two * 32768.0).round().min(32767.0)));

        assert!(mix.write_wav(&path, &go).is_err(), "不能蓋掉已經有的檔案");
        assert_eq!(fs::read(&path).unwrap(), data);
        fs::remove_file(&path).unwrap();
        assert_eq!(mix.write_wav(&path, &AtomicBool::new(true)).unwrap_err(), CANCELLED);
        assert!(!path.exists(), "取消不能留下寫到一半的檔案");
        assert!(super::Mix::new(Vec::new(), 30_000.0, (0.0, 0.0)).write_wav(&path, &go).unwrap_err().contains("6 小時"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
