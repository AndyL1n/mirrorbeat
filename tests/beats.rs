//! 變速歌曲的拍點。聲音全部由程式產生。

use mirrorbeat::{
    beats::analyse,
    onset::{self, HOP, SAMPLE_RATE},
    planner::{align_to_beats, Schedule},
    tempo,
};

const RATE: f64 = SAMPLE_RATE as f64;
/// 偵測拍點與切點允許的時間誤差，單位是秒。
const CLOSE: f64 = 0.07;

/// 每次都一樣的雜訊，介於 -1 與 1。
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((self.0 >> 16) as f32 / 32768.0) - 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// 每拍一聲短音。
    Click,
    /// 大鼓與小鼓交替。
    Drums,
    /// 同上，每半拍再加一下腳踏鈸。
    Hats,
    /// 大鼓打 3-3-2 的切分節奏，第二、四拍小鼓。最容易誤認成別的速度。
    Syncopated,
}

/// 速度為 bpm(時間) 的拍點，一直排到 seconds。
fn beat_times(seconds: f64, bpm: impl Fn(f64) -> f64) -> Vec<f64> {
    let mut time = 0.3;
    let mut times = Vec::new();
    while time < seconds {
        times.push(time);
        time += 60.0 / bpm(time);
    }
    times
}

fn render(kind: Kind, times: &[f64], seconds: f64) -> Vec<f32> {
    let mut noise = Noise(7);
    let mut samples: Vec<f32> = (0..(seconds * RATE) as usize).map(|_| noise.next() * 0.004).collect();
    let mut hit = |time: f64, length: f64, sound: &mut dyn FnMut(f32) -> f32| {
        let start = (time * RATE) as usize;
        let count = (length * RATE) as usize;
        for (index, sample) in samples.iter_mut().skip(start).take(count).enumerate() {
            let time = index as f32 / SAMPLE_RATE as f32;
            *sample += sound(time) * (-5.0 * time / length as f32).exp();
        }
    };
    let tone = |pitch: f32| move |time: f32| (std::f32::consts::TAU * pitch * time).sin();
    let mut hiss = Noise(99);
    for (index, pair) in times.windows(2).enumerate() {
        let (time, step) = (pair[0], pair[1] - pair[0]);
        match kind {
            Kind::Click => hit(time, 0.03, &mut |t| tone(1500.0)(t) * 0.8),
            Kind::Drums | Kind::Hats => {
                if index % 2 == 0 {
                    hit(time, 0.15, &mut |t| tone(60.0)(t) * 0.8);
                } else {
                    hit(time, 0.12, &mut |_| hiss.next() * 0.5);
                }
                for part in [0.0, 0.5].into_iter().filter(|_| kind == Kind::Hats) {
                    hit(time + part * step, 0.03, &mut |_| hiss.next() * 0.12);
                }
            }
            Kind::Syncopated => {
                // 3-3-2：一小節八個半拍中的第 0、3、6 個。
                for part in [0, 1] {
                    if [0, 3, 6].contains(&(index % 4 * 2 + part)) {
                        hit(time + part as f64 * step / 2.0, 0.15, &mut |t| tone(60.0)(t) * 0.8);
                    }
                    hit(time + part as f64 * step / 2.0, 0.03, &mut |_| hiss.next() * 0.1);
                }
                if index % 2 == 1 {
                    hit(time, 0.12, &mut |_| hiss.next() * 0.4);
                }
            }
        }
    }
    samples
}

/// from 到 to 秒之間：偵測到的拍點有多少落在真正的拍點上，真正的拍點又有多少被找到。
fn shares(found: &[f64], truth: &[f64], (from, to): (f64, f64)) -> (f64, f64) {
    let share = |these: &[f64], those: &[f64]| {
        let inside: Vec<_> = these.iter().filter(|time| (from..to).contains(*time)).collect();
        let near = inside.iter().filter(|time| those.iter().any(|other| (other - **time).abs() <= CLOSE)).count();
        near as f64 / inside.len().max(1) as f64
    };
    (share(found, truth), share(truth, found))
}

