//! 多軌時間軸：搬動、裁切、分割，以及把素材拖到軌道上。

use super::{drag, import, photo, press, settle, shot, title, tune, wait, window, Folder, Window};
use crate::{
    app::{App, Pick},
    model::Song,
    player::advance,
};
use eframe::egui::{vec2, Event, Key, Modifiers, Pos2, Role};
use egui_kittest::kittest::Queryable;
use mirrorbeat::project::{Footage, Pulse, Sound};

/// 四張照片與 8 秒、120 BPM 的音樂；每張停 2 拍，也就是 1 秒。
pub(super) fn fill(window: &mut Window, folder: &Folder) {
    import(window, &folder.0);
    let document = window.state_mut().document_mut();
    document.setup.fit = false;
    // 分析出來的拍點會差個幾毫秒，換成剛好的才算得準。
    let beats = (0..=16).map(|beat| f64::from(beat) / 2.0).collect::<Vec<_>>();
    document.songs[0].sound.pulse = Some(Pulse { bpm: 120.0, beats: beats.into(), covers: (0.0, 8.0), version: mirrorbeat::beats::VERSION });
    document.sync_step();
    settle(window);
    assert_eq!(ends(window), [1.0, 2.0, 3.0, 4.0]);
}

/// 每個片段結束的時刻。
pub(super) fn ends(window: &Window) -> Vec<f64> {
    let plan = window.state().document().plan();
    plan.score.spans.iter().map(|span| (span.end * 100.0).round() / 100.0).collect()
}

pub(super) fn holds(window: &Window) -> Vec<u32> {
    window.state().document().items.iter().map(|item| item.shot.hold).collect()
}

fn sounds(window: &Window) -> Vec<Sound> {
    window.state().document().songs.iter().map(|song| song.sound.clone()).collect()
}

/// 片段兩端把手的位置。
fn grip(window: &Window, name: &str) -> Pos2 {
    window.get_by_role_and_label(Role::Splitter, name).rect().center()
}

/// 時間軸上一秒有幾點寬。
fn second(window: &Window) -> f32 {
    window.state().spot("主畫面", 1.0).x - window.state().spot("主畫面", 0.0).x
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.02
}

/// 按住某個按鍵拖曳。
pub(super) fn drag_with(window: &mut Window, modifiers: Modifiers, from: Pos2, to: Pos2) {
    window.event(Event::ModifiersChanged(modifiers));
    drag(window, from, to);
    window.event(Event::ModifiersChanged(Modifiers::NONE));
    window.run_steps(2);
}

