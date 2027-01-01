//! 不開視窗的整體操作測試。素材都是當場產生的；不出聲，也不讀寫使用者的設定。
//!
//! 設定 MIRRORBEAT_SHOTS 資料夾時會把畫面存成 PNG，方便檢查版面。

mod alignment;
mod edits;
mod focus;
mod inspector;
mod library;
mod media;
#[cfg(windows)]
mod online;
mod photos;
mod preview;
mod projects;
mod timeline;
#[cfg(windows)]
mod setup;
#[path = "../../tests/support/mod.rs"]
mod support;
mod trim;
mod video;
mod youtube;

use crate::{
    app::App,
    model::{Document, Song},
    settings::Settings,
};
use eframe::egui::{vec2, Key, Modifiers, Pos2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::{kittest::Queryable, Harness};
use mirrorbeat::{
    alignment::{Circle, Size},
    detect::{Found, Method},
    overlay::Title,
    project::{self, Sound},
};
use std::{
    fs,
    io::{BufRead, BufReader},
    mem::ManuallyDrop,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

type Window = Harness<'static, App>;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("mirrorbeat_ui_{}_{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn photo(folder: &Path, index: u32) -> PathBuf {
    let center = (380.0 + 40.0 * index as f32, 300.0 + 10.0 * index as f32);
    let picture = image::RgbImage::from_fn(900, 640, |x, y| {
        let distance = (x as f32 - center.0).hypot(y as f32 - center.1);
        if distance > 170.0 {
            image::Rgb([40, (60 + index * 30) as u8, (90 + y / 8) as u8])
        } else if distance > 158.0 {
            image::Rgb([20, 20, 20])
        } else {
            let shade = (190.0 + 30.0 * ((x + y) as f32 / 90.0).sin()) as u8;
            image::Rgb([shade, (f32::from(shade) * 0.75) as u8, (f32::from(shade) * 0.6) as u8])
        }
    });
    let path = folder.join(format!("照片 {index}.png"));
    picture.save(&path).unwrap();
    path
}

/// 每 0.5 秒一下的短音，也就是 120 BPM。
fn song(folder: &Path, seconds: u32) -> PathBuf {
    tune(folder, "節拍", seconds, 880.0)
}

fn tune(folder: &Path, name: &str, seconds: u32, pitch: f64) -> PathBuf {
    const RATE: u32 = 22_050;
    let mut data = Vec::new();
    for index in 0..RATE * seconds {
        let time = f64::from(index % (RATE / 2)) / f64::from(RATE);
        let value = (time * pitch * std::f64::consts::TAU).sin() * (-time * 40.0).exp() * 24_000.0;
        data.extend((value as i16).to_le_bytes());
    }
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + data.len() as u32).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wave.extend(RATE.to_le_bytes());
    wave.extend((RATE * 2).to_le_bytes());
    wave.extend(b"\x02\0\x10\0data");
    wave.extend((data.len() as u32).to_le_bytes());
    wave.extend(data);
    let path = folder.join(format!("{name}.wav"));
    fs::write(&path, wave).unwrap();
    path
}

fn window(folder: &Folder) -> Window {
    window_with(folder, Vec::new())
}

/// files 是跟著程式一起開啟的檔案。在沒有 FFmpeg 的電腦上，略過啟動時要不要安裝的詢問。
fn window_with(folder: &Folder, files: Vec<PathBuf>) -> Window {
    let mut window = launch(Settings::in_folder(&folder.0), files);
    window.state_mut().skip_setup();
    window
}

fn launch(settings: Settings, files: Vec<PathBuf>) -> Window {
    Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(4)
        .with_step_dt(1.0 / 60.0)
        .allow_missing_glyphs()
        .with_context_setup(crate::use_system_font)
        .build_eframe(|creation| App::new(&creation.egui_ctx, settings, files))
}