const SECONDS: f64 = 60.0;
const HALF: f64 = SECONDS / 2.0;

fn jump(from: f64, to: f64) -> impl Fn(f64) -> f64 {
    move |time| if time < HALF { from } else { to }
}

fn ramp(from: f64, to: f64) -> impl Fn(f64) -> f64 {
    move |time| from + (to - from) * time / SECONDS
}

/// 整首只用一個速度的舊作法。bpm 是 None 就自動估計。
fn single(samples: &[f32], bpm: Option<f64>) -> Vec<f64> {
    let envelope = onset::envelope(samples).unwrap();
    let rate = RATE / HOP as f64;
    let bpm = bpm.unwrap_or_else(|| tempo::estimate(&envelope, rate).unwrap());
    let frames = tempo::track(&envelope, 60.0 * rate / bpm, 100.0).unwrap();
    frames.into_iter().map(|frame| frame as f64 / rate).collect()
}

/// 歌曲前半與後半的拍點精確率及召回率。
fn halves(found: &[f64], truth: &[f64]) -> [(f64, f64); 2] {
    [(0.0, HALF), (HALF, SECONDS)].map(|part| shares(found, truth, part))
}

type Curve = Box<dyn Fn(f64) -> f64>;

fn varying() -> Vec<(&'static str, Curve)> {
    vec![
        ("100→110", Box::new(jump(100.0, 110.0))),
        ("100→120", Box::new(jump(100.0, 120.0))),
        ("100→130", Box::new(jump(100.0, 130.0))),
        ("130→100", Box::new(jump(130.0, 100.0))),
        ("90→150", Box::new(jump(90.0, 150.0))),
        ("80→160", Box::new(jump(80.0, 160.0))),
        ("漸快 100→130", Box::new(ramp(100.0, 130.0))),
        ("漸快 80→150", Box::new(ramp(80.0, 150.0))),
    ]
}

const KINDS: [Kind; 4] = [Kind::Click, Kind::Drums, Kind::Hats, Kind::Syncopated];

#[test]
fn both_halves_of_a_song_that_changes_its_tempo_are_on_the_beat() {
    for kind in KINDS {
        for (name, bpm) in varying() {
            let truth = beat_times(SECONDS, bpm);
            let samples = render(kind, &truth, SECONDS);
            // 80 BPM 的半拍上有腳踏鈸時，聽起來和 160 BPM 一樣，要指定速度才分得出來。
            let doubtful = name == "80→160" && matches!(kind, Kind::Hats | Kind::Syncopated);
            let found = analyse(&samples, doubtful.then_some(80.0)).unwrap();
            for (hit, _) in halves(&found.beats, &truth) {
                assert!(hit >= 0.9, "{kind:?} {name}：{hit:.2}");
            }
            assert!(found.beats.windows(2).all(|pair| pair[0] < pair[1]), "{kind:?} {name}");
        }
    }
}

#[test]
fn a_steady_song_gives_the_same_beats_as_a_single_tempo() {
    for kind in KINDS {
        for bpm in [60.0, 85.0, 100.0, 130.0, 155.0, 175.0] {
            // 真人演奏會差個幾毫秒；中間還有一段幾乎沒有聲音。
            let mut shake = Noise(bpm as u32);
            let mut truth = beat_times(SECONDS, |_| bpm);
            truth.iter_mut().for_each(|time| *time += f64::from(shake.next()) * 0.012);
            let mut samples = render(kind, &truth, SECONDS);
            let place = |seconds: f64| (seconds * RATE) as usize;
            samples[place(25.0)..place(35.0)].iter_mut().for_each(|sample| *sample *= 0.01);
            for hint in [None, Some(bpm), Some(bpm * 2.0)] {
                assert_eq!(analyse(&samples, hint).unwrap().beats, single(&samples, hint), "{kind:?} {bpm} {hint:?}");
            }
        }
    }
}

