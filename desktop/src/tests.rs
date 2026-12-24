//! 不開視窗的整體操作測試。素材都是當場產生的；不出聲，也不讀寫使用者的設定。
//!
//! 設定 MIRRORBEAT_SHOTS 資料夾時會把畫面存成 PNG，方便檢查版面。

use crate::{app::App, settings::Settings};
use eframe::egui::{Key, Modifiers, Pos2};
use egui_kittest::{kittest::Queryable, Harness};
use mirrorbeat::alignment::Size;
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

fn window() -> Window {
    Harness::builder()
        .with_size([1280.0, 860.0])
        .with_max_steps(4)
        .allow_missing_glyphs()
        .with_context_setup(crate::use_system_font)
        .build_eframe(|creation| App::new(&creation.egui_ctx, Settings::in_memory(), Vec::new()))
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

#[test]
fn edits_previews_and_exports_a_video() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("workflow");
    let mut window = window();
    settle(&mut window);
    shot(&mut window, "1-empty");

    let photos: Vec<PathBuf> = (0..4).map(|index| photo(&folder.0, index)).collect();
    window.state_mut().open_files(photos);
    wait(&mut window, "照片", |app| !app.is_busy());
    assert_eq!(window.state().document().items.len(), 4);
    // 偵測準不準由 test_rust_detect.py 對照；這裡只確認每張都有結果，再換成已知的圓。
    for (index, item) in window.state_mut().document_mut().items.iter_mut().enumerate() {
        let circle = &mut item.found.as_mut().expect("每張都找得到主體").circle;
        (circle.x, circle.y, circle.radius) = (380.0 + 40.0 * index as f64, 300.0 + 10.0 * index as f64, 164.0);
    }

    let music = song(&folder.0, 8);
    window.state_mut().open_files(vec![music]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    shot(&mut window, "2-trim");
    window.get_by_label("使用這段").click();
    wait(&mut window, "拍點", |app| !app.is_busy() && app.document().music.is_some());
    let bpm = window.state().document().music.as_ref().unwrap().bpm;
    assert!((bpm - 120.0).abs() < 3.0, "{bpm}");
    settle(&mut window);
    shot(&mut window, "3-editing");

    // 拖曳成品中的主體，復原後要回到原位。
    let before = window.state().document().target;
    let center = window.state().output_center();
    drag(&mut window, center, center + eframe::egui::vec2(30.0, 24.0));
    let after = window.state().document().target;
    assert!(after.x > before.x && after.y > before.y && after.radius == before.radius, "{after:?}");
    window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    window.run_steps(2);
    assert_eq!(window.state().document().target, before);
    window.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    window.run_steps(2);
    assert_eq!(window.state().document().target, after);

    {
        let document = window.state_mut().document_mut();
        document.canvas = Size { width: 180, height: 320 };
        document.effects.on = true;
        document.effects.transition = mirrorbeat::fx::Transition::Slide;
        document.texts.title.on = true;
        document.texts.title_text = "測試標題".into();
        document.fade_on = true;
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