fn wait(window: &mut Window, what: &str, mut done: impl FnMut(&App) -> bool) {
    let started = Instant::now();
    loop {
        window.step();
        if done(window.state()) {
            window.run_steps(3);
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(120), "等太久：{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn settle(window: &mut Window) {
    for _ in 0..50 {
        window.step();
        std::thread::sleep(Duration::from_millis(12));
    }
}

fn shot(window: &mut Window, name: &str) {
    if let Some(folder) = std::env::var_os("MIRRORBEAT_SHOTS") {
        window.render().unwrap().save(Path::new(&folder).join(format!("{name}.png"))).unwrap();
    }
}

fn drag(window: &mut Window, from: Pos2, to: Pos2) {
    window.hover_at(from);
    window.step();
    window.drag_at(from);
    window.step();
    for step in 1..=6 {
        window.hover_at(from + (to - from) * (step as f32 / 6.0));
        window.step();
    }
    window.drop_at(to);
    window.step();
    settle(window);
}

/// 四張照片加一段音樂，主體圓換成已知的位置。
fn import(window: &mut Window, folder: &Path) {
    let photos: Vec<PathBuf> = (0..4).map(|index| photo(folder, index)).collect();
    window.state_mut().open_files(photos);
    wait(window, "照片", |app| !app.is_busy());
    assert_eq!(window.state().document().items.len(), 4);
    // 操作對齊的測試明確建立已知圓；新素材本身不應自動偵測。
    for (index, item) in window.state_mut().document_mut().items.iter_mut().enumerate() {
        assert!(item.shot.whole && item.shot.found.is_none());
        let circle = Circle { x: 380.0 + 40.0 * index as f64, y: 300.0 + 10.0 * index as f64, radius: 164.0 };
        item.shot.found = Some(Found { circle, method: Method::Manual, confidence: 1.0 });
        item.shot.whole = false;
    }
    let music = song(folder, 8);
    window.state_mut().open_files(vec![music]);
    wait(window, "波形", App::is_trimming);
    settle(window);
    shot(window, "2-trim");
    window.get_by_label("加到時間軸").click();
    wait(window, "拍點", |app| !app.is_busy() && app.document().bpm().is_some());
    wait(window, "可以播放", App::is_playable);
}

fn title(text: &str) -> Title {
    Title { text: text.into(), ..Default::default() }
}

/// 按下視窗的關閉鈕，回傳視窗會不會真的關掉。
fn close(window: &mut Window) -> bool {
    window.input_mut().viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
    window.step();
    let commands = &window.output().viewport_output[&ViewportId::ROOT].commands;
    !commands.contains(&ViewportCommand::CancelClose)
}

fn press(window: &mut Window, key: Key) {
    window.key_press_modifiers(Modifiers::COMMAND, key);
    window.run_steps(2);
}

/// 用 FFmpeg 解開輸出的影片。
fn decode(path: &Path, format: &[&str]) -> Vec<u8> {
    let mut command = mirrorbeat::ffmpeg::command(&mirrorbeat::ffmpeg::find().unwrap());
    command.args(["-v", "error", "-i"]).arg(path).args(format).arg("pipe:1");
    mirrorbeat::ffmpeg::capture(&mut command, &Default::default(), None).unwrap()
}

#[test]
fn edits_previews_and_exports_a_video() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("workflow");
    let mut window = window(&folder);
    settle(&mut window);
    shot(&mut window, "1-empty");

    import(&mut window, &folder.0);
    let bpm = window.state().document().bpm().unwrap();
    assert!((bpm - 120.0).abs() < 3.0, "{bpm}");
    settle(&mut window);
    shot(&mut window, "3-editing");

    // 拖曳成品中的主體，復原後要回到原位。
    let before = window.state().document().setup.target;
    let center = window.state().output_center();
    drag(&mut window, center, center + vec2(30.0, 24.0));
    let after = window.state().document().setup.target;
    assert!(after.x > before.x && after.y > before.y && after.radius == before.radius, "{after:?}");
    window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    window.run_steps(2);
    assert_eq!(window.state().document().setup.target, before);
    window.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    window.run_steps(2);
    assert_eq!(window.state().document().setup.target, after);

    {
        let document = window.state_mut().document_mut();
        document.setup.canvas = Size { width: 180, height: 320 };
        document.setup.effects.on = true;
        document.setup.effects.transition_on = true;
        document.setup.effects.transition = mirrorbeat::fx::Transition::Slide;
        document.titles_mut().push(title("測試標題"));
        document.setup.fade_on = true;
    }
    settle(&mut window);
    shot(&mut window, "4-effects");
    window.key_press(Key::Space);
    settle(&mut window);
    assert!(window.state().is_playing());
    shot(&mut window, "5-live");
    window.key_press(Key::Space);
    settle(&mut window);

    let output = folder.0.join("成品.mp4");
    window.state_mut().export_to(program.clone(), output.clone()).unwrap();
    wait(&mut window, "輸出", |app| !app.is_busy());
    shot(&mut window, "6-exported");
    let video = decode(&output, &["-f", "rawvideo", "-pix_fmt", "rgb24"]);
    let frames = video.len() / (180 * 320 * 3);
    let seconds = window.state().document().plan().total();
    assert_eq!(frames, (seconds * 30.0).round_ties_even() as usize);
}

#[test]
fn saves_reopens_and_asks_before_leaving() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("project");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    let original: Vec<Vec<u8>> = (0..4).map(|index| fs::read(folder.0.join(format!("照片 {index}.png"))).unwrap()).collect();
    {
        let document = window.state_mut().document_mut();
        document.items.swap(0, 2);
        document.items[1].shot.hold = 3;
        document.items[3].shot.skip = true;
        document.setup.canvas = Size { width: 180, height: 320 };
        document.titles_mut().push(title("標題"));
    }
    settle(&mut window);
    assert!(window.state().is_dirty());
    let before = window.state().document().to_project();
    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert!(!window.state().is_dirty());

    // 原始檔案全部不見，專案仍然要完整開起來。
    for item in &window.state().document().items {
        fs::remove_file(&*item.media.path).unwrap();
    }
    fs::remove_file(folder.0.join("節拍.wav")).unwrap();
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    wait(&mut window, "可以播放", App::is_playable);
    settle(&mut window);
    shot(&mut window, "7-reopened");
    let after = window.state().document().to_project();
    assert_eq!(after.setup, before.setup);
    let details = |project: &project::Project| -> Vec<_> {
        project.shots.iter().map(|shot| (shot.name.clone(), shot.found, shot.hold, shot.skip)).collect()
    };
    assert_eq!(details(&after), details(&before));
    let order: Vec<Vec<u8>> = after.shots.iter().map(|shot| fs::read(&shot.path).unwrap()).collect();
    assert_eq!(order, [2, 1, 0, 3].map(|index| original[index].clone()));
    let (old, new) = (&before.sounds[0], &after.sounds[0]);
    assert_eq!((&old.title, old.range, old.length), (&new.title, new.range, new.length));
    let [old, new] = [old, new].map(|sound| sound.pulse.as_ref().unwrap());
    assert!((old.bpm - new.bpm).abs() < 0.01 && old.beats.len() == new.beats.len());
    assert!(!window.state().is_dirty(), "剛開啟的專案沒有變動");

    // 移除照片並存檔後，仍然可以復原。
    window.key_press(Key::Delete);
    settle(&mut window);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert_eq!(project::load(&path).unwrap().project.shots.len(), 3);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().items.len(), 4);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    let reopened = project::load(&path).unwrap();
    assert!(reopened.missing.is_empty() && reopened.project.shots.len() == 4);
    assert_eq!(fs::read(&reopened.project.shots[0].path).unwrap(), original[2]);

    // 離開前先問：取消留在原地，不儲存就不動檔案，儲存後才關閉。
    let crf = |path: &Path| project::load(path).unwrap().project.setup.crf;
    window.state_mut().document_mut().setup.crf = 25;
    press(&mut window, Key::N);
    assert!(window.state().is_asking() && window.state().is_dirty());
    shot(&mut window, "8-leaving");
    window.get_by_label("取消").click();
    window.run_steps(2);
    assert!(!window.state().is_asking() && window.state().document().items.len() == 4);
    press(&mut window, Key::N);
    window.get_by_label("不儲存").click();
    window.run_steps(2);
    assert!(window.state().document().is_empty() && !window.state().is_dirty() && crf(&path) == 18);
    assert!(window.state().document().setup.texts.titles.is_empty());

    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    window.state_mut().document_mut().setup.crf = 26;
    window.run_steps(2);
    assert!(!close(&mut window) && window.state().is_asking());
    window.get_by_label("儲存").click();
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert!(crf(&path) == 26 && close(&mut window));

    // 輸出過影片、之後沒有再改，就不再詢問，直接存檔。輸出之後才改的照樣要問。
    drop(window);
    let mut window = self::window(&folder);
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    window.state_mut().document_mut().setup.crf = 27;
    window.run_steps(2);
    window.state_mut().export_to(program, folder.0.join("成品.mp4")).unwrap();
    wait(&mut window, "輸出", |app| !app.is_busy());
    window.get_by_label("關閉").click();
    window.state_mut().document_mut().setup.crf = 28;
    window.run_steps(2);
    press(&mut window, Key::N);
    assert!(window.state().is_asking() && crf(&path) == 26, "輸出之後又改過，不能默默蓋掉專案檔");
    window.get_by_label("取消").click();
    window.run_steps(2);
    window.state_mut().document_mut().setup.crf = 27;
    window.run_steps(2);
    press(&mut window, Key::N);
    wait(&mut window, "自動存檔", |app| !app.is_busy());
    assert!(window.state().document().is_empty() && crf(&path) == 27);
}