/// 前奏只有輕輕的撥弦，switch 之後鼓組才大聲地進來。
///
/// played 是前奏的每一拍與每個半拍有聲音的機會，stray 是另外幾聲完全不在拍子上的音。
fn soft_opening(truth: &[f64], switch: f64, seed: u32, played: (f32, f32), stray: usize) -> Vec<f32> {
    let place = |seconds: f64| (seconds * RATE) as usize;
    let mut samples = render(Kind::Hats, truth, SECONDS);
    samples[..place(switch)].iter_mut().for_each(|sample| *sample = 0.0);
    let mut pluck = |time: f64, pitch: f32, volume: f32| {
        for (index, sample) in samples[place(time)..place(switch)].iter_mut().take(place(0.5)).enumerate() {
            let time = index as f32 / SAMPLE_RATE as f32;
            *sample += (std::f32::consts::TAU * pitch * time).sin() * (-8.0 * time).exp() * volume;
        }
    };
    let mut noise = Noise(seed);
    for pair in truth.windows(2).filter(|pair| pair[1] < switch) {
        for (part, chance) in [(0.0, played.0), (0.5, played.1)] {
            let (skip, volume) = (noise.next().abs() > chance, 0.03 + 0.03 * noise.next().abs());
            if !skip {
                pluck(pair[0] + part * (pair[1] - pair[0]) + 0.015 * f64::from(noise.next()), 220.0, volume);
            }
        }
    }
    for _ in 0..stray {
        pluck(f64::from(noise.next().abs()) * (switch - 1.0), 330.0, 0.045);
    }
    samples.iter_mut().for_each(|sample| *sample += noise.next() * 0.0005);
    samples
}

/// from 到 to 秒之間的平均拍距。
fn spacing(beats: &[f64], (from, to): (f64, f64)) -> f64 {
    let inside: Vec<_> = beats.iter().filter(|time| (from..to).contains(*time)).collect();
    (inside[inside.len() - 1] - inside[0]) / (inside.len() - 1) as f64
}

/// from 到 to 秒之間，追蹤拍點時依據的平均速度。
fn followed(samples: &[f32], hint: Option<f64>, (from, to): (f64, f64)) -> f64 {
    let rate = RATE / HOP as f64;
    let periods = tempo::follow(&onset::envelope(samples).unwrap(), rate, hint).unwrap().periods;
    let part = &periods[(from * rate) as usize..(to * rate) as usize];
    60.0 * rate * part.len() as f64 / part.iter().sum::<f64>()
}

#[test]
fn a_soft_opening_keeps_its_own_tempo() {
    const SWITCH: f64 = 27.0;
    let clear = [(88.0, 97.0), (92.0, 100.0), (100.0, 110.0), (110.0, 100.0)].map(|tempos| (tempos, (0.7, 0.2), 0, 0.9));
    // 聲音稀疏又有雜音時，曾經整首都套用後面的速度。
    let vague = ((92.0, 100.0), (0.5, 0.15), 10, 0.8);
    for ((slow, fast), played, stray, enough) in clear.into_iter().chain([vague]) {
        let truth = beat_times(SECONDS, |time| if time < SWITCH { slow } else { fast });
        for seed in 1..=6 {
            let samples = soft_opening(&truth, SWITCH, seed, played, stray);
            let found = analyse(&samples, None).unwrap().beats;
            for (part, bpm) in [((4.0, 24.0), slow), ((30.0, 58.0), fast)] {
                let (hit, _) = shares(&found, &truth, part);
                let tempo = followed(&samples, None, part);
                let close = (tempo / bpm - 1.0).abs() < 0.02;
                assert!(hit >= enough && close, "{slow}→{fast} {stray} {seed} {part:?}：{hit:.2} {tempo:.1}");
            }
        }
    }
}

