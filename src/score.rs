//! 整支影片的時間表：把音樂軌上的拍點接成一條，再決定主畫面每個片段從什麼時候放到什麼時候。
//!
//! 只有照片時用 [`planner`] 的排法；混了影片或自訂秒數的片段才用這裡的。

use crate::{
    planner::{self, Schedule, Span},
    project::{Setup, Shot, Sound},
};

/// 接起兩首歌時，兩個拍點至少隔多少拍；太靠近的只留前面那個。
const CLOSEST: f64 = 0.6;
/// 比較時刻時容許的誤差。
const TINY: f64 = 1e-6;
/// 片段最短的秒數。
pub const SHORTEST: f64 = 0.05;

/// 排好的時間表。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    /// 會輸出的片段，依序是沒有標「不輸出」的前幾個。
    pub spans: Vec<Span>,
    /// 音樂放完了還沒輪到的片段，不會輸出。接在後面，只給時間軸畫出來看。
    pub rest: Vec<Span>,
    /// 影片裡的拍點，節拍效果與時間軸的刻度都用它。
    pub beats: Vec<f64>,
    /// 第一個片段從第幾個拍點開始數。照片是「略過前幾拍」；影片從第 0 秒就開始放，前奏裡的拍子是負的。
    pub first: i64,
    pub notice: Option<String>,
    /// 看到 notice 之後可以怎麼調整。音樂太短和太長時的建議剛好相反。
    pub advice: &'static str,
    /// 音樂有節拍可以跟；沒有就只能照固定的秒數排。
    pub follows: bool,
}

impl Score {
    /// 成品的長度。
    pub fn total(&self) -> f64 {
        self.spans.last().map_or(0.0, |span| span.end)
    }

    /// 最靠近 time 的是第幾個拍點。
    pub fn beat_at(&self, time: f64) -> usize {
        nearest(&self.beats, time)
    }

    /// time 落在第幾拍，兩個拍點之間是小數；沒有拍點的地方照最常見的速度往外推。
    pub fn beats_until(&self, time: f64) -> f64 {
        let next = self.beats.partition_point(|&beat| beat <= time);
        let before = next.checked_sub(1).map(|index| (index as f64, self.beats[index]));
        match (before, self.beats.get(next)) {
            (Some((index, start)), Some(end)) => index + (time - start) / (end - start),
            (Some((index, last)), None) => index + (time - last) / usual(&self.beats),
            (None, first) => (time - first.copied().unwrap_or(0.0)) / usual(&self.beats),
        }
    }

    /// 切點 time 是第幾拍。前奏沒有拍點，照同樣的速度往前數，會是負的。
    fn cut_at(&self, time: f64) -> i64 {
        match self.beats.first() {
            Some(&first) if time < first => (self.beats_until(time).round() as i64).max(-intro(&self.beats)),
            _ => self.beat_at(time) as i64,
        }
    }

    /// 第 place 個片段從第幾個拍點開始數。
    pub fn start_beat(&self, place: usize) -> i64 {
        match self.spans.get(place) {
            Some(span) if place > 0 => self.cut_at(span.start),
            _ => self.first,
        }
    }

    /// 每個片段現在各放幾拍。
    pub fn holds(&self) -> Vec<u32> {
        let count = |(place, span): (usize, &Span)| {
            (self.cut_at(span.end) - self.start_beat(place)).max(1) as u32
        };
        self.spans.iter().enumerate().map(count).collect()
    }
}

/// 音樂帶出來的節拍，時間都以影片計。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rhythm {
    pub beats: Vec<f64>,
    /// 帶拍子的音樂放完的時刻。
    pub end: f64,
}

/// 最靠近 time 的拍點。
fn nearest(beats: &[f64], time: f64) -> usize {
    let next = beats.partition_point(|&beat| beat <= time).min(beats.len().saturating_sub(1));
    match next.checked_sub(1) {
        Some(before) if time - beats[before] <= beats[next] - time => before,
        _ => next,
    }
}

/// 第一個拍點之前還放得下幾拍。
fn intro(beats: &[f64]) -> i64 {
    beats.first().map_or(0, |first| ((first / usual(beats) + TINY) as i64).min(100_000))
}

/// 最常見的一拍長度。
fn usual(beats: &[f64]) -> f64 {
    let mut gaps: Vec<f64> = beats.windows(2).map(|pair| pair[1] - pair[0]).collect();
    gaps.sort_by(f64::total_cmp);
    gaps.get(gaps.len() / 2).copied().unwrap_or(0.5).max(SHORTEST)
}