/// 資料夾裡的項目；資料夾不存在就是空的。
fn inside(folder: PathBuf) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

fn backups(folder: &Folder) -> Vec<PathBuf> {
    inside(folder.0.join("使用者資料/recovery"))
}

/// 備份裡的 CRF，用來認出是哪個時候的內容。
fn backed_up(folder: &Folder) -> Vec<u32> {
    let projects = backups(folder).into_iter().filter(|path| path.extension().is_some_and(|name| name == "mbproj"));
    projects.filter_map(|path| Some(project::load(&path).ok()?.project.setup.crf)).collect()
}

/// 不論測試有沒有通過都要結束的程式。
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// 沒有人操作的時候，視窗只在自己要求時才更新。
fn wait_idle(window: &mut Window, what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    let mut updated = started;
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10), "視窗睡著了：{what}");
        std::thread::sleep(Duration::from_millis(5));
        if updated.elapsed() >= window.output().viewport_output[&ViewportId::ROOT].repaint_delay {
            window.step();
            updated = Instant::now();
        }
    }
}

#[test]
#[ignore = "會一直執行到被強制結束，由 restores_unsaved_work_after_a_crash 啟動"]
fn exports_until_killed() {
    let Some(folder) = std::env::var_os("MIRRORBEAT_CRASH") else {
        return;
    };
    let folder = ManuallyDrop::new(Folder(folder.into())); // 資料夾由啟動的一方刪除。
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    window.state_mut().save_to(folder.0.join("作品.mbproj"));
    wait(&mut window, "存檔", |app| !app.is_busy());
    let document = window.state_mut().document_mut();
    (document.setup.crf, document.setup.fps, document.setup.effects.on) = (30, 60, true);
    document.items[1].shot.hold = 3;
    wait(&mut window, "備份", |_| backed_up(&folder) == [30]);
    let program = mirrorbeat::ffmpeg::find().unwrap();
    window.state_mut().export_to(program, folder.0.join("成品/影片.mp4")).unwrap();
    let written = || inside(folder.0.join("成品")).into_iter().flat_map(inside).any(|file| file.metadata().unwrap().len() > 0);
    wait(&mut window, "寫出一部分影片", |_| written());
    println!("\n寫到一半");
    wait(&mut window, "被結束", |_| false);
}

