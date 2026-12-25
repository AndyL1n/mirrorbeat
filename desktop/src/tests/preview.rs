//! 兩個預覽：停著時的效果與轉場、不輸出的片段、點選主體，以及播放中的操作。

use super::{drag, press, settle, shot, tune, wait, window, Folder, Window};
use crate::{
    app::{App, Pick},
    model::Cover,
    player::advance,
};
use eframe::egui::{vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase};
use egui_kittest::kittest::Queryable;
use mirrorbeat::{
    alignment::{Circle, Size},
    detect::{Found, Method},
    fx::Transition,
    project::Layer,
};
use std::path::PathBuf;

const RED: [u8; 3] = [220, 20, 20];
const BLUE: [u8; 3] = [20, 20, 220];

fn plain(folder: &Folder, name: &str, color: [u8; 3]) -> PathBuf {
    let path = folder.0.join(name);
    image::RgbImage::from_pixel(240, 180, image::Rgb(color)).save(&path).unwrap();
    path
}

/// 素色的照片，每張停 1 秒，主體在正中央。
fn fill(window: &mut Window, folder: &Folder, colors: &[[u8; 3]]) {
    let files = colors.iter().enumerate().map(|(index, color)| plain(folder, &format!("{index}.png"), *color)).collect();
    window.state_mut().open_files(files);
    wait(window, "照片", |app| !app.is_busy());
    let document = window.state_mut().document_mut();
    (document.setup.uniform, document.setup.step, document.setup.canvas) = (true, 1.0, Size { width: 320, height: 240 });
    for item in &mut document.items {
        let circle = Circle { x: 120.0, y: 90.0, radius: 60.0 };
        (item.shot.whole, item.shot.found) = (true, Some(Found { circle, method: Method::Manual, confidence: 1.0 }));
    }
    settle(window);
}

fn fade(window: &mut Window, seconds: f64) {
    let effects = &mut window.state_mut().document_mut().setup.effects;
    (effects.on, effects.zoom, effects.flash) = (true, 0.0, 0.0);
    (effects.transition_on, effects.transition, effects.transition_seconds) = (true, Transition::Fade, seconds);
    settle(window);
}

/// 在時間軸空白的地方點一下，移動播放頭。
fn go(window: &mut Window, time: f64) {
    let place = window.state().spot("新的音樂", time);
    drag(window, place, place);
}

fn cover(window: &mut Window, at: f64, length: f64) -> u64 {
    let document = window.state_mut().document_mut();
    let media = document.items[0].media.clone();
    let path = media.path.to_path_buf();
    let layer = Layer { path, name: "子畫面".into(), footage: None, track: 0, at, length, x: 0.5, y: 0.5, width: 0.3, origin: None };
    let cover = Cover::new(media, layer);
    let id = cover.id;
    document.covers.push(cover);
    settle(window);
    id
}

fn wheel(window: &mut Window, at: Pos2, ticks: f32) {
    window.hover_at(at);
    window.event(Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, ticks),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: MouseWheelSource::Unknown,
    });
    settle(window);
}

fn click(window: &mut Window, at: Pos2) {
    window.hover_at(at);
    window.step();
    window.drag_at(at);
    window.step();
    window.drop_at(at);
    window.run_steps(3);
}