#[test]
fn a_gentle_acceleration_is_followed_through_loud_and_quiet_parts() {
    for kind in KINDS {
        for (from, to) in [(90.0, 100.0), (88.0, 112.0), (112.0, 96.0)] {
            let truth = beat_times(SECONDS, ramp(from, to));
            let mut samples = render(kind, &truth, SECONDS);
            for (index, sample) in samples.iter_mut().enumerate() {
                // 開頭很輕，漸漸變大聲，途中再輕兩次。
                let time = index as f64 / RATE;
                let wave = 0.55 + 0.45 * (std::f64::consts::TAU * time / 20.0).cos();
                *sample *= ((0.1 + 0.9 * time / SECONDS) * wave) as f32;
            }
            // 大鼓、小鼓交替時可能隔一拍才有一個拍點，所以指定大概的速度。
            let found = analyse(&samples, Some(100.0)).unwrap().beats;
            for (hit, whole) in halves(&found, &truth) {
                assert!(hit >= 0.9 && whole >= 0.9, "{kind:?} {from}→{to}：{hit:.2} {whole:.2}");
            }
            // 頭尾各少看幾秒，那裡的拍點不一定有聲音。
            let change = |beats: &[f64]| spacing(beats, (2.0, 14.0)) / spacing(beats, (45.0, 57.0));
            let (change, real) = (change(&found), change(&truth));
            assert!((change / real - 1.0).abs() < 0.03, "{kind:?} {from}→{to}：{change:.3}，應為 {real:.3}");
            let tempo = |part| followed(&samples, Some(100.0), part);
            let change = tempo((45.0, 57.0)) / tempo((2.0, 14.0));
            assert!((change / real - 1.0).abs() < 0.03, "{kind:?} {from}→{to} 的速度曲線：{change:.3}，應為 {real:.3}");
        }
    }
}

#[test]
fn a_given_tempo_chooses_the_octave_and_still_follows_changes() {
    let truth = beat_times(SECONDS, jump(100.0, 120.0));
    let samples = render(Kind::Hats, &truth, SECONDS);
    let found = analyse(&samples, Some(100.0)).unwrap();
    assert_eq!(found.bpm, 100.0);
    for (hit, whole) in halves(&found.beats, &truth) {
        assert!(hit >= 0.9 && whole >= 0.9, "不是半速也不是倍速：{hit:.2} {whole:.2}");
    }
    // 只有一個速度可以跟的極端數值也照用。
    for bpm in [1.0, 30.0, 300.0, 1000.0] {
        assert_eq!(analyse(&samples, Some(bpm)).unwrap().bpm, bpm);
    }
    assert!(analyse(&samples, Some(0.5)).is_err() && analyse(&samples, Some(f64::NAN)).is_err());
}

/// 單一速度與局部速度的比較表，數字是拍點精確率及召回率的百分比。
#[test]
#[ignore = "手動比較單一速度與跟著變速的結果"]
fn compare_with_a_single_tempo() {
    for kind in KINDS {
        let steady: [(&str, Curve); 2] = [("固定 100", Box::new(|_| 100.0)), ("固定 130", Box::new(|_| 130.0))];
        for (name, bpm) in varying().into_iter().chain(steady) {
            let truth = beat_times(SECONDS, bpm);
            let samples = render(kind, &truth, SECONDS);
            let show = |beats: &[f64]| {
                halves(beats, &truth).map(|(hit, whole)| format!("{:3.0}/{:3.0}", hit * 100.0, whole * 100.0)).join("  ")
            };
            let start = std::time::Instant::now();
            let found = analyse(&samples, None).unwrap();
            let time = start.elapsed().as_secs_f64() * 1000.0;
            println!("{kind:?} {name}: {} -> {}  {:.1} BPM, {time:.0} ms", show(&single(&samples, None)), show(&found.beats), found.bpm);
        }
    }
}

