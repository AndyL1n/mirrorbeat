//! 變速歌曲的拍點。聲音全部由程式產生。

use mirrorbeat::{
    beats::analyse,
    onset::{self, HOP, SAMPLE_RATE},
    tempo,
};

const RATE: f64 = SAMPLE_RATE as f64;
/// 切點離真正的拍點多近才算準。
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

/// 歌曲的前半與後半；切點落在真正拍點上的比例。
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

/// 修改前後的比較表，數字是「切點落在拍點上／找到的拍點」的百分比。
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
