//! 打包後的自檢：`MirrorBeat.exe --selftest report.json`。
//!
//! 用當場產生的照片與音樂把功能實際跑一遍，不開視窗、不出聲，也不讀寫使用者的設定與素材庫。
//! 視窗程式沒有主控台可印，所以結果寫成 JSON。

use eframe::{
    egui,
    egui_wgpu::{self, wgpu},
};
use image::{Rgb, RgbImage};
use mirrorbeat::{
    alignment::{Circle, Fill, Size},
    audio::{self, Analysis},
    detect::{self, Found, Method},
    encode::Quality,
    encoders::{self, Encoder},
    export::{self, Clip, Event, Job},
    ffmpeg, files,
    fx::{Effects, Transition},
    job::Part,
    library::Library,
    overlay::{self, Item, Kind, Texts, Title},
    photo::open_photo,
    planner::Span,
    project::{self, Layer, Project, Pulse, Saving, Setup, Shot, Sound},
    text,
    tools::{Tool, Toolbox},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    future::Future,
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex,
    },
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
};

/// 單一項目的時限。卡住時也要寫得出報告，才知道是卡在哪裡。
const LIMIT: Duration = Duration::from_secs(120);

/// 名稱、是不是必要，以及做法。前面的失敗不影響後面，一次就看得到全部的問題。
const CHECKS: &[(&str, bool, Check)] = &[
    ("startup", true, startup),
    ("ffmpeg", true, ffmpeg_version),
    ("photos", true, photos),
    ("subject", true, subject),
    ("beats", true, beats),
    ("library", true, library),
    ("project", true, project),
    ("export", true, export),
    ("color", true, color),
    ("cancel", true, cancel),
    ("fonts", true, fonts),
    ("graphics", true, graphics),
    // 沒有顯示卡編碼器時會改用處理器，不影響使用。
    ("gpu_encoder", false, gpu_encoder),
];

type Check = fn(&Bench) -> Result<Value, String>;

struct Bench {
    /// 這個項目自己的暫存資料夾。
    folder: PathBuf,
    ffmpeg: Option<PathBuf>,
    /// 逾時就靠它結束還在跑的 FFmpeg。
    cancel: AtomicBool,
}

impl Bench {
    fn ffmpeg(&self) -> Result<&Path, String> {
        self.ffmpeg.as_deref().ok_or_else(|| "找不到 FFmpeg，請先開啟 MirrorBeat 按「一鍵安裝」，或把 ffmpeg.exe 放在程式旁邊".into())
    }

    fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        let path = self.folder.join(name);
        fs::write(&path, data).map_err(|error| format!("無法寫入 {name}：{error}"))?;
        Ok(path)
    }

    fn save(&self, name: &str, picture: &RgbImage) -> Result<PathBuf, String> {
        let path = self.folder.join(name);
        picture.save(&path).map_err(|error| format!("無法寫入 {name}：{error}"))?;
        Ok(path)
    }
}

/// 執行全部項目並寫出報告，回傳結束碼：0 通過、1 有必要項目失敗、2 寫不出報告。
pub fn run(report: &Path) -> i32 {
    let started = Instant::now();
    let folder = env::temp_dir().join(format!("mirrorbeat_selftest_{}", std::process::id()));
    let ours = Toolbox::of_user().and_then(|toolbox| toolbox.program(Tool::Ffmpeg));
    let ffmpeg = ours.or_else(ffmpeg::find);
    let mut steps = Vec::new();
    let mut ok = true;
    let write = |ok: bool, running: Option<&str>, steps: &[Value]| {
        let report_data = hide_user(json!({
            "ok": ok,
            // 程式在某一項當掉時，留下的報告會停在那一項。
            "running": running,
            "version": env!("CARGO_PKG_VERSION"),
            "seconds": seconds(started),
            "steps": steps,
        }));
        files::replace(report, format!("{report_data:#}\n").as_bytes())
    };
    for &(name, required, check) in CHECKS {
        if let Err(error) = write(false, Some(name), &steps) {
            eprintln!("無法寫入報告：{error}");
            return 2;
        }
        let begin = Instant::now();
        let bench = Bench {
            folder: folder.join(name),
            ffmpeg: ffmpeg.clone(),
            cancel: AtomicBool::new(false),
        };
        let result = fs::create_dir_all(&bench.folder)
            .map_err(|error| format!("無法建立暫存資料夾：{error}"))
            .and_then(|()| attempt(bench, check));
        ok &= result.is_ok() || !required;
        let label = if result.is_ok() { "通過" } else { "失敗" };
        println!("{label}　{name}　{} 秒", seconds(begin));
        let (detail, error) = result.map_or_else(|error| (None, Some(error)), |detail| (Some(detail), None));
        steps.push(json!({
            "name": name,
            "ok": error.is_none(),
            "required": required,
            "seconds": seconds(begin),
            "detail": detail,
            "error": error,
        }));
    }
    remove(&folder);
    match write(ok, None, &steps) {
        Ok(()) => i32::from(!ok),
        Err(error) => {
            eprintln!("無法寫入報告：{error}");
            2
        }
    }
}