#[test]
#[ignore = "手動量測 release 版分析五分鐘音樂的耗時"]
fn benchmark_five_minutes() {
    let samples = render(Kind::Hats, &beat_times(300.0, |time| 100.0 + time / 10.0), 300.0);
    let time = |work: &dyn Fn()| {
        let mut elapsed = [0.0; 5].map(|_: f64| {
            let start = std::time::Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1000.0
        });
        elapsed.sort_by(f64::total_cmp);
        elapsed[2]
    };
    println!("single tempo {:.0} ms", time(&|| drop(single(&samples, None))));
    println!("following {:.0} ms", time(&|| drop(analyse(&samples, None))));
}

#[test]
fn short_accelerations_keep_the_photos_on_the_detected_beat() {
    let jump_at = |switch: f64, slow: f64, fast: f64| -> Curve {
        Box::new(move |time| if time < switch { slow } else { fast })
    };
    let cases = [
        ("短前奏", 20.0, Kind::Click, jump_at(5.0, 76.0, 143.0), None, None, (1.0, 4.5), (7.0, 17.0)),
        ("漸快", 24.0, Kind::Hats, Box::new(|time| 73.0 + 82.0 * time / 24.0), None, None, (2.0, 8.0), (16.0, 22.0)),
        ("弱前奏", 30.0, Kind::Hats, jump_at(15.0, 90.0, 150.0), None, Some(15.0), (3.0, 12.0), (17.0, 28.0)),
        ("快段誤判為半速", 32.0, Kind::Hats, jump_at(10.0, 84.0, 165.0), None, None, (2.0, 8.0), (12.0, 29.0)),
        ("指定慢段速度", 32.0, Kind::Click, jump_at(10.0, 80.0, 160.0), Some(80.0), None, (2.0, 8.0), (12.0, 29.0)),
    ];
    for (name, seconds, kind, bpm, hint, soft_until, early, late) in cases {
        let truth = beat_times(seconds, bpm);
        let mut samples = render(kind, &truth, seconds);
        if let Some(soft_until) = soft_until {
            // 較輕的前奏仍有主拍，鼓組進來時不該把前奏帶成倍速。
            samples[..(soft_until * RATE) as usize].iter_mut().for_each(|sample| *sample *= 0.04);
        }
        let found = analyse(&samples, hint).unwrap();
        let plan = align_to_beats(&Schedule {
            duration: seconds,
            photos: truth.len() / 2 - 1,
            beats_per_photo: 2,
            holds: &[],
            fill_audio: false,
        }, &found.beats, 0, false).unwrap();
        assert!(plan.notice.is_none(), "{name}：{plan:?}");
        let cuts: Vec<_> = plan.spans.iter().map(|span| span.end).collect();
        for part in [early, late] {
            let (precision, recall) = shares(&found.beats, &truth, part);
            assert!(precision >= 0.9 && recall >= 0.9, "{name} {part:?}：{precision:.2}/{recall:.2}");
            assert!(shares(&cuts, &truth, part).0 >= 0.9, "{name} {part:?}：{cuts:?}");
            assert!((spacing(&cuts, part) / (2.0 * spacing(&truth, part)) - 1.0).abs() < 0.06,
                "{name} {part:?}：每張照片應停留兩拍");
        }
    }
}

