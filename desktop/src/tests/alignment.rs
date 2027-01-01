//! 未對齊的初始取景、明確偵測與舊專案；全部使用合成素材。

use super::{decode, drag, photo, press, settle, wait, window, window_with, Folder, Window};
use crate::{frames::View, model::Cover};
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use mirrorbeat::{
    alignment::{whole, Circle, Fill, Size},
    detect::{Found, Method},
    encode::{encode_frames, Quality, VideoFormat},
    fx::Trigger,
    photo::open_photo,
    project::{self, Layer},
};
use std::fs;
use std::sync::atomic::Ordering;

fn idle(window: &mut Window) {
    wait(window, "工作", |app| !app.is_busy());
    settle(window);
}

#[test]
fn new_media_align_only_after_explicit_success_and_undo_as_one_batch() {
    let folder = Folder::new("explicit_alignment");
    let mut files: Vec<_> = (0..2).map(|index| photo(&folder.0, index)).collect();
    let blank = folder.0.join("空白.png");
    image::RgbImage::from_pixel(240, 180, image::Rgb([30, 80, 120])).save(&blank).unwrap();
    files.push(blank);
    let mut window = window(&folder);
    window.state_mut().open_files(files);
    idle(&mut window);
    let initial = window.state().document().to_project();
    assert!(initial.shots.iter().all(|shot| shot.whole && shot.found.is_none()));
    assert!(window.state().document().items.iter().all(|item| item.subject().is_none() && !item.needs_review()));
    assert!(window.state().document().job(false).unwrap().clips.iter().all(|clip| clip.subject.is_none()));
    assert!(window.query_by_label_contains("⚠ 找不到主體").is_none());

    // 單選只改選取的那個；未找到的片段不能偷偷進入對齊。
    window.get_by_label("偵測圓鏡").click();
    idle(&mut window);
    let detected = window.state().document().to_project();
    assert!(!detected.shots[0].whole && detected.shots[0].found.is_some());
    assert_eq!(detected.shots[1..], initial.shots[1..]);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().to_project(), initial);
    window.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    settle(&mut window);
    assert_eq!(window.state().document().to_project(), detected);

    press(&mut window, Key::A);
    window.get_by_label("偵測圓鏡").click();
    idle(&mut window);
    let batch = window.state().document().to_project();
    assert!(batch.shots[..2].iter().all(|shot| !shot.whole && shot.found.is_some()));
    assert_eq!(batch.shots[2], initial.shots[2]);
    assert!(window.state().status().contains("找不到主體"));
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().to_project(), detected);

    // 讀取失敗不能清掉先前手動調過的圓或停用狀態。
    let path = window.state().document().items[0].shot.path.clone();
    fs::remove_file(path).unwrap();
    let before = window.state().document().to_project();
    window.get_by_label("全部偵測圓鏡").click();
    idle(&mut window);
    assert_eq!(window.state().document().items[0].shot, before.shots[0]);
}

#[test]
fn canvas_fit_preserves_full_framing_and_ignores_target_circle() {
    let from = Size { width: 1920, height: 1080 };
    let canvas = Size { width: 1080, height: 1920 };
    let fit = whole(from, canvas).unwrap();
    assert_eq!((fit.size, fit.x, fit.y), (Size { width: 1080, height: 608 }, 0, 656));
    let source = Size { width: 240, height: 180 };
    let pixels: Vec<u8> = (0..source.width * source.height * 3).map(|index| (index % 251) as u8).collect();
    let target = Circle { x: 90.0, y: 70.0, radius: 40.0 };
    let view = |target| View::Output { subject: None, target, canvas: source, fill: Fill::Black };
    assert_eq!(view(target).draw(&pixels, source, source, source).unwrap(), pixels);
    let moved = Circle { x: 20.0, y: 30.0, radius: 10.0 };
    assert_eq!(view(moved).draw(&pixels, source, source, source).unwrap(), pixels);
    let aligned = View::Output { subject: Some(target), target: moved, canvas: source, fill: Fill::Black };
    assert_ne!(aligned.draw(&pixels, source, source, source).unwrap(), pixels);
}

#[test]
fn cancelling_already_queued_results_preserves_mixed_manual_states() {
    let folder = Folder::new("queued_detection");
    let mut window = window(&folder);
    window.state_mut().open_files((0..2).map(|index| photo(&folder.0, index)).collect());
    idle(&mut window);
    let circle = Circle { x: 340.0, y: 280.0, radius: 90.0 };
    let found = Found { circle, method: Method::Manual, confidence: 1.0 };
    let document = window.state_mut().document_mut();
    for (index, item) in document.items.iter_mut().enumerate() {
        item.shot.found = Some(found);
        item.shot.whole = index == 0;
    }
    document.setup.target = Circle { x: 0.3, y: 0.7, radius: 0.2 };
    let before = document.to_project();
    let changed = Found { circle: Circle { radius: 60.0, ..circle }, ..found };
    let results = document.items.iter().map(|item| (item.id, Some(changed))).collect();
    let cancel = window.state_mut().queue_detection(results);
    cancel.store(true, Ordering::Relaxed);
    idle(&mut window);
    assert_eq!(window.state().document().to_project(), before);
    assert!(window.state().status().contains("已取消"));
}