#[test]
fn a_paused_preview_shows_effects_and_transitions() {
    let folder = Folder::new("paused_effects");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED, BLUE]);
    fade(&mut window, 0.4);

    // 第 1 秒換成藍色，淡化 0.4 秒。停在一半時兩張都看得到，往後一格藍的更多。
    go(&mut window, 1.2);
    let time = window.state().position();
    assert!(!window.state().is_playing() && (time - 1.2).abs() < 0.03);
    let [blue, _, red] = window.state().output_color(0.5, 0.5);
    assert!((60..180).contains(&blue) && (60..180).contains(&red), "停在轉場中間：{blue} {red}");
    window.key_press(Key::ArrowRight);
    settle(&mut window);
    let [later, _, less] = window.state().output_color(0.5, 0.5);
    assert!(later > blue && less < red, "逐格時也要跟著走：{later} {less}");

    // 從清單挑一張，要看得到那一張，而不是轉場剛開始的前一張。
    window.get_by_label("1. 0.png").click();
    settle(&mut window);
    assert_eq!(window.state().output_color(0.5, 0.5), [20, 20, 220]);
    window.get_by_label("2. 1.png").click();
    settle(&mut window);
    assert_eq!((window.state().current(), window.state().output_color(0.5, 0.5)), (1, [220, 20, 20]));

    // 放大的效果也一樣；關掉就回到原本的畫面。
    window.state_mut().document_mut().setup.effects.transition = Transition::None;
    window.state_mut().document_mut().setup.effects.flash = 100.0;
    settle(&mut window);
    go(&mut window, 1.01);
    let bright = window.state().output_color(0.5, 0.5);
    assert!(bright.iter().all(|&value| value > 180), "閃光：{bright:?}");
    window.state_mut().document_mut().setup.effects.on = false;
    settle(&mut window);
    assert_eq!(window.state().output_color(0.5, 0.5), [220, 20, 20]);
}

#[test]
fn transitions_after_a_video_use_its_last_picture() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("video_transition");
    let mut window = window(&folder);
    let path = folder.0.join("紅色.mp4");
    let mut command = mirrorbeat::ffmpeg::command(&program);
    command.args(["-v", "error", "-f", "lavfi", "-i", "color=red:s=240x180:r=30:d=2", "-pix_fmt", "yuv420p"]).arg(&path);
    mirrorbeat::ffmpeg::capture(&mut command, &Default::default(), None).unwrap();
    fill(&mut window, &folder, &[BLUE, BLUE]);
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "影片", |app| !app.is_busy());
    let document = window.state_mut().document_mut();
    let place = document.items.iter().position(|item| item.media.video.is_some()).unwrap();
    let mut film = document.items.remove(place);
    film.shot.whole = true;
    document.items.insert(1, film);
    settle(&mut window);
    fade(&mut window, 0.4);

    // 直接跳到影片後面的轉場：從來沒有播過那支影片，也要看得到它的最後一格。
    go(&mut window, 2.2);
    wait(&mut window, "影片的最後一格", |app| {
        let [blue, _, red] = app.output_color(0.5, 0.5);
        (60..200).contains(&blue) && (60..200).contains(&red)
    });
    let missing = "前一段影片的畫面還沒準備好，先不顯示轉場";
    assert!(window.query_by_label(missing).is_none());

    // 影片讀不到時沒有轉場，畫面上要說明。
    window.state_mut().document_mut().items[0].shot.seconds = Some(1.5);
    let document = window.state_mut().document_mut();
    let lost = document.items[1].clone();
    let media = crate::model::Media {
        path: std::sync::Arc::new(folder.0.join("不見了.mp4")),
        name: lost.media.name.clone(),
        size: lost.media.size,
        taken: None,
        thumbnail: lost.media.thumbnail.clone(),
        video: lost.media.video.clone(),
    };
    document.items[1].media = std::sync::Arc::new(media);
    settle(&mut window);
    go(&mut window, 2.7);
    wait(&mut window, "只剩下一張", |app| app.output_color(0.5, 0.5) == [220, 20, 20]);
    assert!(window.query_by_label(missing).is_some());
}