#[test]
fn added_eighth_notes_keep_the_beat_but_a_real_doubling_changes_the_plan() {
    const END: f64 = 20.0;
    for (bpm, doubles, pitch, subdivision) in [
        (94.0, false, 2500.0, 0.55),
        (100.0, false, 2500.0, 0.55),
        (100.0, false, 2500.0, 0.60),
        (100.0, false, 176.0, 0.60),
        (106.0, false, 2500.0, 0.69),
        (80.0, true, 2500.0, 0.55),
        (100.0, true, 2500.0, 0.55),
    ] {
        let mut samples = vec![0.0; (END * RATE) as usize];
        let period = 60.0 / bpm;
        let mut time = 0.25;
        let mut truth = Vec::new();
        while time < END - 0.1 {
            let amplitude = if truth.len() % 4 == 0 { 1.1 } else { 0.85 };
            truth.push(time);
            decaying_tone(&mut samples, time, amplitude, 176.0, 0.09);
            if time > 8.0 && !doubles {
                decaying_tone(&mut samples, time + period / 2.0, subdivision, pitch, 0.042);
            }
            time += if time > 8.0 && doubles { period / 2.0 } else { period };
        }

        for hint in [None, Some(bpm)] {
            let found = analyse(&samples, hint).unwrap();
            if let Some(hint) = hint {
                assert_eq!(found.bpm, hint);
            }
            for part in [(1.0, 6.5), (9.5, 19.0)] {
                assert_eq!(shares(&found.beats, &truth, part), (1.0, 1.0), "{bpm} {doubles} {hint:?} {part:?}");
            }
            let plan = align_to_beats(&Schedule {
                duration: END,
                photos: truth.len() / 2 - 1,
                beats_per_photo: 2,
                holds: &[],
                fill_audio: false,
            }, &found.beats, 0, false).unwrap();
            let late: Vec<_> = plan.spans.iter().filter(|span| (10.0..13.5).contains(&span.start)).collect();
            let want = if doubles { period } else { 2.0 * period };
            assert!(late.len() >= 2);
            assert!(late.iter().all(|span| (span.end - span.start - want).abs() <= CLOSE), "{bpm} {doubles} {hint:?} {late:?}");
        }
    }
}

fn decaying_tone(samples: &mut [f32], at: f64, amplitude: f64, pitch: f64, duration: f64) {
    let start = (at * RATE).round() as usize;
    let length = (duration * RATE) as usize;
    for (i, sample) in samples.iter_mut().skip(start).take(length).enumerate() {
        let time = i as f64 / RATE;
        *sample += (amplitude * (std::f64::consts::TAU * pitch * time).sin()
            * (-5.0 * time / duration).exp()) as f32;
    }
}

#[test]
fn a_displaced_or_drifting_fast_beat_is_not_a_subdivision_of_the_opening() {
    for (bpm, end, change, offset, ratio, pitch, gain, length) in [
        (100.0, 24.0, 9.0, 0.080, (2.0, 2.0), 2500.0, 0.60, 0.042),
        (100.0, 24.0, 9.0, 0.126, (2.0, 2.0), 2500.0, 0.60, 0.042),
        (100.0, 24.0, 9.0, 0.180, (2.0, 2.0), 2500.0, 0.60, 0.042),
        (100.0, 24.0, 9.0, 0.0, (1.91, 2.07), 2500.0, 0.60, 0.042),
        (100.0, 24.0, 9.0, 0.040, (2.0, 2.04), 176.0, 0.60, 0.090),
        (93.0, 23.0, 7.4, 0.097, (2.0, 2.0), 850.0, 0.66, 0.053),
        (107.0, 35.0, 14.8, -0.111, (2.0, 2.0), 3850.0, 0.71, 0.035),
    ] {
        let period = 60.0 / bpm;
        let mut samples = vec![0.0; (end * RATE) as usize];
        let mut truth = Vec::new();
        let mut time = 0.25;
        while time < change {
            let gain = if truth.len() % 4 == 0 { 1.10 } else { 0.85 };
            decaying_tone(&mut samples, time, gain, 176.0, 0.09);
            truth.push(time);
            time += period;
        }
        time += offset;
        let mut beat = 0;
        while time < end - 0.10 {
            match beat % 4 {
                0 => decaying_tone(&mut samples, time, 1.10, 176.0, 0.09),
                2 => decaying_tone(&mut samples, time, 0.85, 176.0, 0.09),
                _ => decaying_tone(&mut samples, time, gain, pitch, length),
            }
            truth.push(time);
            let speed = ratio.0 + (ratio.1 - ratio.0) * (time - change) / (end - change);
            time += period / speed;
            beat += 1;
        }
        let check = (change + 2.5, end - 1.5);
        for hint in [None, Some(bpm)] {
            let found = analyse(&samples, hint).unwrap();
            let (precision, recall) = shares(&found.beats, &truth, check);
            assert!(precision >= 0.9 && recall >= 0.9, "{bpm} {offset} {ratio:?} {hint:?}：{precision:.2}/{recall:.2}");
            let plan = align_to_beats(&Schedule {
                duration: end,
                photos: truth.len() / 2 - 1,
                beats_per_photo: 2,
                holds: &[],
                fill_audio: false,
            }, &found.beats, 0, false).unwrap();
            let cuts: Vec<_> = plan.spans.iter().map(|span| span.end).collect();
            assert!(shares(&cuts, &truth, check).0 >= 0.9, "{bpm} {offset} {ratio:?} {hint:?}");
            assert!((spacing(&cuts, check) - 2.0 * spacing(&truth, check)).abs() <= CLOSE);
        }
    }
}