fn seconds(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 100.0).round() / 100.0
}

/// 在另一個執行緒執行，當掉或卡住都變成這一項的錯誤。
fn attempt(bench: Bench, check: Check) -> Result<Value, String> {
    let bench = Arc::new(bench);
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn({
        let bench = bench.clone();
        move || drop(sender.send(check(&bench)))
    });
    match receiver.recv_timeout(LIMIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            bench.cancel.store(true, Ordering::Relaxed);
            Err("逾時".into())
        }
        Err(RecvTimeoutError::Disconnected) => {
            let panic = worker.join().err();
            let text = panic.as_ref().and_then(|panic| {
                panic.downcast_ref::<String>().map(String::as_str).or(panic.downcast_ref::<&str>().copied())
            });
            Err(format!("未預期的錯誤：{}", text.unwrap_or("沒有說明")))
        }
    }
}

/// 剛結束的 FFmpeg 可能還佔著檔案一會兒。
fn remove(folder: &Path) {
    for _ in 0..20 {
        if fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// 報告可能會貼到公開的地方，路徑裡的使用者名稱換成環境變數的寫法。
fn hide_user(value: Value) -> Value {
    match value {
        Value::String(text) => {
            let known = ["TEMP", "LOCALAPPDATA", "APPDATA", "USERPROFILE"];
            let folders = known.iter().filter_map(|name| Some((format!("%{name}%"), env::var(name).ok()?)));
            let user = env::var("USERNAME").map(|user| (r"\%USERNAME%\".to_owned(), format!(r"\{user}\")));
            let text = folders.chain(user).fold(text, |text, (label, part)| replace(&text, &part, &label));
            Value::String(text)
        }
        Value::Array(items) => items.into_iter().map(hide_user).collect(),
        Value::Object(items) => items.into_iter().map(|(key, value)| (key, hide_user(value))).collect(),
        other => other,
    }
}

/// 不分大小寫的取代；Windows 的路徑大小寫可能和環境變數不同。
fn replace(text: &str, part: &str, label: &str) -> String {
    if part.len() < 3 {
        return text.into();
    }
    let (lower, part) = (text.to_ascii_lowercase(), part.to_ascii_lowercase());
    let mut output = String::new();
    let mut end = 0;
    for (start, _) in lower.match_indices(&part) {
        output += &text[end..start];
        output += label;
        end = start + part.len();
    }
    output + &text[end..]
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

// ---------------------------------------------------------------- 素材

/// 亮球的圓心與半徑。
const SUBJECT: Circle = Circle {
    x: 900.0,
    y: 540.0,
    radius: 380.0,
};

fn subject_picture() -> RgbImage {
    RgbImage::from_fn(1600, 1200, |x, y| {
        let distance = (f64::from(x) - SUBJECT.x).hypot(f64::from(y) - SUBJECT.y) / SUBJECT.radius;
        if (0.96..1.02).contains(&distance) {
            Rgb([15; 3])
        } else if distance < 1.0 {
            Rgb([(150.0 + 90.0 * (1.0 - distance * distance).sqrt()) as u8; 3])
        } else {
            Rgb([70, (70.0 + 30.0 * (f64::from(x) / 120.0).sin()) as u8, 70])
        }
    })
}

/// 每塊 128 像素見方的純色。
const PATCHES: [[u8; 3]; 4] = [[200, 100, 80], [90, 170, 100], [70, 90, 180], [210, 180, 150]];
const PATCHES_SIZE: Size = Size { width: 512, height: 128 };
/// 同樣的數值當成 Display P3 時，轉成 sRGB 的結果，由 scripts/make_selftest_photos.py 算出。
const PATCHES_FROM_P3: [[u8; 3]; 4] = [[215, 93, 73], [52, 172, 92], [64, 91, 186], [216, 179, 146]];

fn patches_picture() -> RgbImage {
    RgbImage::from_fn(PATCHES_SIZE.width, PATCHES_SIZE.height, |x, _| Rgb(PATCHES[x as usize / 128]))
}

/// 各色塊與預期的最大誤差。只看中央，壓縮會讓相鄰的邊緣互相滲色。
fn color_error(bgr: &[u8], expected: &[[u8; 3]; 4]) -> f64 {
    let mut worst = 0.0_f64;
    for (patch, color) in expected.iter().enumerate() {
        for (channel, &value) in color.iter().rev().enumerate() {
            let pixels = (40..88).flat_map(|y| (40..88).map(move |x| (y * 512 + patch * 128 + x) * 3 + channel));
            let sum: u32 = pixels.map(|index| u32::from(bgr[index])).sum();
            worst = worst.max((f64::from(sum) / (48.0 * 48.0) - f64::from(value)).abs());
        }
    }
    worst
}

/// 每 0.5 秒一下的短音，也就是 120 BPM。
fn song(seconds: u32) -> Vec<u8> {
    const RATE: u32 = 22_050;
    let samples = (0..RATE * seconds).map(|index| {
        let time = f64::from(index % (RATE / 2)) / f64::from(RATE);
        ((time * 880.0 * std::f64::consts::TAU).sin() * (-time * 40.0).exp() * 24_000.0) as i16
    });
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + RATE * seconds * 2).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wave.extend(RATE.to_le_bytes());
    wave.extend((RATE * 2).to_le_bytes());
    wave.extend(b"\x02\0\x10\0data");
    wave.extend((RATE * seconds * 2).to_le_bytes());
    wave.extend(samples.flat_map(i16::to_le_bytes));
    wave
}

// ---------------------------------------------------------------- 各個項目

#[cfg(windows)]
fn loads(library: &str) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut core::ffi::c_void;
    }
    let name: Vec<u16> = library.encode_utf16().chain([0]).collect();
    !unsafe { LoadLibraryW(name.as_ptr()) }.is_null()
}

/// 專案資料夾不能被程式佔住，裡面的 DLL 也不能被載入。
#[cfg_attr(not(windows), allow(unused_variables))]
fn startup(bench: &Bench) -> Result<Value, String> {
    let program = env::current_exe().map_err(text)?;
    let home = program.parent().ok_or("找不到程式所在的資料夾")?;
    let current = env::current_dir().map_err(text)?;
    if current.canonicalize().ok() != home.canonicalize().ok() {
        return Err(format!("沒有離開啟動時的資料夾：{}", current.display()));
    }
    #[cfg(windows)]
    {
        const PLANTED: &str = "mirrorbeat_planted.dll";
        let root = env::var_os("SystemRoot").ok_or("找不到 Windows 資料夾")?;
        let library = fs::read(Path::new(&root).join("System32/version.dll")).map_err(text)?;
        bench.write(PLANTED, &library)?;
        env::set_current_dir(&bench.folder).map_err(text)?;
        let loaded = loads(PLANTED);
        env::set_current_dir(home).map_err(text)?;
        if loaded {
            return Err("會載入目前資料夾裡的 DLL".into());
        }
    }
    Ok(Value::Null)
}

fn ffmpeg_version(bench: &Bench) -> Result<Value, String> {
    let program = bench.ffmpeg()?;
    let output = ffmpeg::capture(ffmpeg::command(program).arg("-version"), &bench.cancel, None)?;
    let output = String::from_utf8_lossy(&output);
    let version = output.lines().next().unwrap_or_default();
    Ok(json!({
        "path": program.display().to_string(),
        "version": version.split(" Copyright").next(),
    }))
}

fn photos(bench: &Bench) -> Result<Value, String> {
    /// 有損壓縮的誤差；沒有轉色的話會差到 38。
    const LOSSY: f64 = 5.0;
    let picture = patches_picture();
    let mut results = serde_json::Map::new();
    let mut check = |name: &str, path: &Path, expected: &[[u8; 3]; 4], limit: f64| {
        let photo = open_photo(path).map_err(|error| format!("{name}：{error}"))?;
        if photo.size != PATCHES_SIZE {
            return Err(format!("{name}：尺寸不對，讀到 {:?}", photo.size));
        }
        let error = color_error(&photo.bgr, expected);
        if error > limit {
            return Err(format!("{name}：顏色誤差 {error:.2}"));
        }
        results.insert(name.into(), json!({ "color_error": (error * 100.0).round() / 100.0 }));
        Ok(())
    };
    for (name, limit) in [("png", 0.0), ("bmp", 0.0), ("tif", 0.0), ("webp", 0.0), ("jpg", LOSSY)] {
        check(name, &bench.save(&format!("色塊.{name}"), &picture)?, &PATCHES, limit)?;
    }
    // 這兩個檔案帶有 Display P3 描述檔，同時檢查轉色。
    for (name, data) in [
        ("heic", &include_bytes!("../../assets/selftest.heic")[..]),
        ("avif", &include_bytes!("../../assets/selftest.avif")[..]),
    ] {
        check(name, &bench.write(&format!("色塊.{name}"), data)?, &PATCHES_FROM_P3, LOSSY)?;
    }
    Ok(results.into())
}

fn subject(bench: &Bench) -> Result<Value, String> {
    let photo = open_photo(&bench.save("主體.png", &subject_picture())?)?;
    let found = detect::agree(&[detect::whole_photo(&photo)]).0.remove(0).ok_or("找不到主體")?;
    let Circle { x, y, radius } = found.circle;
    let error = (x - SUBJECT.x).hypot(y - SUBJECT.y).max((radius - SUBJECT.radius).abs());
    if error > SUBJECT.radius * 0.1 {
        return Err(format!("主體位置不對：{:?}，應為 {SUBJECT:?}", found.circle));
    }
    Ok(json!({ "x": x.round(), "y": y.round(), "radius": radius.round(), "confidence": found.confidence }))
}

fn beats(bench: &Bench) -> Result<Value, String> {
    let song = bench.write("節拍.wav", &song(8))?;
    let Analysis { bpm, duration, beats } =
        audio::analyse(&audio::decode(bench.ffmpeg()?, &song, &bench.cancel)?, None)?;
    // 每個拍點都要落在某一下短音附近。
    let error = beats.iter().map(|beat| (beat - (beat * 2.0).round() / 2.0).abs()).fold(0.0, f64::max);
    if (bpm - 120.0).abs() > 3.0 || beats.len() < 12 || error > 0.08 {
        return Err(format!("{bpm:.1} BPM、{} 拍、最多差 {error:.3} 秒；應為 120 BPM", beats.len()));
    }
    Ok(json!({ "bpm": bpm, "beats": beats.len(), "seconds": duration, "worst_error": error }))
}

/// 整首存進素材庫再剪出片段；片段的檔案不見了，要能從整首重新剪出來。
fn library(bench: &Bench) -> Result<Value, String> {
    let program = bench.ffmpeg()?;
    let library = Library::new(bench.folder.join("music"));
    let track = library.add(&bench.write("節拍.wav", &song(8))?, program, None, None, &bench.cancel, &|_| {})?;
    let cut = bench.folder.join("片段.wav");
    audio::extract(program, &library.source(&track), (1.0, 3.0), &cut, &bench.cancel)?;
    let clip = library.save_clip(&track.id, (1.0, 3.0), &cut, "", None)?;
    let file = || library.clip_file(&track.id, &clip.id, program, &bench.cancel);
    fs::remove_file(file()?).map_err(text)?;
    let seconds = audio::duration(program, &file()?, &bench.cancel)?;
    if (seconds - 2.0).abs() > 0.05 {
        return Err(format!("重新剪出的片段長度不對：{seconds:.2} 秒，應為 2 秒"));
    }
    let (songs, clips, _) = library.stats();
    Ok(json!({ "songs": songs, "clips": clips, "seconds": seconds }))
}

/// 存檔後刪掉原始素材、搬走整個專案，再開啟時內容與素材仍要完全相同。
fn project(bench: &Bench) -> Result<Value, String> {
    let make = |name: &str| bench.folder.join(name);
    let (originals, home, moved) = (make("原始素材"), make("專案"), make("搬走的專案"));
    for folder in [&originals, &home] {
        fs::create_dir(folder).map_err(text)?;
    }
    let mut shot = Shot::new(bench.save("原始素材/照片 1.png", &patches_picture())?);
    shot.hold = 3;
    shot.found = Some(Found {
        circle: Circle { x: 64.5, y: 60.25, radius: 40.125 },
        method: Method::Clicked,
        confidence: 0.75,
    });
    let mut saved = Project {
        setup: Setup {
            fill: Fill::Edge,
            fps: 24,
            texts: Texts { titles: vec![title()], ..Default::default() },
            ..Default::default()
        },
        shots: vec![
            shot,
            Shot::new(bench.write("原始素材/照片 2.heic", include_bytes!("../../assets/selftest.heic"))?),
        ],
        layers: vec![Layer {
            path: bench.save("原始素材/子畫面.png", &subject_picture())?,
            name: "子畫面.png".into(),
            footage: None,
            track: 1,
            at: 0.5,
            length: 1.25,
            x: 0.75,
            y: 0.25,
            width: 0.4,
            origin: None,
        }],
        sounds: vec![Sound {
            length: Some(3.0),
            at: 0.25,
            pulse: Some(Pulse { bpm: 120.0, beats: vec![0.0, 0.5].into(), covers: (0.0, 3.0), version: mirrorbeat::beats::VERSION }),
            ..Sound::new("節拍".into(), bench.write("原始素材/整首.wav", &song(3))?, (0.5, 1.5))
        }],
    };
    let options = Saving {
        copy: &|_| true,
        keep: &HashSet::new(),
        known: &HashMap::new(),
        cancel: &bench.cancel,
        report: &|_, _, _| {},
    };
    let copied = project::save(&saved, &home.join("自檢.mbproj"), &options)?.copied;
    let before = detach_media(&mut saved)?;
    fs::remove_dir_all(originals).and_then(|()| fs::rename(home, &moved)).map_err(text)?;

    let opened = project::load(&moved.join("自檢.mbproj"))?;
    if !opened.missing.is_empty() || opened.outside != 0 {
        return Err(format!("搬移後素材不完整，找不到 {:?}，另有 {} 個在專案外面", opened.missing, opened.outside));
    }
    let mut opened = opened.project;
    let after = detach_media(&mut opened)?;
    if after != before {
        return Err("素材的內容和原始檔案不同".into());
    }
    if opened != saved {
        return Err("讀回來的設定和存檔時不同".into());
    }
    Ok(json!({ "media": after.len(), "copied_bytes": copied, "identical_after_moving": true }))
}

/// 取出所有素材的內容並清空路徑，剩下的部分才能直接比較。
fn detach_media(project: &mut Project) -> Result<Vec<Vec<u8>>, String> {
    let shots = project.shots.iter_mut().map(|shot| &mut shot.path);
    let layers = project.layers.iter_mut().map(|layer| &mut layer.path);
    let sounds = project.sounds.iter_mut().map(|sound| &mut sound.path);
    shots.chain(layers).chain(sounds).map(|path| fs::read(std::mem::take(path)).map_err(text)).collect()
}

fn title() -> Title {
    Title { text: "自檢 Self-test".into(), seconds: 1.0, ..Default::default() }
}

const CANVAS: Size = Size { width: 360, height: 640 };
const FPS: u32 = 30;

/// 兩張照片各一秒，有子畫面、縮放、閃光、轉場、標題、日期、音樂與淡入淡出。
fn sample_job(bench: &Bench) -> Result<Job, String> {
    let clip = |path: PathBuf, subject| Clip { path, subject: Some(subject), date: "2026.01.02".into(), footage: None };
    let mut texts = Texts { titles: vec![title()], ..Default::default() };
    texts.date.on = true;
    Ok(Job {
        clips: vec![
            clip(bench.save("主體.png", &subject_picture())?, SUBJECT),
            clip(bench.save("色塊.png", &patches_picture())?, Circle { x: 256.0, y: 64.0, radius: 60.0 }),
        ],
        spans: vec![Span { start: 0.0, end: 1.0 }, Span { start: 1.0, end: 2.0 }],
        layers: vec![Layer {
            path: bench.save("色塊.png", &patches_picture())?,
            name: String::new(),
            footage: None,
            track: 0,
            at: 0.5,
            length: 1.0,
            x: 0.5,
            y: 0.8,
            width: 0.3,
            origin: None,
        }],
        canvas: CANVAS,
        target: None,
        fill: Fill::Blur,
        fps: FPS,
        quality: Quality::default(),
        parts: vec![Part {
            path: bench.write("節拍.wav", &song(3))?,
            from: 0.5,
            at: 0.0,
            length: 2.0,
            volume: 1.0,
            fade: (0.0, 0.0),
            music: true,
        }],
        fade: (0.3, 0.3),
        effects: Effects { on: true, flash: 20.0, transition_on: true, transition: Transition::Fade, ..Default::default() },
        beats: vec![0.0, 0.5, 1.0, 1.5],
        texts,
        notice: None,
    })
}

/// 解開影片的全部影格（BGR24）。
fn decode_video(bench: &Bench, path: &Path) -> Result<Vec<u8>, String> {
    let mut command = ffmpeg::command(bench.ffmpeg()?);
    command.args(["-v", "error", "-nostdin", "-i"]).arg(path);
    command.args(["-f", "rawvideo", "-pix_fmt", "bgr24", "pipe:1"]);
    ffmpeg::capture(&mut command, &bench.cancel, None).map_err(|error| format!("輸出的影片讀不出來：{error}"))
}

/// 輸出後檢查影格數與聲音長度，回傳摘要。
fn render(bench: &Bench, encoder: Encoder) -> Result<Value, String> {
    let program = bench.ffmpeg()?;
    let mut job = sample_job(bench)?;
    job.quality.encoder = encoder;
    let output = bench.folder.join("成品.mp4");
    let fallback = Mutex::new(None);
    export::run(program, &output, false, &job, &bench.cancel, &|event| {
        if let Event::Fallback(_, error) = event {
            *fallback.lock().unwrap() = Some(error);
        }
    })?;
    let (frame, video) = (CANVAS.width as usize * CANVAS.height as usize * 3, decode_video(bench, &output)?);
    let expected = 2 * FPS as usize;
    if video.len() != frame * expected {
        return Err(format!("影格數不對：{:.2}，應為 {expected}", video.len() as f64 / frame as f64));
    }
    let samples = audio::decode(program, &output, &bench.cancel)?;
    let length = samples.len() as f64 / f64::from(mirrorbeat::onset::SAMPLE_RATE);
    if (length - 2.0).abs() > 0.1 || samples.iter().all(|sample| sample.abs() < 0.05) {
        return Err(format!("聲音不對：{length:.2} 秒，應為 2 秒"));
    }
    Ok(json!({
        "encoder": encoder.label(),
        "frames": expected,
        "sound_seconds": length,
        "bytes": fs::metadata(&output).map_err(text)?.len(),
        // 試編成功但實際輸出失敗時，會改用處理器重來。
        "fallback": fallback.into_inner().unwrap(),
    }))
}

fn export(bench: &Bench) -> Result<Value, String> {
    render(bench, Encoder::X264)
}

/// 成品的顏色要和照片一樣，並標記為 BT.709，播放器才不會猜錯。
fn color(bench: &Bench) -> Result<Value, String> {
    let circle = Circle { x: 256.0, y: 64.0, radius: 60.0 };
    let job = Job {
        clips: vec![Clip {
            path: bench.save("色塊.png", &patches_picture())?,
            subject: Some(circle),
            date: String::new(),
            footage: None,
        }],
        layers: Vec::new(),
        spans: vec![Span { start: 0.0, end: 0.5 }],
        canvas: PATCHES_SIZE,
        target: Some(circle),
        parts: Vec::new(),
        fade: (0.0, 0.0),
        effects: Effects::default(),
        beats: Vec::new(),
        texts: Texts::default(),
        ..sample_job(bench)?
    };
    let output = bench.folder.join("顏色.mp4");
    export::run(bench.ffmpeg()?, &output, false, &job, &bench.cancel, &|_| {})?;
    let error = color_error(&decode_video(bench, &output)?, &PATCHES);
    if error > 4.0 {
        return Err(format!("影片的顏色和照片差了 {error:.2}"));
    }
    // MP4 的 colr 區塊：三原色、轉換函數與矩陣都是 1（BT.709），最後是有限範圍。
    const TAG: &[u8] = b"colrnclx\0\x01\0\x01\0\x01\0";
    if !fs::read(&output).map_err(text)?.windows(TAG.len()).any(|bytes| bytes == TAG) {
        return Err("影片沒有 BT.709 色彩標記".into());
    }
    Ok(json!({ "worst_error": (error * 100.0).round() / 100.0, "tag": "bt709" }))
}

/// 輸出到一半取消，不能留下影片、暫存檔或還在執行的 FFmpeg。
fn cancel(bench: &Bench) -> Result<Value, String> {
    let mut job = sample_job(bench)?;
    job.spans = vec![Span { start: 0.0, end: 300.0 }, Span { start: 300.0, end: 600.0 }];
    let output = bench.folder.join("取消.mp4");
    let stopped = Mutex::new(None);
    let result = export::run(bench.ffmpeg()?, &output, false, &job, &bench.cancel, &|_| {
        if !bench.cancel.swap(true, Ordering::Relaxed) {
            *stopped.lock().unwrap() = Some(Instant::now());
        }
    });
    if result != Err(mirrorbeat::CANCELLED.to_owned()) {
        return Err(format!("取消後的結果不對：{result:?}"));
    }
    // Windows 不讓人刪除開啟中的檔案，暫存資料夾清得掉就代表 FFmpeg 已經結束。
    let left = fs::read_dir(&bench.folder).map_err(text)?.flatten().map(|entry| entry.file_name());
    let left: Vec<_> = left.filter(|name| name != "主體.png" && name != "色塊.png" && name != "節拍.wav").collect();
    if !left.is_empty() {
        return Err(format!("取消後留下了檔案：{left:?}"));
    }
    let stopped = stopped.into_inner().unwrap().ok_or("還沒開始輸出就結束了")?;
    Ok(json!({ "seconds_to_stop": seconds(stopped) }))
}

/// 程式不附中文字型，介面與影片裡的字都要靠系統的。
fn fonts(_: &Bench) -> Result<Value, String> {
    let draw = |letter: &str| {
        let item = Item { kind: Kind::Title(0), text: letter.into(), style: Title::default().style };
        overlay::render(&[item], CANVAS, CANVAS)
    };
    let (first, second) = (draw("鏡"), draw("拍"));
    // 缺字時每個字都是同樣的方框。
    if first.is_none() || first == second {
        return Err("影片裡的中文字畫不出來".into());
    }
    let context = egui::Context::default();
    crate::use_system_font(&context);
    let _ = context.run_ui(egui::RawInput::default(), |_| {});
    if !context.fonts_mut(|fonts| fonts.has_glyphs(&egui::FontId::default(), "照片音樂節拍輸出")) {
        return Err("介面的中文字畫不出來".into());
    }
    Ok(json!({ "families": text::families().len() }))
}

/// 用和主視窗相同的方式挑選顯示卡，在記憶體裡畫一格介面再讀回來。
fn graphics(_: &Bench) -> Result<Value, String> {
    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 64;
    const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(40, 90, 160);
    let config = egui_wgpu::WgpuConfiguration::default();
    let instance = wait(config.wgpu_setup.new_instance());
    let state = wait(egui_wgpu::RenderState::create(&config, &instance, None, Default::default())).map_err(text)?;
    let (device, queue) = (&state.device, &state.queue);

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH as f32, HEIGHT as f32));
    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
    let context = egui::Context::default();
    let mut output = context.run_ui(input, |ui| {
        ui.painter().rect_filled(screen, 0.0, BACKGROUND);
        ui.heading("MirrorBeat");
    });
    let size = egui_wgpu::ScreenDescriptor { size_in_pixels: [WIDTH, HEIGHT], pixels_per_point: 1.0 };
    let extent = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: state.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(WIDTH * HEIGHT * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let extra = {
        let mut renderer = state.renderer.write();
        for (id, images) in output.textures_delta.set.drain() {
            for image in images {
                renderer.update_texture(device, queue, id, &image);
            }
        }
        let shapes = context.tessellate(output.shapes, 1.0);
        let extra = renderer.update_buffers(device, queue, &mut encoder, &shapes, &size);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&Default::default()),
                    resolve_target: None,
                    ops: Default::default(),
                    depth_slice: None,
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &shapes, &size);
        extra
    };
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(WIDTH * 4), rows_per_image: None };
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
        extent,
    );
    queue.submit(extra.into_iter().chain([encoder.finish()]));
    let (sender, receiver) = mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| drop(sender.send(result)));
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(text)?;
    receiver.recv().map_err(text)?.map_err(text)?;
    let pixels = buffer.slice(..).get_mapped_range().map_err(text)?.to_vec();

    let pixels = pixels.as_chunks::<4>().0;
    let same = |pixel: &[u8; 4]| pixel.iter().zip(BACKGROUND.to_array()).all(|(a, b)| a.abs_diff(b) <= 2);
    let info = state.adapter.get_info();
    let name = format!("{}（{}）", info.name, info.backend);
    if !pixels.last().is_some_and(same) || pixels.iter().filter(|pixel| !same(pixel)).count() < 50 {
        return Err(format!("{name} 畫出來的畫面不對"));
    }
    Ok(json!({
        "adapter": info.name,
        "backend": info.backend.to_string(),
        "type": format!("{:?}", info.device_type),
        "driver": format!("{} {}", info.driver, info.driver_info).trim(),
    }))
}