#[test]
fn a_fixed_rhythm_makes_every_main_clip_equally_long() {
    let folder = Folder::new("uniform");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    {
        // 一段設了拍數、一段自訂秒數、一段是影片。
        let items = &mut window.state_mut().document_mut().items;
        (items[0].shot.hold, items[1].shot.seconds) = (5, Some(0.3));
        items[2].shot.footage = Some(Footage::new(3.0));
    }
    window.get_by_label("音樂").click();
    settle(&mut window);
    assert_ne!(ends(&window), [1.0, 2.0, 3.0, 4.0]);
    window.get_by_label("固定節奏（每張等長）").click();
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 2.0, 3.0, 4.0]);
    assert!(window.query_by_label("全部改成等長").is_none());
    shot(&mut window, "timeline-uniform");

    // 之後仍然可以單獨調整，也可以一次改回來。
    window.state_mut().document_mut().items[3].shot.hold = 4;
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 2.0, 3.0, 5.0]);
    shot(&mut window, "timeline-uneven");
    window.get_by_label("全部改成等長").click();
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn main_clips_are_trimmed_on_the_beat() {
    let folder = Folder::new("trim_clips");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let step = second(&window);

    // 拖結尾：一次一拍，後面的跟著往後，拍點不會跑掉。
    let end = grip(&window, "主畫面 1. 照片 0.png的結尾");
    drag(&mut window, end, end + vec2(0.45 * step, 0.0));
    assert_eq!((holds(&window), ends(&window)), (vec![3, 0, 0, 0], vec![1.5, 2.5, 3.5, 4.5]));
    shot(&mut window, "timeline-1-trimmed");
    press(&mut window, Key::Z);
    assert_eq!(holds(&window), [0; 4], "一次拖曳就是一步");

    // 拖開頭：只移動和前一段之間的切點，後面的都不動；至少各留一拍。
    let start = grip(&window, "主畫面 3. 照片 2.png的開頭");
    drag(&mut window, start, start - vec2(5.0 * step, 0.0));
    assert_eq!((holds(&window), ends(&window)), (vec![0, 1, 3, 0], vec![1.0, 1.5, 3.0, 4.0]));
    press(&mut window, Key::Z);

    // 按住 Alt 就不對拍，用自訂的秒數。
    let end = grip(&window, "主畫面 2. 照片 1.png的結尾");
    drag_with(&mut window, Modifiers::ALT, end, end + vec2(0.3 * step, 0.0));
    let seconds = window.state().document().items[1].shot.seconds.unwrap();
    assert!((seconds - 1.3).abs() < 0.03 && close(ends(&window)[1], 2.3), "{seconds} {:?}", ends(&window));
    press(&mut window, Key::Z);

    // 鋪滿整首時改了一個，其他的維持原本的長度。
    window.state_mut().document_mut().setup.fit = true;
    settle(&mut window);
    assert_eq!(ends(&window), [2.0, 4.0, 6.0, 8.0]);
    let (end, step) = (grip(&window, "主畫面 1. 照片 0.png的結尾"), second(&window));
    drag(&mut window, end, end - vec2(step, 0.0));
    assert!(!window.state().document().setup.fit && ends(&window)[..3] == [1.0, 3.0, 5.0], "{:?}", ends(&window));

    // 拖到一半按 Esc 就當作沒發生。
    press(&mut window, Key::Z);
    let end = grip(&window, "主畫面 1. 照片 0.png的結尾");
    window.hover_at(end);
    window.step();
    window.drag_at(end);
    window.step();
    window.hover_at(end - vec2(step, 0.0));
    window.run_steps(3);
    assert_ne!(ends(&window)[0], 2.0);
    window.key_press(Key::Escape);
    window.run_steps(2);
    window.drop_at(end - vec2(step, 0.0));
    settle(&mut window);
    assert_eq!(ends(&window), [2.0, 4.0, 6.0, 8.0]);
}

#[test]
fn clips_are_split_at_the_playhead() {
    let folder = Folder::new("split");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.state_mut().document_mut().items[1].shot.hold = 4;
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 3.0, 4.0, 5.0]);

    // 點一下就選取並移動播放頭，再按 S 分割：切在最近的拍點上。
    let place = window.state().spot("主畫面", 2.1);
    drag(&mut window, place, place);
    assert!((window.state().position() - 2.1).abs() < 0.05);
    window.key_press(Key::S);
    settle(&mut window);
    assert_eq!((holds(&window), ends(&window)), (vec![0, 2, 2, 0, 0], vec![1.0, 2.0, 3.0, 4.0, 5.0]));
    let items = &window.state().document().items;
    assert!(items[1].id != items[2].id && std::sync::Arc::ptr_eq(&items[1].media, &items[2].media));
    window.get_by_label("復原").hover();
    settle(&mut window);
    assert!(window.query_by_label_contains("復原：分割片段").is_some());
    press(&mut window, Key::Z);
    assert_eq!(holds(&window), [0, 4, 0, 0]);

    // 音樂切成兩段，接起來和原本一樣；刪掉後段，前段不受影響。
    let place = window.state().spot("音樂", 6.0);
    drag(&mut window, place, place);
    assert!(matches!(window.state().picked(), Some(Pick::Sound(_))));
    let ruler = window.state().spot("音樂", 4.6);
    let empty = window.state().spot("新的音樂", 4.6);
    drag(&mut window, empty, empty);
    drag(&mut window, ruler, ruler);
    window.key_press(Key::S);
    settle(&mut window);
    let [first, second] = &sounds(&window)[..] else { panic!("{:?}", sounds(&window)) };
    let cut = first.range.1;
    assert!((cut - 4.6).abs() < 0.05 && (second.range, second.at) == ((cut, 8.0), cut), "{first:?} {second:?}");
    assert!(first.leads && second.leads && ends(&window) == [1.0, 3.0, 4.0, 5.0], "拍點不能因為分割就跑掉");
    shot(&mut window, "timeline-2-split");
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!(sounds(&window).len(), 1);
    press(&mut window, Key::Z);
    press(&mut window, Key::Z);
    assert_eq!(sounds(&window)[0].range, (0.0, 8.0));
}