impl Sound {
    /// 這一段在影片裡的拍點。還沒分析到的部分先照同樣的速度補上。
    pub fn beats(&self) -> Vec<f64> {
        let Some(pulse) = &self.pulse else {
            return Vec::new();
        };
        let (Some(&first), Some(&last)) = (pulse.beats.first(), pulse.beats.last()) else {
            return Vec::new();
        };
        let (start, end) = self.range;
        let period = 60.0 / pulse.bpm.max(1.0);
        let early = (1..).map(|step| first - f64::from(step) * period).take_while(|&beat| beat >= start);
        let late = (1..).map(|step| last + f64::from(step) * period).take_while(|&beat| beat <= end);
        let mut beats: Vec<f64> = pulse
            .beats
            .iter()
            .copied()
            .chain(early.filter(|&beat| beat < pulse.covers.0))
            .chain(late.filter(|&beat| beat > pulse.covers.1))
            .filter(|beat| (start..=end).contains(beat))
            .map(|beat| beat - start + self.at)
            .collect();
        beats.sort_by(f64::total_cmp);
        beats
    }
}

impl Rhythm {
    /// 重疊的地方聽先開始的那一首，沒有音樂的地方照前後的速度補上。沒有任何一首有拍點就是 None。
    pub fn new<'a>(sounds: impl IntoIterator<Item = &'a Sound>) -> Option<Self> {
        let mut songs: Vec<(&Sound, Vec<f64>)> =
            sounds.into_iter().filter(|sound| sound.leads).map(|sound| (sound, sound.beats())).collect();
        songs.retain(|(_, beats)| beats.len() >= 2);
        songs.sort_by(|first, second| first.0.at.total_cmp(&second.0.at));
        let Self { mut beats, mut end } = Self::default();
        let mut period = 0.0;
        for (sound, own) in songs {
            let last = beats.last().copied();
            let from = last.map_or(0.0, |last| end.max(last + CLOSEST * period));
            let pace = usual(&own);
            let own = &own[own.partition_point(|&beat| beat < from - TINY)..];
            let Some(&first) = own.first() else {
                continue; // 整段都在前一首裡面。
            };
            match last {
                Some(last) => {
                    let count = ((first - last) / period).round().max(1.0);
                    beats.extend((1..count as u32).map(|step| last + (first - last) * f64::from(step) / count));
                }
                None => {
                    // 音樂還沒開始的那一段。音樂自己的前奏不補，照片會停到第一個拍點之後。
                    let before = (1..).map(|step| first - f64::from(step) * pace).take_while(|&beat| beat >= 0.0);
                    beats.extend(before.filter(|&beat| beat < sound.at - TINY));
                    beats.reverse();
                }
            }
            beats.extend(own);
            (end, period) = (sound.end(), pace);
        }
        (beats.len() >= 2).then_some(Self { beats, end })
    }
}

/// 一個片段要放多久。
#[derive(Clone, Copy, Debug)]
struct Slot {
    /// 拍數；None 是影片播完為止，固定節奏時不會這樣。
    hold: Option<u32>,
    /// 直接指定的秒數，不對拍。
    seconds: Option<f64>,
    /// 影片剩下的秒數，不能放得比它久。
    longest: Option<f64>,
}

impl Slot {
    fn new(shot: &Shot, setup: &Setup) -> Self {
        let own = Some(shot.hold).filter(|&hold| hold > 0);
        Self {
            hold: if shot.footage.is_some() && !setup.uniform { own } else { own.or(Some(setup.beats_per_photo.max(1))) },
            seconds: shot.seconds,
            longest: shot.footage.map(|footage| footage.rest()),
        }
    }

    /// 跟著拍子換的照片。鋪滿整首時只有它能伸縮。
    fn is_flexible(&self) -> bool {
        self.seconds.is_none() && self.longest.is_none()
    }

    /// 一拍 beat 秒時放多久，不管有沒有對到拍點。
    fn length(&self, beat: f64) -> f64 {
        let longest = self.longest.unwrap_or(f64::MAX);
        let wanted = self.seconds.or(self.hold.map(|hold| f64::from(hold) * beat)).unwrap_or(longest);
        wanted.min(longest).max(SHORTEST)
    }
}