#[test]
fn old_saved_alignment_and_missing_circles_are_not_redetected_on_open_or_restore() {
    let folder = Folder::new("saved_alignment");
    let mut window = window(&folder);
    window.state_mut().settings_mut().bundle = false;
    window.state_mut().open_files((0..3).map(|index| photo(&folder.0, index)).collect());
    idle(&mut window);
    let document = window.state_mut().document_mut();
    let circle = Circle { x: 330.0, y: 290.0, radius: 90.0 };
    document.items[0].shot.whole = false;
    document.items[0].shot.found = Some(Found { circle, method: Method::Manual, confidence: 1.0 });
    document.items[1].shot.whole = false;
    document.setup.target = Circle { x: 0.3, y: 0.7, radius: 0.2 };
    let media = document.items[0].media.clone();
    let layer = Layer {
        path: media.path.to_path_buf(), name: media.name.clone(), footage: None, track: 0,
        at: 0.0, length: 0.4, x: 0.2, y: 0.8, width: 0.35, origin: None,
    };
    document.covers.push(Cover::new(media, layer));
    let expected = document.to_project();
    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    idle(&mut window);
    let saved = project::load(&path).unwrap().project;
    assert_eq!(saved, expected);
    // 產生未存的草稿，再用相同設定資料夾還原，兩種模式都得保留。
    window.state_mut().document_mut().setup.crf = 27;
    wait(&mut window, "自動備份", |_| super::backed_up(&folder) == [27]);
    let draft = window.state().document().to_project();
    drop(window);
    let mut restored = self::window(&folder);
    settle(&mut restored);
    restored.get_by_label("還原").click();
    idle(&mut restored);
    assert_eq!(restored.state().document().to_project(), draft);
    drop(restored);
    let mut opened = window_with(&folder, vec![path]);
    settle(&mut opened);
    if let Some(later) = opened.query_by_label("稍後再說") {
        later.click();
    }
    idle(&mut opened);
    assert_eq!(opened.state().document().to_project(), saved);
    assert!(opened.state().document().items[1].shot.found.is_none());
    press(&mut opened, Key::N);
    assert!(opened.state().document().is_empty());
    opened.state_mut().open_files(vec![photo(&folder.0, 5)]);
    idle(&mut opened);
    assert!(opened.state().document().items[0].shot.whole);
    assert!(opened.state().document().items[0].shot.found.is_none());
}

#[test]
fn photo_and_video_preview_and_export_ignore_target_until_detection_succeeds() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("unaligned_output");
    let picture = photo(&folder.0, 0);
    let video = folder.0.join("幾何.mp4");
    let frame = open_photo(&picture).unwrap().shrink(450).unwrap();
    let format = VideoFormat { width: frame.size.width, height: frame.size.height, fps: 10 };
    encode_frames(&program, &video, false, &format, Quality::default(), None, &Default::default(), |writer| {
        for _ in 0..4 {
            writer.write_all(&frame.bgr).map_err(|error| error.to_string())?;
        }
        Ok(())
    }).unwrap();
    let mut window = window(&folder);
    window.state_mut().open_files(vec![picture.clone(), video]);
    idle(&mut window);
    assert!(window.state().document().items.iter().all(|item| item.shot.whole && item.shot.found.is_none()));
    {
        let document = window.state_mut().document_mut();
        document.setup.canvas = Size { width: 450, height: 320 };
        (document.setup.uniform, document.setup.step, document.setup.fps) = (true, 0.4, 10);
        document.setup.fill = Fill::Black;
        document.setup.effects.trigger = Trigger::Cut;
        document.setup.effects.zoom = 25.0;
    }
    let mut unaligned = Vec::new();
    for effects in [false, true] {
        window.state_mut().document_mut().setup.effects.on = effects;
        settle(&mut window);
        let point = window.state().spot("新的音樂", 0.45);
        drag(&mut window, point, point);
        if effects {
            assert!(window.state().output_zoom() > 1.0, "預覽必須位於節拍放大正在發生的時刻");
        }
        let preview = window.state().output_pixels();
        assert!(!preview.0.is_empty());
        let render = |window: &mut Window, name: &str| {
            let output = folder.0.join(name);
            window.state_mut().export_to(program.clone(), output.clone()).unwrap();
            idle(window);
            window.get_by_label("關閉").click();
            settle(window);
            decode(&output, &["-f", "rawvideo", "-pix_fmt", "bgr24"])
        };
        let before = render(&mut window, if effects { "效果前.mp4" } else { "取景前.mp4" });
        window.state_mut().document_mut().setup.target = Circle { x: 0.1, y: 0.2, radius: 0.12 };
        settle(&mut window);
        assert_eq!(window.state().output_pixels(), preview, "未對齊的預覽不讀取目標圓");
        let after = render(&mut window, if effects { "效果後.mp4" } else { "取景後.mp4" });
        assert_eq!(after, before, "照片與影片的輸出都不受目標圓影響");
        unaligned = after;
        window.state_mut().document_mut().setup.target = project::Setup::default().target;
    }
    window.get_by_label("全部偵測圓鏡").click();
    idle(&mut window);
    assert!(window.state().document().items.iter().all(|item| item.subject().is_some()));
    assert!(window.state().document().job(false).unwrap().clips.iter().all(|clip| clip.subject.is_some()));
    let output = folder.0.join("對齊後.mp4");
    window.state_mut().export_to(program, output.clone()).unwrap();
    idle(&mut window);
    assert_ne!(decode(&output, &["-f", "rawvideo", "-pix_fmt", "bgr24"]), unaligned);
    let source = open_photo(&picture).unwrap();
    let item = &window.state().document().items[0];
    let canvas = window.state().document().setup.canvas;
    let aligned = View::Output { subject: item.subject(), target: window.state().document().target_pixels(), canvas, fill: Fill::Black };
    let plain = View::Output { subject: None, target: window.state().document().target_pixels(), canvas, fill: Fill::Black };
    assert_ne!(aligned.draw(&source.bgr, source.size, source.size, canvas).unwrap(), plain.draw(&source.bgr, source.size, source.size, canvas).unwrap());
}