#[test]
fn music_is_moved_trimmed_and_muted_on_its_track() {
    let folder = Folder::new("move_music");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let step = second(&window);
    let place = window.state().spot("音樂", 2.0);
    drag(&mut window, place, place); // 選取之後，兩端的把手才畫在最上面。

    // 結尾裁短；拉長時不能超過原曲。
    let end = grip(&window, "音樂 節拍的結尾");
    drag_with(&mut window, Modifiers::ALT, end, end - vec2(2.5 * step, 0.0));
    let sound = sounds(&window).remove(0);
    assert!((sound.range.1 - 5.5).abs() < 0.03 && (sound.at, sound.range.0) == (0.0, 0.0), "{sound:?}");
    let end = grip(&window, "音樂 節拍的結尾");
    drag(&mut window, end, end + vec2(6.0 * step, 0.0));
    assert_eq!(sounds(&window)[0].range, (0.0, 8.0), "拉不出原曲沒有的部分");

    // 開頭裁掉的部分不會讓剩下的聲音換位置；之後還能拉回來。
    let start = grip(&window, "音樂 節拍的開頭");
    drag_with(&mut window, Modifiers::ALT, start, start + vec2(1.25 * step, 0.0));
    let sound = sounds(&window).remove(0);
    assert!((sound.at - 1.25).abs() < 0.03 && (sound.at - sound.range.0).abs() < 1e-9 && sound.range.1 == 8.0, "{sound:?}");
    shot(&mut window, "timeline-3-music");
    let start = grip(&window, "音樂 節拍的開頭");
    drag(&mut window, start, start - vec2(3.0 * step, 0.0));
    assert_eq!((sounds(&window)[0].at, sounds(&window)[0].range), (0.0, (0.0, 8.0)));

    // 整段往後搬；靠近開頭放開就吸回 0。
    let place = window.state().spot("音樂", 3.0);
    drag_with(&mut window, Modifiers::ALT, place, place + vec2(1.3 * step, 0.0));
    let at = sounds(&window)[0].at;
    assert!((at - 1.3).abs() < 0.03 && sounds(&window)[0].range == (0.0, 8.0), "{at}");
    let place = window.state().spot("音樂", 3.0);
    drag(&mut window, place, place - vec2(1.3 * step - 4.0, 0.0));
    assert_eq!(sounds(&window)[0].at, 0.0);

    // 淡入的把手，與軌道名稱旁邊的喇叭。
    let fade = window.get_by_role_and_label(Role::Slider, "音樂 節拍的淡入").rect().center();
    drag(&mut window, fade, fade + vec2(2.0 * step, 0.0));
    assert!((sounds(&window)[0].fade.0 - 2.0).abs() < 0.1, "{:?}", sounds(&window)[0].fade);
    assert!(sounds(&window)[0].fade_on, "拖出淡入就是打開");

    // 關掉之後不淡化，秒數留著；再打開就恢復。拖曳把手只影響那一邊。
    window.state_mut().document_mut().songs[0].sound.fade.1 = 1.5;
    settle(&mut window);
    let before = sounds(&window)[0].fade;
    window.get_by_label("這一段淡入淡出").click();
    settle(&mut window);
    assert_eq!((sounds(&window)[0].fade, sounds(&window)[0].fading()), (before, (0.0, 0.0)));
    shot(&mut window, "timeline-3-fade-off");
    window.get_by_label("這一段淡入淡出").click();
    settle(&mut window);
    assert_eq!(sounds(&window)[0].fading(), before);
    window.get_by_label("這一段淡入淡出").click();
    settle(&mut window);
    let fade = window.get_by_role_and_label(Role::Slider, "音樂 節拍的淡入").rect().center();
    drag(&mut window, fade, fade + vec2(step, 0.0));
    let sound = sounds(&window).remove(0);
    assert!(sound.fade_on && sound.fade.0 > 0.5 && sound.fade.1 == 0.0, "{:?}", sound.fade);

    // 還沒設定過秒數就打開，會先給一個聽得出來的長度。
    let sound = &mut window.state_mut().document_mut().songs[0].sound;
    (sound.fade_on, sound.fade) = (false, (0.0, 0.0));
    settle(&mut window);
    window.get_by_label("這一段淡入淡出").click();
    settle(&mut window);
    assert_eq!(sounds(&window)[0].fading(), (0.5, 1.5));
    window.get_by_label("關閉音樂 1的聲音").click();
    settle(&mut window);
    assert!(sounds(&window)[0].mute && ends(&window) == [1.0, 2.0, 3.0, 4.0], "靜音的音樂照樣決定切點");
    shot(&mut window, "timeline-4-muted");
    window.get_by_label("打開音樂 1的聲音").click();
    settle(&mut window);
    assert!(!sounds(&window)[0].mute);
}

