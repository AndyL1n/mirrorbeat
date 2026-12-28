//! 選取音樂片段的視窗。

use super::{drag, photo, settle, shot, song, wait, window, Folder, Window};
use crate::app::App;
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Role, TouchPhase};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::project::Pulse;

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
        (setup.uniform, setup.step, setup.beats_per_photo) = (true, 0.7, 1);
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

    // 起點不能越過終點；另一端留在原地，不會一起跳走。
    let end = range(&window).1;
    type_edge(&mut window, "起點", "11");
    assert!(close(range(&window).0, end - 0.5) && close(range(&window).1, end), "{:?}", range(&window));
    type_edge(&mut window, "終點", "1");
    assert!(close(range(&window).0, end - 0.5) && close(range(&window).1, end), "{:?}", range(&window));

    // 固定長度：四張、每張一拍，照這首歌的速度算，不是目前的設定。點哪裡就從哪裡開始，拖曳只改變位置。
    let help = |window: &Window, text: &str| window.query_by_label_contains(text).is_some();
    assert!(help(&window, "拖曳中間移動整段") && !help(&window, "長度固定："));
    window.get_by_label_contains("固定長度 2.0").click();
    window.run_steps(3);
    assert!(window.query_by_label_contains("秒夠放完 4 張").is_some());
    assert!(help(&window, "長度固定：") && !help(&window, "拖曳中間移動整段"));
    let fixed = range(&window).1 - range(&window).0;
    // 改起點、終點與按 I、O 都是整段一起移動，不會悄悄取消固定。
    type_edge(&mut window, "起點", "4");
    assert!(close(range(&window).0, 4.0) && close(range(&window).1, 4.0 + fixed), "{:?}", range(&window));
    type_edge(&mut window, "終點", "9");
    assert!(close(range(&window).0, 9.0 - fixed) && close(range(&window).1, 9.0), "{:?}", range(&window));
    assert!(window.get_by_label("全選").accesskit_node().is_disabled());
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
    let inside = window.get_by_label("加到時間軸").rect();
    assert!(inside.right() <= 860.0 && inside.bottom() <= 560.0, "{inside:?}");
    window.set_size(vec2(1440.0, 900.0));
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

    // 空白鍵試聽選取的這段，再按一次停止；Shift＋空白鍵從游標往下播。按鈕的作用完全相同。
    key(&mut window, none, Key::Space);
    assert!(window.query_by_label("■ 停止").is_some() && close(cursor(&window), 10.0));
    key(&mut window, none, Key::Space);
    assert!(window.query_by_label("■ 停止").is_none());
    key(&mut window, Modifiers::SHIFT, Key::Space);
    assert!(window.query_by_label("■ 停止").is_some() && window.query_by_label("▶ 試聽選取").is_some());
    key(&mut window, none, Key::Space);
    let selected_only = |window: &Window| window.query_by_label("▶ 試聽全曲").is_some() && window.query_by_label("■ 停止").is_some();
    assert!(selected_only(&window), "換成試聽選取的這段，和按下按鈕一樣");
    window.get_by_label("▶ 試聽全曲").click();
    window.run_steps(3);
    assert!(window.query_by_label("▶ 試聽選取").is_some());
    window.get_by_label("▶ 試聽選取").click();
    window.run_steps(3);
    window.get_by_label("■ 停止").click();
    window.run_steps(3);
    let start = range(&window).0;
    assert!(window.query_by_label("■ 停止").is_none() && cursor(&window) == start, "停下來回到起點");

    // 試聽選取的這段時點波形：在裡面就從那裡接著播，在外面就停在那裡，都不會變成試聽全曲。
    window.get_by_label("全部顯示").click();
    window.get_by_label_contains("固定長度").click();
    window.run_steps(3);
    window.state_mut().trim_mut().range = (3.0, 9.0);
    key(&mut window, none, Key::Space);
    let place = at(&window, 0.5);
    press_once(&mut window, place);
    assert!(selected_only(&window) && (6.0..7.0).contains(&cursor(&window)), "{}", cursor(&window));
    let place = at(&window, 0.9);
    press_once(&mut window, place);
    assert!(window.query_by_label("■ 停止").is_none() && close(cursor(&window), 10.8), "{}", cursor(&window));

    // Esc 取消，什麼都不改。
    key(&mut window, none, Key::Escape);
    assert!(!window.state().is_trimming() && window.state().document().songs.is_empty());

    // Enter 等於按「加到時間軸」。
    window.state_mut().open_files(vec![song(&folder.0, 12)]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    let (from, to) = (at(&window, 0.25), at(&window, 0.5));
    drag(&mut window, from, to);
    key(&mut window, none, Key::Enter);
    wait(&mut window, "拍點", |app| !app.is_busy());
    let used = window.state().document().songs[0].sound.range;
    assert!(close(used.0, 3.0) && close(used.1, 6.0), "{used:?}");
    let step = window.state().document().setup.step;
    assert!((step * 4.0 - fixed).abs() < 1e-6, "固定的長度要和加到時間軸之後的節奏一致：{step} {fixed}");
}