/// 從 from 開始一個接一個排，不看拍點。end 是音樂放完的時刻，之後的不再排；None 是沒有限制。
fn queue(slots: &[Slot], beat: f64, from: f64, end: Option<f64>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for slot in slots {
        let start = spans.last().map_or(from, |span| span.end);
        let mut stop = start + slot.length(beat);
        if let Some(end) = end.filter(|_| slot.seconds.is_none()) {
            if start > end - SHORTEST {
                break;
            }
            stop = stop.min(end);
        }
        spans.push(Span { start, end: stop });
    }
    spans
}

/// 切點落在拍點上：照片放固定的拍數，影片放得下幾拍就放幾拍。自訂秒數的片段不對拍，下一個再回到拍點上。
/// 拍點用完就停下來，後面的片段排不進去。
fn on_beats(slots: &[Slot], beats: &[f64], offset: usize, fit: bool) -> Vec<Span> {
    let period = usual(beats);
    // 影片可能在前奏裡就播完了，沒有拍點的地方照同樣的速度往前補。
    let intro = intro(beats) as usize;
    let lead = (1..=intro).rev().map(|step| beats[0] - step as f64 * period);
    let grid: Vec<f64> = lead.chain(beats.iter().copied()).collect();
    let last = grid.len() - 1;
    // 從每個片段往後看：固定長度的片段要留幾拍，還有幾張、共幾份的照片要分剩下的。
    let mut ahead = vec![(0.0, 0_usize, 0.0)];
    for slot in slots.iter().rev() {
        let (mut fixed, mut photos, mut weight) = ahead[ahead.len() - 1];
        if slot.is_flexible() {
            photos += 1;
            weight += f64::from(slot.hold.unwrap_or(1));
        } else {
            fixed += (slot.length(period) / period).max(1.0);
        }
        ahead.push((fixed, photos, weight));
    }
    ahead.reverse();
    let mut spans: Vec<Span> = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let start = spans.last().map_or(0.0, |span| span.end);
        if slot.seconds.is_some() {
            spans.push(Span { start, end: start + slot.length(period) });
            continue;
        }
        // 第一張照片連同前奏一起放，從第一個拍點開始數。
        let from = if index == 0 && slot.is_flexible() { intro + offset } else { nearest(&grid, start) };
        let room = last.saturating_sub(from);
        let hold = slot.hold.unwrap_or(u32::MAX) as usize;
        let count = if let Some(longest) = slot.longest {
            let end = grid.partition_point(|&beat| beat <= start + longest + TINY);
            hold.min(end.saturating_sub(from + 1).max(1)).min(room)
        } else if fit {
            let (fixed, photos, weight) = ahead[index];
            let free = room as f64 - fixed;
            let share = (free * hold as f64 / weight).round_ties_even() as i64;
            share.min(free as i64 - (photos as i64 - 1)).max(1) as usize
        } else {
            hold
        };
        if count == 0 || count > room {
            break;
        }
        spans.push(Span { start, end: grid[from + count] });
    }
    spans
}

impl Setup {
    /// 照片是不是跟著這一段音樂換：它自己打開了，而且在指定的音樂軌上。
    pub fn guides(&self, sound: &Sound) -> bool {
        sound.leads && self.beat_track.is_none_or(|track| track == sound.track)
    }