#[test]
fn a_brief_dip_in_the_main_beat_does_not_double_the_rest_of_the_song() {
    const END: f64 = 28.0;
    let mut samples = vec![0.0; (END * RATE) as usize];
    let mut truth = Vec::new();
    let mut time = 0.25;
    while time < END - 0.10 {
        let gain = if truth.len() % 4 == 0 { 1.10 } else { 0.85 };
        let duck = if (10.5..12.9).contains(&time) { 0.15 } else { 1.0 };
        decaying_tone(&mut samples, time, gain * duck, 176.0, 0.090);
        if time > 8.0 {
            decaying_tone(&mut samples, time + 0.30, 0.60, 176.0, 0.042);
        }
        truth.push(time);
        time += 0.60;
    }
    for hint in [None, Some(100.0)] {
        let found = analyse(&samples, hint).unwrap();
        assert_eq!(shares(&found.beats, &truth, (15.4, 27.0)), (1.0, 1.0), "{hint:?}");
        let plan = align_to_beats(&Schedule {
            duration: END, photos: 22, beats_per_photo: 2, holds: &[], fill_audio: false,
        }, &found.beats, 0, false).unwrap();
        assert!(plan.notice.is_none());
        let mut restored = plan.spans.iter().filter(|span| (15.5..18.5).contains(&span.start)).peekable();
        assert!(restored.peek().is_some());
        assert!(restored.all(|span| (span.end - span.start - 1.2).abs() <= CLOSE), "{hint:?}");
    }
}