/// 音樂比照片需要的時間短時，不能鎖成整首而動不了。點背景等於取消。
#[test]
fn a_song_that_is_too_short_cannot_be_locked() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("trim_short");
    let mut window = window(&folder);
    window.state_mut().open_files((0..4).map(|index| photo(&folder.0, index)).collect());
    wait(&mut window, "照片", |app| !app.is_busy());
    window.state_mut().document_mut().setup.beats_per_photo = 8;
    window.state_mut().open_files(vec![song(&folder.0, 8)]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    shot(&mut window, "trim-short");
    assert!(window.query_by_label_contains("整首只有 8.00 秒").is_some());
    assert!(window.get_by_label_contains("固定長度 16.").accesskit_node().is_disabled());
    assert!(window.query_by_label_contains("拉出要用的一段").is_some(), "整段佔滿畫面時，在裡面拖曳是重新框選");
    click(&mut window, pos2(20.0, 450.0));
    assert!(!window.state().is_trimming() && window.state().document().songs.is_empty());
}

/// 選第二首時，照片需要的長度照第二首的速度算；指定過的 BPM 也留著。
#[test]
fn the_needed_length_follows_the_tempo_of_the_new_song() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("trim_tempo");
    let mut window = window(&folder);
    super::import(&mut window, &folder.0);
    let library = window.state().library().clone();
    let slow = song_named(&folder, "慢歌");
    let track = library.add(&slow, &program, None, None, &Default::default(), &|_| {}).unwrap();
    let beats = (0..12).map(f64::from).collect::<Vec<_>>();
    library.set_pulse(&track.id, 60.0, &Pulse { bpm: 60.0, beats: beats.into(), covers: (0.0, 12.0), version: mirrorbeat::beats::VERSION }).unwrap();
    window.state_mut().open_files(vec![slow]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    // 四張、每張 2 拍、每拍 1 秒。
    assert!(window.query_by_label("固定長度 8.00 秒").is_some());
    window.key_press(Key::Enter);
    wait(&mut window, "加入", |app| !app.is_busy() && app.document().songs.len() == 2);
    let added = window.state().document().songs[1].sound.clone();
    assert_eq!((added.bpm_hint, added.pulse.unwrap().bpm), (60.0, 60.0));
}

fn song_named(folder: &Folder, name: &str) -> std::path::PathBuf {
    super::tune(&folder.0, name, 12, 700.0)
}

/// 在起點或終點的欄位輸入數字。
fn type_edge(window: &mut Window, name: &str, text: &str) {
    window.get_by_role_and_label(Role::SpinButton, name).click();
    window.run_steps(3);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text(text.into()));
    window.run_steps(2);
    window.key_press(Key::Enter);
    window.run_steps(3);
}

/// 點一下，不等畫面停下來。
fn press_once(window: &mut Window, place: Pos2) {
    window.hover_at(place);
    window.drag_at(place);
    window.drop_at(place);
    window.run_steps(3);
}