#[test]
fn a_hidden_subject_cannot_be_moved() {
    let folder = Folder::new("hidden_subject");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED, BLUE]);
    window.state_mut().document_mut().items.iter_mut().for_each(|item| item.shot.whole = false);
    let id = cover(&mut window, 0.0, 1.0);
    let place = window.state().spot("子畫面", 0.5);
    drag(&mut window, place, place);
    assert_eq!(window.state().picked(), Some(Pick::Layer(id)));

    // 選了子畫面，圓不畫出來；子畫面旁邊的滾輪與拖曳不能動到它。
    let area = window.state().output_area();
    let beside = area.center() + vec2(area.width() * 0.25, area.height() * 0.3);
    let before = window.state().document().setup.target;
    wheel(&mut window, beside, 2.0);
    drag(&mut window, beside, beside + vec2(40.0, 10.0));
    assert_eq!(window.state().document().setup.target, before);
    // 那一下取消了選取，接著就能調整主體。
    assert_eq!(window.state().picked(), None);
    wheel(&mut window, beside, 2.0);
    assert_ne!(window.state().document().setup.target, before);
}

#[test]
fn the_target_stays_on_the_picture_and_alt_does_not_snap() {
    let folder = Folder::new("target");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED]);
    window.state_mut().document_mut().items[0].shot.whole = false;
    settle(&mut window);
    let area = window.state().output_area();
    let scale = area.width() / 320.0;
    let radius = |window: &Window| window.state().document().target_pixels().radius;
    let resize = |window: &mut Window, to: f64, modifiers| {
        let (center, now) = (window.state().output_center(), radius(window) as f32 * scale);
        window.event(Event::ModifiersChanged(modifiers));
        drag(window, center + vec2(now, 0.0), center + vec2(to as f32 * scale, 0.0));
        window.event(Event::ModifiersChanged(Modifiers::NONE));
    };
    // 原始大小是 60 像素，附近會吸住；按住 Alt 就不吸。
    resize(&mut window, 60.6, Modifiers::NONE);
    assert_eq!(radius(&window), 60.0);
    resize(&mut window, 90.0, Modifiers::NONE);
    resize(&mut window, 60.6, Modifiers::ALT);
    assert!((radius(&window) - 60.6).abs() < 0.1, "{}", radius(&window));

    // 圓心拖不出畫面。
    let center = window.state().output_center();
    drag(&mut window, center, area.left_top() - vec2(30.0, 30.0));
    let target = window.state().document().setup.target;
    assert_eq!((target.x, target.y), (0.0, 0.0));
}

#[test]
fn picking_the_subject_can_be_cancelled() {
    let folder = Folder::new("picking");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED, BLUE]);
    window.state_mut().document_mut().items.iter_mut().for_each(|item| item.shot.whole = false);
    settle(&mut window);
    let start = |window: &mut Window| {
        window.get_by_label("點選主體位置").click();
        window.run_steps(3);
        assert!(window.state().is_picking());
    };
    start(&mut window);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(!window.state().is_picking());

    // 照片上下的黑邊不算，還可以再點一次。
    start(&mut window);
    let divider = window.get_by_label("兩個預覽的分隔").rect();
    let left = window.state().settings().library_width + 8.0;
    let middle = (left + divider.left()) / 2.0;
    click(&mut window, eframe::egui::pos2(middle, divider.bottom() - 6.0));
    assert!(window.state().is_picking());
    assert_eq!(window.state().document().items[0].shot.found.unwrap().method, Method::Manual);

    // 換一張、連續選取、加選，或改成整張放進畫面，都不再等著點。
    for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND] {
        window.get_by_label("2. 1.png").click_modifiers(modifiers);
        window.run_steps(3);
        assert!(!window.state().is_picking(), "{modifiers:?}");
        window.get_by_label("1. 0.png").click();
        window.run_steps(3);
        start(&mut window);
    }
    window.get_by_label("整張放進畫面").click();
    window.run_steps(3);
    assert!(!window.state().is_picking());
}