#[test]
fn a_later_acceleration_does_not_promote_earlier_subdivisions() {
    const END: f64 = 31.0;
    let add_slow = |samples: &mut [f32], truth: &mut Vec<f64>, mut time, until| {
        while time < until {
            let gain = if truth.len() % 4 == 0 { 1.10 } else { 0.85 };
            decaying_tone(samples, time, gain, 176.0, 0.090);
            if time > 8.0 {
                decaying_tone(samples, time + 0.30, 0.60, 2500.0, 0.042);
            }
            truth.push(time);
            time += 0.60;
        }
        time
    };
    for change in [16.0, 22.0] {
        let mut opening = vec![0.0; (END * RATE) as usize];
        let mut opening_beats = Vec::new();
        let next = add_slow(&mut opening, &mut opening_beats, 0.25, change);
        for fast_until in [None, Some(END - 0.10), Some(change + 6.5)] {
            let mut samples = opening.clone();
            let mut truth = opening_beats.clone();
            let returning = fast_until.is_some_and(|until| until < END - 0.10);
            let end = if returning { 37.0 } else { END };
            samples.resize((end * RATE) as usize, 0.0);
            let mut sections = vec![((9.8, change - 1.5), 1.20)];
            if let Some(until) = fast_until {
                let mut time = next + 0.126;
                let mut beat = 0;
                while time < until {
                    match beat % 4 {
                        0 => decaying_tone(&mut samples, time, 1.10, 176.0, 0.090),
                        2 => decaying_tone(&mut samples, time, 0.85, 176.0, 0.090),
                        _ => decaying_tone(&mut samples, time, 0.60, 2500.0, 0.042),
                    }
                    truth.push(time);
                    time += 0.30;
                    beat += 1;
                }
                sections.push(((change + 1.5, until.min(end - 0.5) - 0.5), 0.60));
                if returning {
                    let resume = next + ((time - next) / 0.60).ceil() * 0.60;
                    add_slow(&mut samples, &mut truth, resume, end - 0.10);
                    sections.push(((resume + 1.5, end - 0.8), 1.20));
                }
            } else {
                add_slow(&mut samples, &mut truth, next, end - 0.10);
                sections.push(((change + 1.5, end - 1.0), 1.20));
            }
            for hint in [None, Some(100.0)] {
                let found = analyse(&samples, hint).unwrap();
                let schedule = Schedule {
                    duration: end, photos: truth.len() / 2 - 1, beats_per_photo: 2, holds: &[], fill_audio: false,
                };
                let expected = align_to_beats(&schedule, &truth, 0, false).unwrap();
                let actual = align_to_beats(&schedule, &found.beats, 0, false).unwrap();
                let cuts: Vec<_> = actual.spans.iter().map(|span| span.end).collect();
                let label = (change, fast_until, hint);
                assert!(actual.notice.is_none(), "{label:?}");
                for &(part, hold) in &sections {
                    let (precision, recall) = shares(&found.beats, &truth, part);
                    assert!(precision >= 0.9 && recall >= 0.9, "{label:?} {part:?}：{precision:.2}/{recall:.2}");
                    assert!((spacing(&cuts, part) - hold).abs() <= CLOSE, "{label:?} {part:?}：{cuts:?}");
                }
                let expected_end = expected.spans.last().unwrap().end;
                let actual_end = actual.spans.last().unwrap().end;
                let (early_margin, late_margin) = match (fast_until, returning) {
                    (Some(_), false) => (0.30 + CLOSE, 0.60 + CLOSE),
                    _ => (1.20 + CLOSE, 1.20 + CLOSE),
                };
                assert!((expected_end - early_margin..=expected_end + late_margin).contains(&actual_end),
                    "{label:?} end {actual_end:.3}/{expected_end:.3}");
            }
        }
    }
}

#[test]
fn a_returning_beat_grid_keeps_its_phase_after_a_long_passage() {
    const BPM: f64 = 108.0;
    const PERIOD: f64 = 60.0 / BPM;
    const END: f64 = 51.2;
    let mut samples = vec![0.0; (END * RATE) as usize];
    let mut truth = Vec::new();
    let mut time = PERIOD / 3.0;
    let add_slow = |samples: &mut [f32], truth: &mut Vec<f64>, time| {
        let gain = if truth.len() % 4 == 0 { 1.13 } else { 0.85 };
        decaying_tone(samples, time, gain, 188.0, 0.085);
        if time > 7.1 {
            decaying_tone(samples, time + PERIOD * 0.5, 0.65, 3600.0, 0.044);
        }
        truth.push(time);
    };
    while time < 29.1 {
        add_slow(&mut samples, &mut truth, time);
        time += PERIOD;
    }
    let next = time;
    time -= 0.105;
    let mut beat = 0;
    while time < 39.4 {
        match beat % 4 {
            0 => decaying_tone(&mut samples, time, 1.13, 188.0, 0.085),
            2 => decaying_tone(&mut samples, time, 0.85, 188.0, 0.085),
            _ => decaying_tone(&mut samples, time, 0.65, 3600.0, 0.044),
        }
        truth.push(time);
        time += PERIOD * 0.5;
        beat += 1;
    }
    time = next + ((time - next) / PERIOD).ceil() * PERIOD;
    while time < END - 0.1 {
        add_slow(&mut samples, &mut truth, time);
        time += PERIOD;
    }
    for hint in [None, Some(BPM)] {
        let found = analyse(&samples, hint).unwrap();
        for part in [(9.0, 27.5), (30.7, 38.4), (41.5, 50.2)] {
            let (precision, recall) = shares(&found.beats, &truth, part);
            assert!(precision >= 0.9 && recall >= 0.9, "{hint:?} {part:?}：{precision:.2}/{recall:.2}");
        }
    }
}