#[test]
fn clips_move_between_the_main_track_and_covers() {
    let folder = Folder::new("covers");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let names = |window: &Window| -> Vec<String> {
        window.state().document().items.iter().map(|item| item.media.name.clone()).collect()
    };

    // 拖到上面那條空的軌道就疊在主畫面上；按住 Ctrl 則兩邊都有。
    let (from, to) = (window.state().spot("主畫面", 1.5), window.state().spot("新的子畫面", 2.0));
    drag(&mut window, from, to);
    let covers = |window: &Window| window.state().document().covers.clone();
    let layer = covers(&window)[0].layer.clone();
    assert_eq!((layer.name.as_str(), layer.at, layer.length, layer.track), ("照片 1.png", 2.0, 1.0, 0));
    assert_eq!(names(&window), ["照片 0.png", "照片 2.png", "照片 3.png"]);
    assert_eq!(window.state().picked(), Some(Pick::Layer(covers(&window)[0].id)));
    let (from, to) = (window.state().spot("主畫面", 0.5), window.state().spot("子畫面", 2.4));
    drag_with(&mut window, Modifiers::COMMAND, from, to);
    assert!(covers(&window).len() == 2 && names(&window).len() == 3);
    assert_eq!(covers(&window)[1].layer.track, 1, "時間重疊就放到上面一條");
    let place = window.state().spot("子畫面", 2.5);
    drag(&mut window, place, place);
    settle(&mut window);
    shot(&mut window, "timeline-5-covers");

    // 在成品上拖曳與縮放。
    let area = window.state().output_area();
    let center = area.center();
    drag(&mut window, center, center + vec2(area.width() * 0.2, area.height() * 0.1));
    let layer = covers(&window)[1].layer.clone();
    assert!((layer.x - 0.7).abs() < 0.01 && (layer.y - 0.6).abs() < 0.01, "{layer:?}");

    // 放回主畫面：拖到兩張之間。
    let place = window.state().spot("子畫面", 2.9);
    let to = window.state().spot("主畫面", 1.1);
    drag(&mut window, place, to);
    assert_eq!(names(&window), ["照片 0.png", "照片 1.png", "照片 2.png", "照片 3.png"]);
    assert!(covers(&window).len() == 1 && covers(&window)[0].layer.track == 0, "空出來的軌道要收起來");
    assert!(window.state().document().items[1].shot.found.is_some(), "主體不必重新找");
    window.get_by_label("復原").hover();
    settle(&mut window);
    assert!(window.query_by_label_contains("復原：移到主畫面").is_some());

    // 往旁邊拖就是換順序。
    let (from, to) = (window.state().spot("主畫面", 0.5), window.state().spot("主畫面", 3.9));
    drag(&mut window, from, to);
    assert_eq!(names(&window), ["照片 1.png", "照片 2.png", "照片 3.png", "照片 0.png"]);
}