#[test]
fn clips_that_are_left_out_say_so() {
    let folder = Folder::new("left_out");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED, BLUE, RED]);
    let id = cover(&mut window, 0.0, 6.0);
    window.state_mut().document_mut().items[1].shot.skip = true;
    settle(&mut window);
    let skipped = "這個片段設為不輸出";
    assert!(window.query_by_label(skipped).is_none());
    window.get_by_label("2. 1.png").click();
    settle(&mut window);
    assert!(window.query_by_label(skipped).is_some());
    shot(&mut window, "left-out");
    assert_eq!(window.state().output_color(0.5, 0.5), [220, 20, 20]);
    // 播放頭那時候的子畫面和這張無關，不疊上去，也點不到。
    let center = window.state().output_area().center();
    click(&mut window, center);
    assert_eq!((window.state().picked(), window.state().current()), (None, 1));

    // 子畫面比影片長時，播放頭可以停到影片結束之後，畫面上會說明；在那裡也能分割。
    let place = window.state().spot("子畫面", 4.0);
    drag(&mut window, place, place);
    assert!((window.state().position() - 4.0).abs() < 0.05, "{}", window.state().position());
    assert!(window.query_by_label("影片到這裡已經結束，後面的不會輸出").is_some());
    assert_eq!(window.state().picked(), Some(Pick::Layer(id)));
    window.key_press(Key::S);
    settle(&mut window);
    assert_eq!(window.state().document().covers.len(), 2);
    // 從那裡播放就是從頭開始。
    window.key_press(Key::Space);
    window.run_steps(2);
    assert!(window.state().is_playing() && window.state().position() < 0.1);
}

#[test]
fn music_with_covers_only_can_be_paused_on_the_preview() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("covers_only");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED]);
    cover(&mut window, 0.0, 6.0);
    window.state_mut().document_mut().items.clear();
    window.state_mut().open_files(vec![tune(&folder.0, "歌", 6, 880.0)]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    window.get_by_label("加到時間軸").click();
    wait(&mut window, "可以播放", |app| !app.is_busy() && app.is_playable());
    settle(&mut window);
    window.key_press(Key::Space);
    window.run_steps(2);
    assert!(window.state().is_playing());
    let center = window.state().output_area().center();
    click(&mut window, center);
    assert!(!window.state().is_playing(), "點預覽就暫停");
}

#[test]
fn the_source_follows_playback_until_another_clip_is_chosen() {
    let folder = Folder::new("follow");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED, BLUE, RED, BLUE]);
    window.key_press(Key::Space);
    window.run_steps(2);
    advance(1.5);
    window.run_steps(2);
    assert_eq!((window.state().is_playing(), window.state_mut().source()), (true, 1), "左圖跟著播放換");
    // 播放中點別張來看，暫停後就留在那一張。
    window.get_by_label("4. 3.png").click();
    window.run_steps(3);
    assert_eq!((window.state().is_playing(), window.state_mut().source()), (true, 3));
    window.key_press(Key::Space);
    window.run_steps(3);
    assert_eq!((window.state().is_playing(), window.state().current()), (false, 3));
    assert!((window.state().position() - 3.0).abs() < 0.02);
    // 沒有挑別張時，暫停就選到畫面上的那一張。
    window.key_press(Key::Home);
    window.key_press(Key::Space);
    window.run_steps(2);
    advance(2.5);
    window.run_steps(2);
    window.key_press(Key::Space);
    window.run_steps(3);
    assert_eq!(window.state().current(), 2);
}

#[test]
fn the_source_is_folded_from_the_preview() {
    let folder = Folder::new("fold");
    let mut window = window(&folder);
    fill(&mut window, &folder, &[RED]);
    let wide = window.state().output_area().width();
    window.get_by_label("收起原圖預覽").click();
    settle(&mut window);
    assert!(!window.state().settings().source_open && window.query_by_label("兩個預覽的分隔").is_none());
    assert!(window.state().output_area().width() >= wide);
    window.get_by_label("展開原圖預覽").click();
    settle(&mut window);
    assert!(window.state().settings().source_open && window.query_by_label("兩個預覽的分隔").is_some());
    press(&mut window, Key::Z);
    assert!(window.state().settings().source_open, "介面的偏好不算編輯");
}
