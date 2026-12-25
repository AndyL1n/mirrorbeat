//! 不開視窗的整體操作測試。素材都是當場產生的；不出聲，也不讀寫使用者的設定。
//!
//! 設定 MIRRORBEAT_SHOTS 資料夾時會把畫面存成 PNG，方便檢查版面。

mod photos;
mod trim;
mod youtube;

use crate::{app::App, settings::Settings};
use eframe::egui::{vec2, Key, Modifiers, Pos2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::{kittest::Queryable, Harness};
use mirrorbeat::{alignment::Size, project};
use std::{
    fs,
    path::{Path, PathBuf},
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
    const RATE: u32 = 22_050;
    let mut data = Vec::new();
    for index in 0..RATE * seconds {
        let time = f64::from(index % (RATE / 2)) / f64::from(RATE);
        let value = (time * 880.0 * std::f64::consts::TAU).sin() * (-time * 40.0).exp() * 24_000.0;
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
    let path = folder.join("節拍.wav");
    fs::write(&path, wave).unwrap();
    path
}

fn window(folder: &Folder) -> Window {
    let settings = Settings::in_folder(&folder.0);
    Harness::builder()
        .with_size([1280.0, 860.0])
        .with_max_steps(4)
        .with_step_dt(1.0 / 60.0)
        .allow_missing_glyphs()
        .with_context_setup(crate::use_system_font)
        .build_eframe(|creation| App::new(&creation.egui_ctx, settings, Vec::new()))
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
    // 偵測準不準由 test_rust_detect.py 對照；這裡只確認每張都有結果，再換成已知的圓。
    for (index, item) in window.state_mut().document_mut().items.iter_mut().enumerate() {
        let circle = &mut item.found.as_mut().expect("每張都找得到主體").circle;
        (circle.x, circle.y, circle.radius) = (380.0 + 40.0 * index as f64, 300.0 + 10.0 * index as f64, 164.0);
    }
    let music = song(folder, 8);
    window.state_mut().open_files(vec![music]);
    wait(window, "波形", App::is_trimming);
    settle(window);
    shot(window, "2-trim");
    window.get_by_label("使用這段").click();
    wait(window, "拍點", |app| !app.is_busy() && app.document().music.is_some());
    wait(window, "可以播放", App::is_playable);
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
    let bpm = window.state().document().music.as_ref().unwrap().bpm;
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
        document.setup.effects.transition = mirrorbeat::fx::Transition::Slide;
        document.setup.texts.title.on = true;
        document.setup.texts.title_text = "測試標題".into();
        document.setup.fade_on = true;
    }
    settle(&mut window);
    shot(&mut window, "4-effects");
    window.key_press(Key::Space);
    settle(&mut window);
    assert!(window.state().is_live(), "播放時要顯示即時畫面");
    shot(&mut window, "5-live");
    window.key_press(Key::Space);
    settle(&mut window);

    let output = folder.0.join("成品.mp4");
    window.state_mut().export_to(program.clone(), output.clone()).unwrap();
    wait(&mut window, "輸出", |app| !app.is_busy());
    shot(&mut window, "6-exported");
    let video = mirrorbeat::ffmpeg::capture(
        mirrorbeat::ffmpeg::command(&program)
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]),
        &Default::default(),
        None,
    )
    .unwrap();
    let frames = video.len() / (180 * 320 * 3);
    let seconds = window.state().document().plan().unwrap().spans.last().unwrap().end;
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
        document.items[1].hold = 3;
        document.items[3].skip = true;
        document.setup.canvas = Size { width: 180, height: 320 };
        document.setup.texts.title_text = "標題".into();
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
        fs::remove_file(&*item.photo.path).unwrap();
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
        project.photos.iter().map(|photo| (photo.name.clone(), photo.found, photo.hold, photo.skip)).collect()
    };
    assert_eq!(details(&after), details(&before));
    let order: Vec<Vec<u8>> = after.photos.iter().map(|photo| fs::read(&photo.path).unwrap()).collect();
    assert_eq!(order, [2, 1, 0, 3].map(|index| original[index].clone()));
    let (old, new) = (before.audio.unwrap(), after.audio.unwrap());
    assert_eq!((old.title, old.range, old.analysis), (new.title, new.range, new.analysis));
    assert!(!window.state().is_dirty(), "剛開啟的專案沒有變動");

    // 移除照片並存檔後，仍然可以復原。
    window.key_press(Key::Delete);
    settle(&mut window);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert_eq!(project::load(&path).unwrap().project.photos.len(), 3);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().items.len(), 4);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    let reopened = project::load(&path).unwrap();
    assert!(reopened.missing.is_empty() && reopened.project.photos.len() == 4);
    assert_eq!(fs::read(&reopened.project.photos[0].path).unwrap(), original[2]);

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
    assert!(window.state().document().setup.texts.title_text.is_empty());

    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    window.state_mut().document_mut().setup.crf = 26;
    window.run_steps(2);
    assert!(!close(&mut window) && window.state().is_asking());
    window.get_by_label("儲存").click();
    wait(&mut window, "存檔", |app| !app.is_busy());
    assert!(crf(&path) == 26 && close(&mut window));

    // 輸出過影片就不再詢問，直接存檔。
    drop(window);
    let mut window = self::window(&folder);
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    window.state_mut().export_to(program, folder.0.join("成品.mp4")).unwrap();
    wait(&mut window, "輸出", |app| !app.is_busy());
    window.get_by_label("關閉").click();
    window.state_mut().document_mut().setup.crf = 27;
    window.run_steps(2);
    press(&mut window, Key::N);
    wait(&mut window, "自動存檔", |app| !app.is_busy());
    assert!(window.state().document().is_empty() && crf(&path) == 27);
}