#[test]
fn songs_are_dropped_from_the_library_onto_tracks() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("drop_music");
    let mut window = window(&folder);
    let songs = vec![tune(&folder.0, "主題曲", 12, 880.0), tune(&folder.0, "音效", 3, 440.0)];
    window.state_mut().store_music(songs);
    wait(&mut window, "加入多首", |app| !app.is_busy());
    window.state_mut().open_files((0..3).map(|index| photo(&folder.0, index)).collect());
    wait(&mut window, "照片", |app| !app.is_busy());
    window.state_mut().document_mut().setup.fit = false;
    settle(&mut window);
    let row = |window: &Window, name: &str| window.get_by_role_and_label(Role::TreeItem, name).rect().center();

    // 拖到一半的樣子：軌道上先標出會放在哪裡。
    let (from, to) = (row(&window, "主題曲"), window.state().spot("新的音樂", 0.0) + vec2(3.0, 0.0));
    window.hover_at(from);
    window.step();
    window.drag_at(from);
    window.step();
    for step in 1..=5 {
        window.hover_at(from + (to - from) * (step as f32 / 5.0));
        window.step();
    }
    shot(&mut window, "timeline-6-dropping");
    assert!(sounds(&window).is_empty());
    window.drop_at(to);
    wait(&mut window, "拍點", |app| app.is_playable() && app.document().bpm().is_some());
    let first = sounds(&window).remove(0);
    assert_eq!((first.title.as_str(), first.at, first.range, first.track), ("主題曲", 0.0, (0.0, 12.0), 0));
    let cuts = ends(&window);
    assert!(first.leads && (cuts[2] - cuts[0] - 2.0).abs() < 0.05, "{cuts:?}");

    // 短的當作音效：不影響切點，時間重疊就放到下一條。
    let (from, to) = (row(&window, "音效"), window.state().spot("音樂", 1.6));
    drag_with(&mut window, Modifiers::ALT, from, to);
    let second = sounds(&window).remove(1);
    assert!((second.at - 1.6).abs() < 0.05 && !second.leads && second.track == 1, "{second:?}");
    assert_eq!(ends(&window), cuts);
    wait(&mut window, "可以播放", App::is_playable);
    settle(&mut window);
    shot(&mut window, "timeline-7-two-songs");

    // 補上拍點不算編輯：復原一次就是拿掉音效，再一次是拿掉主題曲。
    press(&mut window, Key::Z);
    assert_eq!(sounds(&window).len(), 1);
    press(&mut window, Key::Z);
    assert!(sounds(&window).is_empty() && window.state().document().items.len() == 3);

    // 按鈕放在播放位置；拖到別的地方放開就什麼都不做。
    let (from, nowhere) = (row(&window, "音效"), window.state().output_area().center());
    drag(&mut window, from, nowhere);
    assert!(sounds(&window).is_empty());
    window.get_by_label("加到時間軸").click();
    wait(&mut window, "可以播放", App::is_playable);
    assert_eq!((sounds(&window)[0].title.as_str(), sounds(&window)[0].leads), ("音效", true), "唯一的一首就跟著它");
}