#[test]
fn restores_unsaved_work_after_a_crash() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("crash");
    fs::create_dir(folder.0.join("成品")).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["tests::exports_until_killed", "--exact", "--ignored", "--nocapture"])
        .env("MIRRORBEAT_CRASH", &folder.0)
        .env_remove("MIRRORBEAT_SHOTS")
        .stdout(Stdio::piped())
        .spawn();
    let mut child = Killed(child.unwrap());
    let lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
    assert!(lines.map_while(Result::ok).any(|line| line == "寫到一半"), "另一個程式沒有開始輸出");
    let sessions = || inside(folder.0.join("暫存/mirrorbeat_work"));
    let dead = sessions();
    assert!(dead.len() == 1 && inside(folder.0.join("成品")).len() == 1);

    // 還在執行的時候，另一個視窗不會問，也不會動到它的東西。
    let mut other = window(&folder);
    settle(&mut other);
    assert!(other.query_by_label("還原上次的內容").is_none());
    assert!(close(&mut other));
    drop(other);
    assert_eq!(sessions(), dead);
    drop(child);

    // 稍後再說：備份留著。寫到一半的影片和工作資料夾在背景清掉。
    let mut window = window(&folder);
    settle(&mut window);
    shot(&mut window, "9-recovery");
    assert!(window.query_by_label("還原上次的內容").is_some() && window.query_by_label("作品.mbproj").is_some());
    window.get_by_label("稍後再說").click();
    wait(&mut window, "清除殘留", |_| inside(folder.0.join("成品")).is_empty() && !dead[0].exists());
    assert!(window.query_by_label("還原上次的內容").is_none() && backed_up(&folder) == [30]);
    assert!(close(&mut window));
    drop(window);

    // 正要開啟別的專案時不問。
    let path = folder.0.join("作品.mbproj");
    let another = folder.0.join("另一份.mbproj");
    fs::copy(&path, &another).unwrap();
    let mut window = window_with(&folder, vec![another.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy() && !app.document().items.is_empty());
    assert!(window.state().project_path() == Some(&another) && !window.state().is_dirty());
    assert!(window.query_by_label("還原上次的內容").is_none() && backed_up(&folder) == [30]);
    drop(window);

    // 開啟同一個專案就會問；還原之後不再讀取專案檔，內容要和當掉之前一樣。
    let mut window = window_with(&folder, vec![path.clone()]);
    settle(&mut window);
    window.get_by_label("還原").click();
    wait(&mut window, "還原", |app| !app.is_busy() && !app.document().items.is_empty());
    wait(&mut window, "可以播放", App::is_playable);
    shot(&mut window, "10-restored");
    let document = window.state().document();
    assert!((document.setup.crf, document.setup.fps, document.items[1].shot.hold) == (30, 60, 3));
    let Sound { path: source, range, pulse, .. } = document.songs[0].sound.clone();
    let library = window.state().library();
    assert!(document.items.len() == 4 && source == library.source(&library.tracks()[0]));
    assert!(range.1 > 1.0 && pulse.is_some());
    assert!(window.state().is_dirty() && window.state().project_path() == Some(&path));
    wait(&mut window, "換成新的備份", |_| backed_up(&folder) == [30] && backups(&folder).len() == 3);

    // 存檔後不留備份；再改就有新的，復原到沒有變動時又刪掉。
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert_eq!(project::load(&path).unwrap().project.setup.crf, 30);
    wait(&mut window, "刪掉備份", |_| backups(&folder).is_empty());
    window.state_mut().document_mut().setup.crf = 31;
    wait(&mut window, "備份", |_| backed_up(&folder) == [31]);
    press(&mut window, Key::Z);
    wait(&mut window, "刪掉備份", |_| backups(&folder).is_empty());

    // 沒有問過就消失的視窗也算沒有正常結束，最後的樣子要留下來。捨棄之後才刪掉。
    window.state_mut().document_mut().setup.crf = 32;
    drop(window);
    assert!(sessions().is_empty() && backed_up(&folder) == [32]);
    let mut window = self::window(&folder);
    settle(&mut window);
    window.get_by_label("捨棄").click();
    window.run_steps(2);
    assert!(backups(&folder).is_empty() && window.query_by_label("還原上次的內容").is_none());
    assert!(window.state().document().is_empty() && !window.state().is_dirty());

    // 沒有音樂時畫面是靜止的。改了一個設定就不再操作，也要自己醒來備份。
    window.state_mut().open_files(vec![photo(&folder.0, 0)]);
    wait(&mut window, "照片", |app| !app.is_busy());
    let silent = folder.0.join("無聲.mbproj");
    window.state_mut().save_to(silent.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    drop(window);
    let mut window = window_with(&folder, vec![silent]);
    wait(&mut window, "開啟專案", |app| !app.is_busy() && !app.document().items.is_empty());
    settle(&mut window);
    window.state_mut().document_mut().setup.crf = 33;
    window.step();
    wait_idle(&mut window, "備份", || backed_up(&folder) == [33]);
    drop(window);

    // 照片不見了就連舊的備份也留著：可能只是外接硬碟沒接上。
    fs::remove_dir_all(folder.0.join("無聲_assets")).unwrap();
    let mut window = self::window(&folder);
    settle(&mut window);
    window.get_by_label("還原").click();
    wait(&mut window, "還原", |app| !app.is_busy() && app.is_dirty());
    settle(&mut window);
    assert!(window.query_by_label("有素材找不到").is_some() && backed_up(&folder) == [33, 33]);
}

#[test]
fn clears_only_what_nobody_uses() {
    let folder = Folder::new("cache");
    let temporary = folder.0.join("暫存");
    let trash = temporary.join("mirrorbeat_trash_0123456789");
    let old = temporary.join("mirrorbeat_audio/舊的片段.wav");
    let tool = folder.0.join("使用者資料/tools/deno/deno.exe");
    let mut window = window(&folder);
    settle(&mut window);
    let session = inside(temporary.join("mirrorbeat_work")).remove(0);
    let [undone, current, unused] = ["復原用的.wav", "目前的.wav", "沒人用的.wav"].map(|name| session.join(name));
    for file in [&trash.join("x"), &old, &undone, &current, &unused, &tool] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, vec![0; 2 << 20]).unwrap();
    }
    // 備份馬上寫下第一個樣子，之後要隔一分鐘；中間換過的音樂只有復原紀錄還用得到。
    for file in [&current, &undone, &current] {
        let sound = Sound { leads: false, ..Sound::new("音樂".into(), file.clone(), (0.0, 1.0)) };
        *window.state_mut().document_mut() = Document { songs: vec![Song::new(sound, None)], ..Default::default() };
        settle(&mut window);
    }
    window.set_size(vec2(1440.0, 1200.0)); // 「暫存與快取」在最下面，不必捲動就要看得到。
    window.get_by_label("設定").click();
    window.run_steps(2);
    let text = "可以清除 3 份，共 6.0 MB";
    let started = Instant::now();
    while window.query_by_label(text).is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "沒有算出來");
        settle(&mut window);
    }
    shot(&mut window, "11-settings");
    window.get_by_label("清除快取").click();
    while window.query_by_label("已清除 3 份，釋放 6.0 MB").is_none() {
        assert!(started.elapsed() < Duration::from_secs(60), "沒有清除");
        settle(&mut window);
    }
    assert!(window.query_by_label("沒有可以清除的暫存").is_some());
    assert!([&trash, &old, &unused].iter().all(|path| !path.exists()));
    assert!([&undone, &current, &tool].iter().all(|path| path.exists()), "還在用的，以及安裝的程式都要留著");
    shot(&mut window, "12-cleared");
}
