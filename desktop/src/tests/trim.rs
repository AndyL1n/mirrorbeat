//! 選取音樂片段的視窗。

use super::{drag, photo, settle, shot, song, wait, window, Folder, Window};
use crate::app::App;
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase};
use egui_kittest::kittest::Queryable;

/// 波形上橫向佔 share 的位置。
fn at(window: &Window, share: f32) -> Pos2 {
    let area = window.get_by_label("波形").rect();
    pos2(area.left() + area.width() * share, area.center().y)
}

fn click(window: &mut Window, place: Pos2) {
    window.hover_at(place);
    window.drag_at(place);
    window.drop_at(place);
    settle(window);
}

fn close(one: f64, other: f64) -> bool {
    (one - other).abs() < 0.03
}

#[test]
fn a_part_of_the_music_is_chosen_on_the_waveform() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("trim");
    let mut window = window(&folder);
    let photos = (0..4).map(|index| photo(&folder.0, index)).collect();
    window.state_mut().open_files(photos);
    wait(&mut window, "照片", |app| !app.is_busy());
    {
        let setup = &mut window.state_mut().document_mut().setup;
        (setup.uniform, setup.step) = (true, 0.5);
    }
    window.state_mut().open_files(vec![song(&folder.0, 12)]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    let range = |window: &Window| window.state().trim().range;
    let cursor = |window: &Window| window.state().trim().sight().1;
    let view = |window: &Window| window.state().trim().sight().0;
    let key = |window: &mut Window, modifiers, key| {
        window.key_press_modifiers(modifiers, key);
        window.run_steps(3);
    };
    let none = Modifiers::NONE;
    assert!(close(range(&window).1, 12.0));

    // 一開始全部選取：在裡面拖曳是重新框選，之後拖曳中間是整段移動，拖曳邊緣只改一邊。
    let (from, to) = (at(&window, 0.25), at(&window, 0.5));
    drag(&mut window, from, to);
    assert!(close(range(&window).0, 3.0) && close(range(&window).1, 6.0), "{:?}", range(&window));
    let (from, to) = (at(&window, 0.4), at(&window, 0.5));
    drag(&mut window, from, to);
    assert!(close(range(&window).0, 4.2) && close(range(&window).1, 7.2), "{:?}", range(&window));
    let (from, to) = (at(&window, 0.6), at(&window, 0.75));
    drag(&mut window, from, to);
    assert!(close(range(&window).0, 4.2) && close(range(&window).1, 9.0), "{:?}", range(&window));
    assert!(close(cursor(&window), 4.2), "調整完游標回到起點");

    // 點一下只移動游標；I 和 O 把游標當成起點與終點。
    let before = range(&window);
    let place = at(&window, 0.5);
    click(&mut window, place);
    assert!(range(&window) == before && close(cursor(&window), 6.0));
    key(&mut window, none, Key::I);
    assert!(close(range(&window).0, 6.0) && close(range(&window).1, 9.0));
    let place = at(&window, 0.7);
    click(&mut window, place);
    key(&mut window, none, Key::O);
    assert!(close(range(&window).1, 8.4), "{:?}", range(&window));
    shot(&mut window, "trim-range");

    // 固定長度：四張、每張半秒。點哪裡就從哪裡開始，拖曳只改變位置。
    window.get_by_label("固定長度 2.00 秒").click();
    window.run_steps(3);
    assert!(window.query_by_label_contains("這段 2.00 秒夠放完 4 張").is_some());
    let place = at(&window, 0.25);
    click(&mut window, place);
    assert!(close(range(&window).0, 3.0) && close(range(&window).1, 5.0), "{:?}", range(&window));
    let (from, to) = (at(&window, 0.3), at(&window, 1.2));
    drag(&mut window, from, to);
    assert!(close(range(&window).0, 10.0) && close(range(&window).1, 12.0), "拖不出曲子的範圍");
    shot(&mut window, "trim-locked");

    // 滾輪以滑鼠的位置為中心放大，放大後可以按住 Shift 拖曳或拉捲軸。
    window.hover_at(at(&window, 0.5));
    window.event(Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 5.0),
        phase: TouchPhase::Move,
        modifiers: none,
        source: MouseWheelSource::Unknown,
    });
    settle(&mut window);
    let (start, end) = view(&window);
    assert!(close(end - start, 12.0 * 0.8_f64.powi(5)) && close((start + end) / 2.0, 6.0), "{start} {end}");
    shot(&mut window, "trim-zoomed");
    window.set_size(vec2(860.0, 560.0));
    settle(&mut window);
    shot(&mut window, "trim-small");
    let inside = window.get_by_label("使用這段").rect();
    assert!(inside.right() <= 860.0 && inside.bottom() <= 560.0, "{inside:?}");
    window.set_size(vec2(1280.0, 860.0));
    settle(&mut window);
    let selected = range(&window);
    window.event(Event::ModifiersChanged(Modifiers::SHIFT));
    let (from, to) = (at(&window, 0.5), at(&window, 0.75));
    drag(&mut window, from, to);
    window.event(Event::ModifiersChanged(none));
    let moved = view(&window).0;
    assert!(close(moved, start - (end - start) * 0.25) && range(&window) == selected, "{moved}");
    let bar = window.get_by_label("波形的捲軸").rect();
    click(&mut window, pos2(bar.right() - 4.0, bar.center().y));
    assert!(close(view(&window).1, 12.0), "{:?}", view(&window));

    // 空白鍵試聽選取的這段，再按一次停止；Shift＋空白鍵從游標往下播。
    key(&mut window, none, Key::Space);
    assert!(window.query_by_label("■ 停止").is_some() && close(cursor(&window), 10.0));
    key(&mut window, none, Key::Space);
    assert!(window.query_by_label("■ 停止").is_none());
    key(&mut window, Modifiers::SHIFT, Key::Space);
    assert!(window.query_by_label("■ 停止").is_some() && window.query_by_label("▶ 試聽選取").is_some());
    key(&mut window, Modifiers::SHIFT, Key::Space);

    // Esc 取消，什麼都不改。
    key(&mut window, none, Key::Escape);
    assert!(!window.state().is_trimming() && window.state().document().music.is_none());

    // Enter 等於按「使用這段」。
    window.state_mut().open_files(vec![song(&folder.0, 12)]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    let (from, to) = (at(&window, 0.25), at(&window, 0.5));
    drag(&mut window, from, to);
    key(&mut window, none, Key::Enter);
    wait(&mut window, "拍點", |app| !app.is_busy());
    let used = window.state().document().music.as_ref().unwrap().range;
    assert!(close(used.0, 3.0) && close(used.1, 6.0), "{used:?}");
}