#[test]
fn titles_are_clips_too() {
    let folder = Folder::new("titles");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let step = second(&window);
    let titles = |window: &Window| window.state().document().setup.texts.titles.clone();
    let place = window.state().spot("主畫面", 1.0);
    drag(&mut window, place, place);
    window.get_by_label("加入標題").click();
    settle(&mut window);
    assert_eq!((titles(&window).len(), titles(&window)[0].at), (1, 1.0));
    assert!((window.state().picked(), titles(&window)[0].seconds > 0.0) == (Some(Pick::Title(0)), true));
    window.event(Event::Text("旅行的第一天".into()));
    window.key_press(Key::Escape);
    settle(&mut window);
    assert_eq!(titles(&window)[0].text, "旅行的第一天", "加入後直接打字");

    // 搬動與裁切，吸住切點。
    let length = titles(&window)[0].seconds;
    let place = window.state().spot("文字", 1.5);
    drag(&mut window, place, place + vec2(step - 3.0, 0.0));
    assert_eq!((titles(&window)[0].at, titles(&window)[0].seconds), (2.0, length));
    let end = grip(&window, "標題 旅行的第一天的結尾");
    let target = window.state().spot("文字", 3.0);
    drag(&mut window, end, pos(target, 3.0));
    assert_eq!((titles(&window)[0].at, titles(&window)[0].end()), (2.0, 3.0));
    shot(&mut window, "timeline-8-title");

    // 同時出現的標題分開排；刪除鍵刪的是選取的標題。
    window.state_mut().document_mut().titles_mut().push(title("第二段"));
    settle(&mut window);
    let place = window.state().spot("文字", 2.5);
    drag(&mut window, place, place);
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!(titles(&window).iter().map(|title| title.text.as_str()).collect::<Vec<_>>(), ["第二段"]);
    assert_eq!(window.state().document().items.len(), 4);
}

/// 稍微偏一點，還在吸附的範圍裡。
fn pos(target: Pos2, away: f32) -> Pos2 {
    target + vec2(away, 0.0)
}

#[test]
fn the_playhead_follows_clicks_and_keys() {
    let folder = Folder::new("playhead");
    let mut window = window(&folder);
    fill(&mut window, &folder);

    // 拉動播放頭：預覽跟著換，放開後選到那時候的片段。
    let (from, to) = (window.state().spot("新的音樂", 0.2), window.state().spot("新的音樂", 2.6));
    drag(&mut window, from, to);
    assert!((window.state().position() - 2.6).abs() < 0.03 && window.state().current() == 2);
    shot(&mut window, "timeline-9-playhead");
    window.key_press(Key::ArrowRight);
    window.run_steps(2);
    let after = window.state().position();
    assert!((after - 2.6 - 1.0 / 30.0).abs() < 0.03, "{after}");
    window.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    window.run_steps(2);
    assert!(close(window.state().position(), 3.0) && window.state().current() == 3);
    window.key_press(Key::Home);
    window.run_steps(2);
    assert_eq!((window.state().position(), window.state().current()), (0.0, 0));

    // 滾輪縮放，指著的時刻留在原地；再按一下「顯示整條」就恢復。
    let place = window.state().spot("主畫面", 3.0);
    let before = second(&window);
    window.hover_at(place);
    window.event(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: eframe::egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: eframe::egui::MouseWheelSource::Unknown,
    });
    settle(&mut window);
    assert!(second(&window) > before * 1.8 && (window.state().spot("主畫面", 3.0).x - place.x).abs() < 1.0);
    shot(&mut window, "timeline-10-zoomed");
    window.get_by_label("顯示整條時間軸").click();
    settle(&mut window);
    assert!((second(&window) - before).abs() < 0.01);

    // 播到一半編輯別的片段也不會停；播完回到開頭。
    window.key_press(Key::Space);
    window.run_steps(2);
    advance(1.6);
    settle(&mut window);
    assert!(window.state().is_playing() && close(window.state().position(), 1.6));
    shot(&mut window, "timeline-11-playing");
    window.state_mut().document_mut().setup.target.x = 0.4;
    settle(&mut window);
    assert!(window.state().is_playing() && close(window.state().position(), 1.6));
    window.key_press(Key::Space);
    window.run_steps(2);
    assert!(!window.state().is_playing() && window.state().current() == 1, "停下來就選到畫面上的那一張");
    window.key_press(Key::Space);
    window.run_steps(2);
    advance(3.0);
    settle(&mut window);
    assert!(!window.state().is_playing() && window.state().position() == 0.0);
}