    /// 照片要跟的節拍。時間軸、預覽與輸出都從這裡拿，才會是同一個來源。
    pub fn rhythm<'a>(&self, sounds: impl IntoIterator<Item = &'a Sound>) -> Option<Rhythm> {
        Rhythm::new(sounds.into_iter().filter(|sound| self.guides(sound)))
    }

    /// 排出每個片段的時間。shots 是要輸出的片段；rhythm 是音樂的節拍，沒有就照固定的秒數一個接一個。
    pub fn arrange(&self, shots: &[&Shot], rhythm: Option<&Rhythm>) -> Result<Score, String> {
        if shots.is_empty() {
            let beats = rhythm.map_or(Vec::new(), |rhythm| rhythm.beats.clone());
            return Ok(Score { beats, follows: rhythm.is_some(), ..Score::default() });
        }
        let base = self.beats_per_photo.max(1);
        let step = self.step / f64::from(base);
        let slots: Vec<Slot> = shots.iter().map(|shot| Slot::new(shot, self)).collect();
        let only_photos = slots.iter().all(Slot::is_flexible);
        let mut notice = None;
        let mut spans = match rhythm {
            Some(rhythm) if only_photos => {
                let mut holds: Vec<u32> = shots.iter().map(|shot| shot.hold).collect();
                if self.uniform {
                    holds.truncate(queue(&slots, step, 0.0, Some(rhythm.end)).len());
                }
                let schedule = Schedule {
                    duration: rhythm.end,
                    photos: holds.len(),
                    beats_per_photo: base,
                    holds: &holds,
                    fill_audio: self.fill_audio,
                };
                let plan = if self.uniform {
                    planner::uniform(&schedule, None, Some(self.step), 0.0)?
                } else {
                    planner::align_to_beats(&schedule, &rhythm.beats, self.offset as isize, self.fit)?
                };
                notice = plan.notice;
                plan.spans
            }
            Some(rhythm) if !self.uniform => on_beats(&slots, &rhythm.beats, self.offset as usize, self.fit),
            rhythm => queue(&slots, step, 0.0, rhythm.map(|rhythm| rhythm.end)),
        };
        let placed = spans.len();
        let Some(span) = spans.last_mut() else {
            return Err("音樂太短，連第一段都放不下。請把音樂拉長，或減少「每張幾拍」與「略過前幾拍」".into());
        };
        // 照片可以一直停到音樂結束；影片播完就沒有畫面了。
        if let Some(rhythm) = rhythm.filter(|_| self.fill_audio && slots[placed - 1].is_flexible()) {
            span.end = span.end.max(rhythm.end);
        }
        let total = span.end;
        let (beat, beats) = match rhythm.filter(|_| !self.uniform) {
            Some(rhythm) => (usual(&rhythm.beats), rhythm.beats.clone()),
            // 固定節奏從切點推，效果才會和換照片的時刻一致。
            None => (step, (0..=(total / step) as u32).map(|index| f64::from(index) * step).collect()),
        };
        let first = match rhythm {
            Some(_) if self.uniform => 0,
            Some(_) if slots[0].is_flexible() => i64::from(self.offset),
            Some(rhythm) => -intro(&rhythm.beats),
            None => 0,
        };
        let rest = queue(&slots[placed..], beat, total, None);
        if !rest.is_empty() {
            notice = Some(format!("音樂不夠長：放得下 {placed} 段，後面 {} 段不會輸出", rest.len()));
        }
        let longer = rest.is_empty() && rhythm.is_some_and(|rhythm| rhythm.end > total + SHORTEST);
        let advice = match () {
            _ if notice.is_none() => "",
            _ if longer => "把音樂剪短、多放幾張、調長「每張」的秒數，或勾選「最後一張撐到結尾」就會一起結束",
            _ if self.uniform => "把音樂拉長、減少片段或縮短「每張」的秒數就會全部放進去",
            _ if self.fit => "把音樂拉長或減少片段就會全部放進去",
            _ => "把音樂拉長、減少片段、調小「每張幾拍」或勾選「鋪滿整首」就會全部放進去",
        };
        Ok(Score { spans, rest, beats, first, notice, advice, follows: rhythm.is_some() })
    }

    /// 排不出來的時候（例如略過太多拍），照一般的長度一個接一個，只給時間軸畫出來看。
    pub fn unplaced(&self, shots: &[&Shot], rhythm: Option<&Rhythm>) -> Score {
        let base = self.beats_per_photo.max(1);
        let slots: Vec<Slot> = shots.iter().map(|shot| Slot::new(shot, self)).collect();
        let (beat, beats) = match rhythm.filter(|_| !self.uniform) {
            Some(rhythm) => (usual(&rhythm.beats), rhythm.beats.clone()),
            None => (self.step / f64::from(base), Vec::new()),
        };
        Score { rest: queue(&slots, beat, 0.0, None), beats, follows: rhythm.is_some(), ..Score::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Footage, Pulse};
    use std::sync::Arc;

    /// 每拍半秒的歌。
    fn song(at: f64, seconds: f64) -> Sound {
        let beats = (0..(seconds * 2.0) as u32).map(|beat| f64::from(beat) * 0.5).collect();
        Sound {
            at,
            pulse: Some(Pulse { bpm: 120.0, beats: Arc::new(beats), covers: (0.0, seconds), version: crate::beats::VERSION }),
            ..Sound::new("歌".into(), "song.wav".into(), (0.0, seconds))
        }
    }

    fn photo(hold: u32) -> Shot {
        Shot { hold, ..Shot::new("a.jpg".into()) }
    }

    fn video(seconds: f64) -> Shot {
        Shot { footage: Some(Footage { start: 1.0, ..Footage::new(1.0 + seconds) }), ..Shot::new("a.mp4".into()) }
    }

    fn arrange(setup: &Setup, shots: &[Shot], sounds: &[Sound]) -> Score {
        setup.arrange(&shots.iter().collect::<Vec<_>>(), Rhythm::new(sounds).as_ref()).unwrap()
    }

    fn ends(score: &Score) -> Vec<f64> {
        score.spans.iter().map(|span| (span.end * 1000.0).round() / 1000.0).collect()
    }

    /// 每張一拍、不鋪滿。
    fn plain() -> Setup {
        Setup { fit: false, beats_per_photo: 1, ..Setup::default() }
    }

    #[test]
    fn videos_play_as_many_whole_beats_as_they_last() {
        let shots = [photo(0), video(1.7), photo(2), Shot { hold: 2, ..video(1.7) }, video(0.2), photo(0)];
        let score = arrange(&plain(), &shots, &[song(0.0, 10.0)]);
        assert_eq!(ends(&score), [0.5, 2.0, 3.0, 4.0, 4.5, 5.0]);
        assert_eq!(score.holds(), [1, 3, 2, 2, 1, 1]);
        assert!(score.rest.is_empty() && score.notice.is_none() && score.beats.len() == 20);
        assert!(score.spans.windows(2).all(|pair| pair[0].end == pair[1].start));
    }

    #[test]
    fn own_seconds_are_exact_and_the_next_one_returns_to_the_beat() {
        let own = |seconds, shot: Shot| Shot { seconds: Some(seconds), ..shot };
        let shots = [own(0.7, photo(0)), photo(0), own(1.3, video(5.0)), photo(2), own(9.0, video(1.0)), photo(0)];
        let score = arrange(&plain(), &shots, &[song(0.0, 10.0)]);
        // 1.0 + 1.3 = 2.3，離 2.5 比較近，再放兩拍。
        assert_eq!(ends(&score), [0.7, 1.0, 2.3, 3.5, 4.5, 5.0]);
    }

    #[test]
    fn photos_share_what_the_videos_leave() {
        let setup = Setup { fit: true, ..plain() };
        let shots = [photo(0), video(3.2), photo(3), photo(0), video(1.0)];
        let score = arrange(&setup, &shots, &[song(0.0, 10.0)]);
        // 19 拍扣掉影片的 6 與 2 拍，剩下的 11 拍照 1：3：1 分。
        assert_eq!(score.holds(), [2, 6, 7, 2, 2]);
        assert_eq!(score.total(), 9.5);
        // 影片已經佔滿時，每張照片仍有一拍。
        let score = arrange(&setup, &[photo(0), video(8.0), photo(0), photo(0)], &[song(0.0, 10.0)]);
        assert_eq!(score.holds(), [1, 16, 1, 1]);
    }

    #[test]
    fn clips_that_no_longer_fit_come_after_the_music() {
        let shots = [photo(0), video(1.0), photo(4), photo(0)];
        let score = arrange(&plain(), &shots, &[song(0.0, 3.0)]);
        assert_eq!((ends(&score), score.rest.len()), (vec![0.5, 1.5], 2));
        assert_eq!(score.rest, [Span { start: 1.5, end: 3.5 }, Span { start: 3.5, end: 4.0 }]);
        assert!(score.notice.unwrap().contains("後面 2 段"));
        // 音樂快結束時的影片只放到最後一拍；自訂的秒數照使用者的意思。
        assert_eq!(ends(&arrange(&plain(), &[photo(4), video(5.0)], &[song(0.0, 3.0)])), [2.0, 2.5]);
        let own = Shot { seconds: Some(4.0), ..video(5.0) };
        assert_eq!(ends(&arrange(&plain(), &[photo(4), own], &[song(0.0, 3.0)])), [2.0, 6.0]);
        // 固定節奏也一樣，不會因為照片太多而失敗。
        let setup = Setup { uniform: true, step: 0.8, ..plain() };
        let score = arrange(&setup, &[photo(0), photo(0), photo(0), photo(0), photo(0)], &[song(0.0, 2.0)]);
        assert_eq!((ends(&score), score.rest.len()), (vec![0.8, 1.6, 2.0], 2));
    }

    #[test]
    fn a_fixed_rhythm_gives_photos_and_videos_the_same_length() {
        let setup = Setup { uniform: true, step: 0.8, ..plain() };
        let shots = [photo(0), video(2.5), photo(0), video(0.3), photo(0)];
        // 影片不夠長時只能放到播完。
        assert_eq!(ends(&arrange(&setup, &shots, &[song(0.0, 9.0)])), [0.8, 1.6, 2.4, 2.7, 3.5]);
        assert_eq!(ends(&arrange(&setup, &shots, &[])), [0.8, 1.6, 2.4, 2.7, 3.5]);
    }

    #[test]
    fn works_without_music() {
        let setup = Setup { step: 0.8, ..plain() };
        let score = arrange(&setup, &[photo(0), video(2.5), photo(2)], &[]);
        assert_eq!((ends(&score), &score.beats[..3]), (vec![0.8, 3.3, 4.9], &[0.0, 0.8, 1.6][..]));
        // 還沒分析完，或不帶拍子的音樂，都當成沒有。
        let unknown = Sound { pulse: None, ..song(0.0, 3.0) };
        let quiet = Sound { leads: false, ..song(0.0, 3.0) };
        assert_eq!(arrange(&setup, &[photo(0), video(2.5), photo(2)], &[unknown, quiet]), score);
        assert_eq!(arrange(&setup, &[], &[]).total(), 0.0);
    }

    #[test]
    fn the_advice_matches_what_is_wrong() {
        let photos = |count| vec![photo(0); count];
        let fixed = Setup { uniform: true, step: 1.0, ..plain() };
        // 音樂比較長：不能再叫人把它拉長。
        let score = arrange(&fixed, &photos(3), &[song(0.0, 10.0)]);
        assert!(score.notice.is_some() && score.rest.is_empty() && score.follows);
        assert!(score.advice.contains("音樂剪短") && !score.advice.contains("拉長"), "{}", score.advice);
        // 音樂比較短：有的整張放不下，有的只是最後一張被截短。
        for count in [4, 5] {
            let score = arrange(&fixed, &photos(count), &[song(0.0, 3.5)]);
            assert!(score.notice.is_some() && score.advice.contains("音樂拉長"), "{count} 張：{}", score.advice);
        }
        let score = arrange(&plain(), &photos(20), &[song(0.0, 3.0)]);
        assert!(score.advice.contains("調小「每張幾拍」"));
        let score = arrange(&Setup { fit: true, ..plain() }, &photos(20), &[song(0.0, 3.0)]);
        assert!(score.advice.contains("音樂拉長") && !score.advice.contains("鋪滿"), "已經鋪滿了");
        // 剛好的時候沒有話要說；沒有音樂就沒有拍子可以跟。
        assert_eq!(arrange(&plain(), &photos(3), &[song(0.0, 3.0)]).advice, "");
        assert!(!arrange(&plain(), &photos(3), &[]).follows);
    }

    #[test]
    fn everything_is_still_drawn_when_nothing_fits() {
        let setup = Setup { offset: 100, ..plain() };
        let (shots, rhythm) = ([photo(0), video(1.0)], Rhythm::new(&[song(0.0, 3.0)]));
        let shots: Vec<&Shot> = shots.iter().collect();
        assert!(setup.arrange(&shots, rhythm.as_ref()).is_err());
        let score = setup.unplaced(&shots, rhythm.as_ref());
        assert_eq!(score.rest, [Span { start: 0.0, end: 0.5 }, Span { start: 0.5, end: 1.5 }]);
        assert!(score.spans.is_empty() && score.beats.len() == 6);
    }

    #[test]
    fn several_songs_become_one_rhythm() {
        let beats = |sounds: &[Sound]| Rhythm::new(sounds).unwrap();
        // 音樂從第 2 秒開始，前面照同樣的速度補上。
        let rhythm = beats(&[song(2.0, 3.0)]);
        assert_eq!((&rhythm.beats[..6], rhythm.end), (&[0.0, 0.5, 1.0, 1.5, 2.0, 2.5][..], 5.0));
        // 重疊的部分聽先開始的；短短一段音效不會打亂。
        let mut second = song(2.6, 4.0);
        let effect = song(1.1, 1.0);
        let rhythm = beats(&[second.clone(), song(0.0, 3.0), effect]);
        assert_eq!(rhythm.beats[4..8], [2.0, 2.5, 3.1, 3.6]);
        assert_eq!(rhythm.end, 6.6);
        // 中間空了一段，平均補滿。
        second.at = 4.2;
        let rhythm = beats(&[song(0.0, 3.0), second]);
        let gaps: Vec<f64> = rhythm.beats.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(gaps.iter().all(|gap| (0.4..0.6).contains(gap)), "{gaps:?}");
        assert_eq!((rhythm.beats.len(), rhythm.end), (6 + 2 + 8, 8.2));
    }

    #[test]
    fn one_track_can_be_the_only_source() {
        // 從頭到尾重疊的兩首，第二軌慢一半。
        let slow = (0..10).map(|beat| f64::from(beat) + 0.25).collect();
        let slow = Pulse { bpm: 60.0, beats: Arc::new(slow), covers: (0.0, 10.0), version: crate::beats::VERSION };
        let sounds = [song(0.0, 10.0), Sound { track: 1, pulse: Some(slow), ..song(0.0, 10.0) }];
        let from = |beat_track| Setup { beat_track, ..plain() }.rhythm(&sounds);
        assert_eq!(from(None), Rhythm::new(&sounds), "沒有指定就和以前一樣");
        assert_eq!(from(Some(0)), Rhythm::new(&sounds[..1]));
        assert_eq!(from(Some(1)), Rhythm::new(&sounds[1..]));
        assert_eq!(from(Some(1)).unwrap().beats[..3], [0.25, 1.25, 2.25]);
        assert_eq!(from(Some(2)), None);
        // 指定的那一軌裡，自己關掉的仍然不算。
        let quiet = [sounds[0].clone(), Sound { leads: false, ..sounds[1].clone() }];
        assert_eq!(Setup { beat_track: Some(1), ..plain() }.rhythm(&quiet), None);
    }

    #[test]
    fn beats_follow_the_part_that_is_used() {
        let mut sound = Sound { range: (1.2, 3.1), at: 10.0, ..song(0.0, 8.0) };
        let rounded = |sound: &Sound| sound.beats().iter().map(|beat| (beat * 100.0).round() / 100.0).collect::<Vec<_>>();
        assert_eq!(rounded(&sound), [10.3, 10.8, 11.3, 11.8]);
        // 拉長到還沒分析過的地方，先照同樣的速度補；已經分析過的前奏不補。
        sound.pulse = Some(Pulse { bpm: 120.0, beats: Arc::new(vec![2.0, 2.5]), covers: (1.0, 3.0), version: crate::beats::VERSION });
        sound.range = (0.0, 4.2);
        sound.at = 0.0;
        assert_eq!(rounded(&sound), [0.0, 0.5, 2.0, 2.5, 3.5, 4.0]);
        sound.pulse = Some(Pulse { bpm: 120.0, beats: Arc::new(Vec::new()), covers: (1.0, 3.0), version: crate::beats::VERSION });
        assert!(sound.beats().is_empty());
    }

    #[test]
    fn a_video_can_end_during_the_intro() {
        let mut intro = song(0.0, 10.0);
        intro.pulse = Some(Pulse { bpm: 120.0, beats: Arc::new((8..20).map(|beat| f64::from(beat) * 0.5).collect()), covers: (0.0, 10.0), version: crate::beats::VERSION });
        let sounds = [intro];
        let score = arrange(&plain(), &[video(1.6), photo(0), photo(0)], &sounds);
        assert_eq!(ends(&score), [1.5, 2.0, 2.5]);
        // 第一個拍點在第 4 秒，也就是第 8 拍；影片從頭開始放，不是從第一個拍點才開始數。
        assert_eq!((score.first, score.holds()), (-8, vec![3, 1, 1]));
        // 第一張照片停過整段前奏，和只有照片時一樣。
        assert_eq!(ends(&arrange(&plain(), &[photo(0), video(1.0)], &sounds)), [4.5, 5.5]);
        assert_eq!(ends(&arrange(&plain(), &[photo(0), photo(0)], &sounds)), [4.5, 5.0]);
        let setup = Setup { offset: 2, fill_audio: true, ..plain() };
        assert_eq!(ends(&arrange(&setup, &[photo(0), video(1.0), photo(0)], &sounds)), [5.5, 6.5, 10.0]);
    }
}