/// 桌面版的繪圖工作不需要事件迴圈，直接問到完成為止。
fn wait<T>(work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(result) = work.as_mut().poll(&mut context) {
            return result;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn gpu_encoder(bench: &Bench) -> Result<Value, String> {
    let report = encoders::detect(bench.ffmpeg()?, &bench.cancel);
    if let Some(encoder) = report.encoder {
        return render(bench, encoder);
    }
    let reasons = report.errors.iter().map(|(encoder, error)| {
        (encoder.label().to_owned(), json!(error.lines().next().unwrap_or_default()))
    });
    Ok(json!({
        "encoder": null,
        "needs_nvidia_driver": report.driver_needed(),
        "reasons": reasons.collect::<serde_json::Map<_, _>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_never_show_the_user_name() {
        let Ok(user) = env::var("USERNAME") else { return };
        let temp = env::temp_dir().join("x").display().to_string();
        let value = json!({ "a": [temp, format!(r"D:\Tools\{user}\ffmpeg.exe")], "b": 1 });
        let hidden = hide_user(value);
        assert_eq!(hidden, json!({ "a": [r"%TEMP%\x", r"D:\Tools\%USERNAME%\ffmpeg.exe"], "b": 1 }));
        assert_eq!(replace("C:\\USERS\\甲\\b c:\\users\\甲", r"C:\Users\甲", "%USERPROFILE%"), "%USERPROFILE%\\b %USERPROFILE%");
    }
}
