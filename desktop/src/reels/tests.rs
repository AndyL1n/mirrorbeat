//! 影片預覽的測試：不開視窗，素材由 FFmpeg 當場產生，每一格都寫著自己的編號。

use super::*;
use mirrorbeat::{ffmpeg, video};
use std::{fs, sync::atomic::AtomicBool};

const SIZE: Size = Size { width: 160, height: 96 };

type Clip = (Arc<PathBuf>, Info);

struct Bench {
    folder: PathBuf,
    program: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Option<Self> {
        let Some(program) = ffmpeg::find() else {
            eprintln!("略過：找不到 FFmpeg");
            return None;
        };
        let folder = std::env::temp_dir().join(format!("mirrorbeat_reels_{}_{name}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Some(Self { folder, program })
    }

    fn clip(&self, name: &str, rate: u32, frames: u32) -> Clip {
        let path = self.folder.join(name);
        let source = format!(
            "nullsrc=s=160x96:r={rate},trim=end_frame={frames},\
             geq=lum='if(mod(floor(N/pow(2,floor(X/16))),2),235,16)':cb=128:cr=128,format=yuv420p"
        );
        let mut command = ffmpeg::command(&self.program);
        command.args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", &source, "-c:v", "libx264"]);
        command.args(["-preset", "ultrafast", "-crf", "16", "-g", "250"]).arg(&path);
        let go = AtomicBool::new(false);
        ffmpeg::capture(&mut command, &go, None).unwrap();
        let info = video::probe(&self.program, &path, &go).unwrap();
        (Arc::new(path), info)
    }

    fn reels(&self) -> Reels {
        Reels::new(egui::Context::default())
    }

    /// 像介面一樣一直登記同樣的畫面，直到條件成立。
    fn show(&self, reels: &mut Reels, wants: &[Want], ready: impl Fn(&Reels) -> bool) {
        let started = Instant::now();
        loop {
            reels.want(Some(&self.program), wants.to_vec());
            if ready(reels) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "等太久：{:?}", number_of(reels, &wants[0]));
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.folder).expect("沒有 FFmpeg 還開著測試用的檔案");
    }
}

fn want((path, info): &Clip, time: f64, playing: bool) -> Want {
    Want { path: path.clone(), info: info.clone(), time, playing, size: SIZE, rate: 30 }
}

fn number(bgr: &[u8]) -> i64 {
    let row = SIZE.height as usize / 2 * SIZE.width as usize;
    (0..10).filter(|bit| bgr[(row + bit * 16 + 8) * 3] > 128).map(|bit| 1 << bit).sum()
}

fn number_of(reels: &Reels, want: &Want) -> Option<i64> {
    Some(number(&reels.get(want)?))
}

/// 登記的畫面與往前準備的部分都好了。
fn is_ready(reels: &Reels) -> bool {
    let (state, now) = (reels.shared.lock(), Instant::now());
    let mut targets = state.targets.iter();
    targets.all(|target| (target.playing || target.is_settled(now)) && state.missing(target, now).is_none())
}

fn open_files(reels: &Reels) -> usize {
    reels.shared.lock().lanes.iter().filter(|lane| lane.film.is_some()).count()
}

#[test]
fn a_paused_picture_is_exact_and_stays_the_same() {
    let Some(bench) = Bench::new("paused") else { return };
    // 60 fps 的影片放在 30 fps 的專案，每兩格取一格；停下來時仍然要是準確的那一格。
    let clip = bench.clip("60.mp4", 60, 240);
    let mut reels = bench.reels();
    for (time, expected) in [(1.25, 75), (1.0, 60), (2.35, 141), (3.99, 239), (0.0, 0)] {
        let here = want(&clip, time, false);
        bench.show(&mut reels, std::slice::from_ref(&here), |reels| {
            number_of(reels, &here) == Some(expected) && is_ready(reels)
        });
        let (first, second) = (reels.get(&here).unwrap(), reels.get(&here).unwrap());
        assert!(Arc::ptr_eq(&first, &second), "同一個畫面要是同一份");
        // 接下來的幾格已經先準備好，按下播放就能馬上動。
        for ahead in 1..=8 {
            let index = (expected + ahead * 2).min(239);
            let shown = number_of(&reels, &want(&clip, time + ahead as f64 / 30.0, true)).unwrap();
            assert!((index - 1..=index).contains(&shown), "{time} 之後第 {ahead} 格是 {shown}，應該是 {index}");
        }
    }
    assert!(open_files(&reels) <= 2, "只看一支影片，不需要開很多次");
}

#[test]
fn playing_goes_on_in_order() {
    let Some(bench) = Bench::new("playing") else { return };
    let clip = bench.clip("30.mp4", 30, 150);
    let mut reels = bench.reels();
    let start = want(&clip, 0.5, false);
    bench.show(&mut reels, std::slice::from_ref(&start), is_ready);
    let (started, mut shown) = (Instant::now(), Vec::new());
    while started.elapsed() < Duration::from_secs(3) {
        let now = want(&clip, 0.5 + started.elapsed().as_secs_f64(), true);
        let expected = clip.1.frame_at(now.time);
        let picture = number_of(&reels, &now).expect("播放中一直有畫面");
        assert!(picture <= expected, "不能先看到後面的畫面：{picture}，應該是 {expected}");
        shown.push((expected, picture));
        reels.want(Some(&bench.program), vec![now]);
        thread::sleep(Duration::from_millis(16));
    }
    assert!(shown.is_sorted_by_key(|(_, picture)| *picture), "{shown:?}");
    let late = shown.iter().filter(|(expected, picture)| expected - picture > 3).count();
    assert!(late * 5 < shown.len(), "{} 次裡有 {late} 次跟不上：{shown:?}", shown.len());
    assert_eq!(open_files(&reels), 1);
}

#[test]
fn the_next_clip_is_ready_before_the_cut() {
    let Some(bench) = Bench::new("cut") else { return };
    let (first, second) = (bench.clip("一.mp4", 30, 120), bench.clip("二.mp4", 30, 120));
    let mut reels = bench.reels();
    bench.show(&mut reels, &[want(&first, 3.0, false), want(&second, 1.0, false)], is_ready);
    bench.show(&mut reels, &[want(&first, 3.2, true), want(&second, 1.0, false)], is_ready);
    // 不再登記，只看已經有的：剪接點之後的每一格都要馬上拿得到。
    for tick in 0..=10 {
        let now = want(&second, 1.001 + f64::from(tick) / 30.0, true);
        assert_eq!(number_of(&reels, &now), Some(30 + i64::from(tick)));
    }
    // 換過去之後接著往下讀，前一支過一會兒就關掉。
    bench.show(&mut reels, &[want(&second, 1.3, true)], |reels| is_ready(reels) && open_files(reels) == 1);
}

#[test]
fn scrubbing_shows_the_latest_position() {
    let Some(bench) = Bench::new("scrub") else { return };
    let clip = bench.clip("長.mp4", 30, 1000);
    let mut reels = bench.reels();
    let first = want(&clip, 0.0, false);
    bench.show(&mut reels, std::slice::from_ref(&first), |reels| reels.get(&first).is_some());
    let mut different = Vec::new();
    for step in 0..150 {
        let now = want(&clip, f64::from(step * 7919 % 1000) / 30.0, false);
        different.push(number_of(&reels, &now).expect("拉動時一直有最接近的畫面"));
        reels.want(Some(&bench.program), vec![now]);
        assert!(open_files(&reels) <= 3);
        thread::sleep(Duration::from_millis(10));
    }
    different.sort_unstable();
    different.dedup();
    assert!(different.len() > 3, "拉動時畫面要跟著更新：{different:?}");
    let here = want(&clip, 12.34, false);
    bench.show(&mut reels, std::slice::from_ref(&here), |reels| number_of(reels, &here) == Some(370));

    // 慢慢往回拉：一次多讀前面幾格，不必每一格都重新開檔。
    let opened = reels.shared.lock().opened;
    for back in 1..=60 {
        let now = want(&clip, 12.34 - f64::from(back) / 30.0, false);
        let expected = 370 - i64::from(back);
        bench.show(&mut reels, std::slice::from_ref(&now), |reels| number_of(reels, &now) == Some(expected));
    }
    let opened = reels.shared.lock().opened - opened;
    assert!(opened <= 20, "往回 60 格開了 {opened} 次檔案");
}

#[test]
fn everything_ends_with_the_reels() {
    let Some(bench) = Bench::new("end") else { return };
    let clips: Vec<Clip> = (0..5).map(|index| bench.clip(&format!("{index}.mp4"), 30, 300)).collect();
    let wants: Vec<Want> = clips.iter().map(|clip| want(clip, 2.0, false)).collect();
    // 正在開檔、讀到一半與已經停下來的都有。
    for pause in [0, 60, 700] {
        let mut reels = bench.reels();
        reels.want(Some(&bench.program), wants.clone());
        thread::sleep(Duration::from_millis(pause));
        let started = Instant::now();
        drop(reels);
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        let moved = bench.folder.join("搬走.mp4");
        for (path, _) in &clips {
            fs::rename(path.as_ref(), &moved).expect("檔案已經放開");
            fs::rename(&moved, path.as_ref()).unwrap();
        }
    }
    let mut reels = bench.reels();
    bench.show(&mut reels, &wants[..2], is_ready);
    reels.clear();
    assert!(reels.get(&wants[0]).is_none());
    let started = Instant::now();
    while open_files(&reels) > 0 {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn damaged_files_are_reported_and_not_tried_all_the_time() {
    let Some(bench) = Bench::new("damaged") else { return };
    let (path, info) = bench.clip("好.mp4", 30, 90);
    let mut reels = bench.reels();
    // 長度說得太長：顯示真正的最後一格。
    let long = (path.clone(), Info { seconds: 20.0, ..info.clone() });
    let end = want(&long, 19.0, false);
    bench.show(&mut reels, std::slice::from_ref(&end), |reels| {
        number_of(reels, &end) == Some(89) && is_ready(reels)
    });

    let broken = bench.folder.join("壞.mp4");
    fs::write(&broken, vec![7; 5000]).unwrap();
    let broken = want(&(Arc::new(broken), info.clone()), 1.0, false);
    let good = want(&(path, info), 1.0, false);
    let both = [broken.clone(), good.clone()];
    bench.show(&mut reels, &both, |reels| reels.problem(&broken).is_some() && number_of(reels, &good) == Some(30));
    assert!(reels.get(&broken).is_none() && reels.problem(&good).is_none());
    let opened = reels.shared.lock().opened;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        reels.want(Some(&bench.program), both.to_vec());
        thread::sleep(Duration::from_millis(5));
    }
    assert!(reels.shared.lock().opened <= opened + 2, "壞掉的檔案不能一直重試");
}

/// 只看分配的規則，不執行 FFmpeg。
#[test]
fn work_goes_to_the_lane_that_is_already_near() {
    let Some(bench) = Bench::new("plan") else { return };
    let (path, info) = bench.clip("短.mp4", 30, 30);
    let info = Info { seconds: 100.0, ..info };
    let film = |name: &str| (Arc::new(path.with_file_name(name)), info.clone());
    let mut now = Instant::now();
    let mut state = State::new(now);
    state.program = Some(bench.program.clone());
    let opened = |step: Step| match step {
        Step::Open(order) => Some((order.path.file_stem().unwrap().to_string_lossy().into_owned(), order.first)),
        _ => None,
    };
    let picture = || vec![0; 3];

    // 停在第 10 秒：先要那一格，停穩之後再往前準備 0.4 秒。
    let a = film("a");
    state.aim(&[want(&a, 10.0, false)], now);
    assert_eq!(opened(state.plan(0, now)), Some(("a".into(), 300)));
    assert!(matches!(state.plan(1, now), Step::Rest(Some(_))), "其他條等它就好");
    assert!(state.finish(0, Ok(true), picture(), now), "看得到的畫面更新了");
    assert!(matches!(state.plan(0, now), Step::Rest(Some(_))), "還在拉動時只要這一格");
    now += SETTLED;
    let mut count = 0;
    while matches!(state.plan(0, now), Step::Read) {
        assert!(!state.finish(0, Ok(true), picture(), now), "往前準備的不必更新介面");
        count += 1;
    }
    assert_eq!(count, 12);

    // 開始播放與稍微往後拉都接著讀，跳遠了才重新開檔，而且用同一條。
    state.aim(&[want(&a, 10.3, true)], now);
    assert!(matches!(state.plan(0, now), Step::Read));
    state.finish(0, Ok(true), picture(), now);
    state.aim(&[want(&a, 10.9, false)], now);
    assert!(matches!(state.plan(1, now), Step::Rest(_)) && matches!(state.plan(0, now), Step::Read));
    state.finish(0, Ok(true), picture(), now);
    state.aim(&[want(&a, 50.0, false)], now);
    assert!(matches!(state.plan(1, now), Step::Rest(_)));
    assert_eq!(opened(state.plan(0, now)), Some(("a".into(), 1500)));
    // 還沒開好又拉走：再開一個，但不會越開越多。
    state.aim(&[want(&a, 70.0, false)], now);
    assert_eq!(opened(state.plan(1, now)), Some(("a".into(), 2100)));
    state.aim(&[want(&a, 20.0, false)], now);
    assert!(matches!(state.plan(2, now), Step::Rest(_)));
    state.finish(0, Ok(true), picture(), now);
    assert_eq!(opened(state.plan(0, now)), Some(("a".into(), 591)), "往回拉，從更早一點的地方讀起");
    // 播放中才開檔，從開好時播放頭的位置讀起。
    let mut late = State::new(now);
    late.program = Some(bench.program.clone());
    late.aim(&[want(&a, 10.0, true)], now);
    assert_eq!(opened(late.plan(0, now)), Some(("a".into(), 309)));

    // 前一段讀下去就是後一段，同一支影片只要一條。
    let mut split = State::new(now);
    split.program = Some(bench.program.clone());
    split.aim(&[want(&a, 10.0, true), want(&a, 10.5, false)], now);
    assert_eq!(opened(split.plan(0, now)), Some(("a".into(), 309)));
    split.finish(0, Ok(true), picture(), now);
    assert!(matches!(split.plan(1, now), Step::Rest(_)), "不必另外開檔");

    // 五支影片只有四條：第五支等到有人準備好。
    let names = ["a", "b", "c", "d", "e"];
    let mut busy = State::new(now);
    busy.program = Some(bench.program.clone());
    let wants: Vec<Want> = names.iter().map(|name| want(&film(name), 10.0, *name == "a")).collect();
    busy.aim(&wants, now);
    let first: Vec<_> = (0..LANES).map(|lane| opened(busy.plan(lane, now)).unwrap().0).collect();
    assert_eq!(first, names[..4]);
    now += SETTLED;
    for lane in 0..LANES {
        busy.finish(lane, Ok(true), picture(), now);
    }
    for lane in [0, 1, 3] {
        busy.lanes[lane].busy = true; // 其他的還在忙。
    }
    while matches!(busy.plan(2, now), Step::Read) {
        busy.finish(2, Ok(true), picture(), now);
    }
    assert_eq!(busy.films.iter().filter(|film| film.pictures.len() == 13).count(), 1);
    assert_eq!(busy.lanes[2].film, busy.films.iter().find(|film| film.path.ends_with("e")).map(|film| film.id));

    // 沒有人要的影片過一會兒就關掉。
    state.aim(&[], now);
    state.lanes[0].busy = false;
    assert!(matches!(state.plan(0, now), Step::Rest(Some(_))));
    assert!(matches!(state.plan(0, now + UNUSED + SETTLED), Step::Close));
}

#[test]
fn old_pictures_make_room_for_new_ones() {
    let Some(bench) = Bench::new("room") else { return };
    let (path, info) = bench.clip("短.mp4", 30, 30);
    let info = Info { seconds: 1000.0, ..info };
    let now = Instant::now();
    let mut state = State::new(now);
    state.program = Some(bench.program.clone());
    let clip = (path, info);
    let large = |time: f64| Want { size: Size { width: 1280, height: 720 }, ..want(&clip, time, true) };
    // 假的畫面只佔幾個位元組，數量照真正的大小計算。
    for second in 0..60 {
        state.aim(&[large(f64::from(second))], now);
        while !matches!(state.plan(0, now), Step::Rest(_)) {
            state.finish(0, Ok(true), Vec::new(), now);
            state.forget();
        }
    }
    let film = &state.films[0];
    let total = film.pictures.len() * film.bytes();
    assert!(total <= KEEP_BYTES && total > KEEP_BYTES * 9 / 10, "{total}");
    let target = &state.targets[0];
    assert!(state.missing(target, now).is_none(), "正在看的不能拿掉");
    assert!(film.pictures.keys().next().is_some_and(|&first| first > 1000), "先拿掉最早看的");
}