#[test]
fn the_beats_can_come_from_one_track() {
    let folder = Folder::new("beat_source");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    assert!(window.query_by_label("只用音樂 1 的節拍").is_none(), "只有一軌時沒有得選");
    // 從頭到尾重疊的第二首，80 BPM，兩拍是 1.5 秒。
    let mut second = sounds(&window).remove(0);
    let beats = (0..=10).map(|beat| f64::from(beat) * 0.75).collect::<Vec<_>>();
    second.pulse = Some(Pulse { bpm: 80.0, beats: beats.into(), covers: (0.0, 8.0), version: mirrorbeat::beats::VERSION });
    second.track = 1;
    window.state_mut().document_mut().songs.push(Song::new(second, None));
    settle(&mut window);
    let source = |window: &Window| window.state().document().setup.beat_track;
    let bpm = |window: &Window| window.state().document().song_at(2.0).and_then(|song| song.sound.pulse.clone()).unwrap().bpm;
    assert_eq!((source(&window), ends(&window), bpm(&window)), (None, vec![1.0, 2.0, 3.0, 4.0], 120.0), "預設聽先開始的");
    shot(&mut window, "timeline-9-all-beats");

    // 按一下就換過去；尺規、預覽與輸出都用同一份時間表。
    window.get_by_label("只用音樂 2 的節拍").click();
    settle(&mut window);
    assert_eq!((source(&window), ends(&window), bpm(&window)), (Some(1), vec![1.5, 3.0, 4.5, 6.0], 80.0));
    let document = window.state().document();
    let job = document.job(true).unwrap();
    assert_eq!((&job.spans, &job.beats), (&document.plan().score.spans, &document.plan().score.beats));
    assert_eq!((job.beats[1], job.parts.len()), (0.75, 2), "兩首都還聽得到");
    shot(&mut window, "timeline-10-one-track");
    press(&mut window, Key::Z);
    assert_eq!((source(&window), ends(&window)), (None, vec![1.0, 2.0, 3.0, 4.0]));
    press(&mut window, Key::Y);
    assert_eq!((source(&window), ends(&window)), (Some(1), vec![1.5, 3.0, 4.5, 6.0]));

    // 屬性面板是同一個設定。
    window.set_size(vec2(1440.0, 1500.0));
    window.get_by_role_and_label(Role::Tab, "音樂").click();
    settle(&mut window);
    window.get_by_role_and_label(Role::ComboBox, "節拍來源").click();
    settle(&mut window);
    shot(&mut window, "timeline-11-choices");
    window.get_by_role_and_label(Role::Button, "全部音樂（依時間先後）").click();
    settle(&mut window);
    assert_eq!(source(&window), None);
    window.get_by_label("只用音樂 2 的節拍").click();
    settle(&mut window);

    // 編號跟著軌道走：拖到新的一軌還是同一首，刪掉上面那一軌會往前遞補。
    let ids: Vec<u64> = window.state().document().songs.iter().map(|song| song.id).collect();
    let place = window.state().spot("音樂", 7.0);
    drag(&mut window, place, place);
    assert_eq!(window.state().picked(), Some(Pick::Sound(ids[0])));
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!((source(&window), sounds(&window).len(), ends(&window)), (Some(0), 1, vec![1.5, 3.0, 4.5, 6.0]));
    press(&mut window, Key::Z);
    assert_eq!((source(&window), sounds(&window).len()), (Some(1), 2));

    // 刪掉來源那一首，就回到其他的音樂。
    window.state_mut().document_mut().songs.retain(|song| song.id != ids[1]);
    window.state_mut().document_mut().close_gaps();
    settle(&mut window);
    assert_eq!((source(&window), ends(&window)), (None, vec![1.0, 2.0, 3.0, 4.0]));
}
