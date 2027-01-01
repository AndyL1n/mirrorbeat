//! 照片清單與時間軸上容易改錯資料的操作。

use super::{drag, import, photo, press, settle, shot, title, video::clip, wait, window, Folder, Window};
use crate::{app::Pick, player::advance};
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, Pos2, Role};
use egui_kittest::kittest::Queryable;
use mirrorbeat::{
    alignment::Circle,
    detect::{Found, Method},
    project::{Footage, Pulse},
};
use std::sync::Arc;

/// 四張照片與 8 秒、120 BPM 的音樂；每張停 2 拍，也就是 1 秒。intro 是前面幾拍沒有拍點。
fn fill(window: &mut Window, folder: &Folder, intro: u32) {
    import(window, &folder.0);
    let document = window.state_mut().document_mut();
    document.setup.fit = false;
    let beats: Vec<f64> = (intro..=16).map(|beat| f64::from(beat) / 2.0).collect();
    document.songs[0].sound.pulse = Some(Pulse { bpm: 120.0, beats: beats.into(), covers: (0.0, 8.0), version: mirrorbeat::beats::VERSION });
    settle(window);
}

fn ends(window: &Window) -> Vec<f64> {
    let plan = window.state().document().plan();
    plan.score.spans.iter().map(|span| (span.end * 100.0).round() / 100.0).collect()
}

fn names(window: &Window) -> Vec<String> {
    window.state().document().items.iter().map(|item| item.media.name.clone()).collect()
}

fn film(window: &mut Window, index: usize, start: f64, length: f64) {
    window.state_mut().document_mut().items[index].shot.footage = Some(Footage { start, ..Footage::new(length) });
    settle(window);
}

fn grip(window: &Window, name: &str) -> Pos2 {
    window.get_by_role_and_label(Role::Splitter, name).rect().center()
}

fn second(window: &Window) -> f32 {
    window.state().spot("主畫面", 1.0).x - window.state().spot("主畫面", 0.0).x
}

fn drag_with(window: &mut Window, modifiers: Modifiers, from: Pos2, to: Pos2) {
    window.event(Event::ModifiersChanged(modifiers));
    drag(window, from, to);
    window.event(Event::ModifiersChanged(Modifiers::NONE));
    window.run_steps(2);
}

fn click(window: &mut Window, lane: &str, time: f64) {
    let place = window.state().spot(lane, time);
    drag(window, place, place);
}

fn key(window: &mut Window, key: Key) {
    window.key_press(key);
    settle(window);
}

fn doubt(window: &mut Window, places: &[usize]) {
    for (place, item) in window.state_mut().document_mut().items.iter_mut().enumerate() {
        item.shot.found.as_mut().unwrap().confidence = if places.contains(&place) { 0.2 } else { 1.0 };
    }
    settle(window);
}

#[test]
fn the_filtered_list_never_reorders_or_hides_what_is_removed() {
    let folder = Folder::new("filtered");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    doubt(&mut window, &[2, 3]);
    window.get_by_label("⚠ 需檢查 2 個").click();
    settle(&mut window);
    let original = names(&window);
    // 清單只剩三列，放在第二列上緣不是「第一張之前」的意思。
    let from = window.state().spot("主畫面", 0.5);
    let to = window.get_by_label("4. 照片 3.png").rect().center_bottom() - vec2(0.0, 4.0);
    drag(&mut window, from, to);
    assert_eq!(names(&window), original);

    // 清空主畫面就是全部，不是只有列出來的。
    window.get_by_label("編輯").click();
    window.run_steps(3);
    window.get_by_label_contains("清空主畫面").click();
    settle(&mut window);
    assert!(names(&window).is_empty());
    press(&mut window, Key::Z);
    assert_eq!(names(&window), original);
}

#[test]
fn the_menu_acts_on_every_selected_photo() {
    let folder = Folder::new("many_chosen");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    window.state_mut().document_mut().items[1].shot.skip = true;
    doubt(&mut window, &[0, 2, 3]);
    let mut attempt = 0;
    let mut open = |window: &mut Window| {
        attempt += 1;
        eprintln!("開選單第 {attempt} 次前：選取 {:?}、修飾鍵 {:?}", window.state().chosen(), window.ctx.input(|input| input.modifiers));
        let before = window.get_by_label("2. 照片 1.png").rect();
        // 不輸出會縮短排程並換回可播放片段，接著才揭示選取列；不能點上一格留下的座標。
        settle(window);
        let stable = window.get_by_label("2. 照片 1.png").rect();
        window.step();
        assert_eq!(window.get_by_label("2. 照片 1.png").rect(), stable, "第 {attempt} 次：點擊前素材列應已停止捲動");
        eprintln!("第二列穩定前 {before:?}、穩定後 {stable:?}");
        window.get_by_label("2. 照片 1.png").click();
        window.run_steps(3);
        assert_eq!(window.state().chosen(), (1, vec![1]), "第 {attempt} 次：普通點擊應先只選第二列");
        let fourth = window.get_by_label("4. 照片 3.png");
        let actions = window.get_by_label("加入照片與影片…").rect();
        eprintln!("第四列 {:?}、底部按鈕 {actions:?}、修飾鍵 {:?}", fourth.rect(), window.ctx.input(|input| input.modifiers));
        assert!(fourth.rect().bottom() <= actions.top(), "部分可見的素材節點不能涵蓋底部按鈕：{:?} / {actions:?}", fourth.rect());
        fourth.click_modifiers(Modifiers::SHIFT);
        window.run_steps(3);
        assert_eq!(window.state().chosen(), (3, vec![1, 2, 3]), "第 {attempt} 次：Shift 應從第二列選到第四列");
        window.get_by_label("4. 照片 3.png").click_secondary();
        window.run_steps(3);
        assert_eq!(window.state().chosen().1, [1, 2, 3], "第 {attempt} 次：右鍵應保留既有多選");
    };
    let sure = |window: &Window| -> Vec<bool> {
        window.state().document().items.iter().map(|item| item.shot.found.unwrap().confidence == 1.0).collect()
    };
    open(&mut window);
    window.get_by_label("這 3 個偵測沒問題").click();
    window.run_steps(3);
    assert_eq!(sure(&window), [false, true, true, true], "只標記選取的，不輸出的不必檢查");

    // 只有一張不輸出時沒有打勾，按一下就全部不輸出，再按一下全部恢復。
    for skip in [true, false] {
        open(&mut window);
        // 彈出選單最後加入；以語義順序選它，不靠可能和底部按鈕重疊的座標排序。
        window.get_all_by_label("不輸出").last().unwrap().click();
        window.run_steps(3);
        let skips: Vec<bool> = window.state().document().items.iter().map(|item| item.shot.skip).collect();
        assert_eq!(skips, [false, skip, skip, skip]);
    }

    // 在檔案總管中顯示：每個資料夾開一個就好。
    open(&mut window);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert_eq!(window.state().files_to_show().len(), 1);
    let document = window.state_mut().document_mut();
    let other = document.items[2].media.clone();
    let media = crate::model::Media {
        path: Arc::new(folder.0.join("別處/照片.png")),
        name: other.name.clone(),
        size: other.size,
        taken: None,
        thumbnail: other.thumbnail.clone(),
        video: None,
    };
    document.items[2].media = Arc::new(media);
    window.run_steps(2);
    assert_eq!(window.state().files_to_show().len(), 2);
}

#[test]
fn the_last_doubtful_photo_ends_the_review() {
    let folder = Folder::new("reviewed");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    doubt(&mut window, &[1]);
    window.get_by_label("2. 照片 1.png").click();
    window.run_steps(3);
    window.key_press(Key::F4);
    window.run_steps(3);
    assert!(window.query_by_label("需檢查的片段都看完了").is_some());
}

#[test]
fn an_unselected_clip_is_dragged_alone() {
    let folder = Folder::new("alone");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    click(&mut window, "主畫面", 0.5);
    // 按住 Ctrl 拖沒選到的第三張：疊上去的是它，不是原本選的第一張。
    let (from, to) = (window.state().spot("主畫面", 2.5), window.state().spot("新的子畫面", 1.0));
    drag_with(&mut window, Modifiers::COMMAND, from, to);
    let covers: Vec<String> = window.state().document().covers.iter().map(|cover| cover.layer.name.clone()).collect();
    assert_eq!(covers, ["照片 2.png"]);
    assert_eq!((names(&window).len(), window.state().chosen()), (4, (2, vec![2])));
}

#[test]
fn a_clip_keeps_its_settings_on_the_way_to_covers_and_back() {
    let folder = Folder::new("there_and_back");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    film(&mut window, 1, 2.0, 9.0);
    {
        let shot = &mut window.state_mut().document_mut().items[1].shot;
        (shot.hold, shot.whole) = (3, true);
        shot.found.as_mut().unwrap().circle.radius = 77.0;
    }
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 2.5, 3.5, 4.5]);
    let before = window.state().document().items[1].shot.clone();
    let there = |window: &mut Window| {
        let (from, to) = (window.state().spot("主畫面", 1.7), window.state().spot("新的子畫面", 1.0));
        drag(window, from, to);
    };
    there(&mut window);
    let layer = window.state().document().covers[0].layer.clone();
    assert!((layer.length - 1.5).abs() < 1e-6 && layer.footage == before.footage, "裁過的長度要留著：{layer:?}");

    // 放回去和原本一樣；按住 Ctrl 就兩邊都有。
    let back = |window: &mut Window, modifiers| {
        let (from, to) = (window.state().spot("子畫面", layer.at + 0.7), window.state().spot("主畫面", 1.1));
        drag_with(window, modifiers, from, to);
    };
    back(&mut window, Modifiers::COMMAND);
    assert_eq!((window.state().document().covers.len(), names(&window).len()), (1, 4));
    assert!(window.state().document().items[1].shot == before);
    press(&mut window, Key::Z);
    back(&mut window, Modifiers::NONE);
    assert!(window.state().document().covers.is_empty() && window.state().document().items[1].shot == before);

    // 在子畫面軌上又裁短的，回到主畫面也是那麼長。
    there(&mut window);
    window.state_mut().document_mut().covers[0].layer.length = 0.8;
    settle(&mut window);
    let (from, to) = (window.state().spot("子畫面", layer.at + 0.4), window.state().spot("主畫面", 1.1));
    drag(&mut window, from, to);
    let shot = &window.state().document().items[1].shot;
    assert!(shot.seconds == Some(0.8) && shot.found == before.found && shot.whole);
}

#[test]
fn a_cover_returns_to_the_main_track_unchanged_after_reopening() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("cover_reopened");
    let mut window = window(&folder);
    window.state_mut().open_files(vec![photo(&folder.0, 0), clip(&folder)]);
    wait(&mut window, "匯入", |app| !app.is_busy());
    window.state_mut().document_mut().setup.uniform = true; // 沒有音樂也排得出時間。
    let place = window.state().document().items.iter().position(|item| item.media.video.is_some()).unwrap();
    {
        let shot = &mut window.state_mut().document_mut().items[place].shot;
        let circle = Circle { x: 150.0, y: 80.0, radius: 41.0 };
        shot.found = Some(Found { circle, method: Method::Manual, confidence: 1.0 });
        (shot.whole, shot.seconds) = (true, Some(1.5));
        shot.footage.as_mut().unwrap().start = 1.0;
    }
    settle(&mut window);
    let before = window.state().document().items[place].shot.clone();
    let from = window.state().spot("主畫面", ends(&window)[place] - 0.7);
    let to = window.state().spot("新的子畫面", 1.0);
    drag(&mut window, from, to);
    let document = window.state().document();
    assert_eq!((document.items.len(), document.covers.len()), (1, 1));

    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    window.state_mut().open_files(vec![path]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    settle(&mut window);
    assert!(!window.state().is_dirty(), "剛開啟的專案沒有變動");
    let middle = window.state().document().covers[0].layer.at + 0.75;
    click(&mut window, "子畫面", middle);
    window.get_by_label("移到主畫面").click();
    settle(&mut window);
    let document = window.state().document();
    assert!(document.covers.is_empty());
    let shot = &document.items.iter().find(|item| item.media.video.is_some()).unwrap().shot;
    assert_eq!((shot.found, shot.whole, shot.hold), (before.found, before.whole, before.hold));
    assert_eq!((shot.seconds, shot.footage), (before.seconds, before.footage));
    assert!(!window.state().is_busy(), "手動的圓還在，不必重新偵測");
}

#[test]
fn trimming_never_goes_past_the_footage() {
    let folder = Folder::new("past_footage");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    // 第一張照片前面沒有切點，不給把手。
    assert!(window.query_by_role_and_label(Role::Splitter, "主畫面 1. 照片 0.png的開頭").is_none());
    assert!(window.query_by_role_and_label(Role::Splitter, "主畫面 2. 照片 1.png的開頭").is_some());

    // 影片只剩 1.7 秒，結尾最多拉到 3 拍。
    film(&mut window, 1, 0.0, 1.7);
    window.state_mut().document_mut().items[1].shot.hold = 2;
    settle(&mut window);
    let step = second(&window);
    let end = grip(&window, "主畫面 2. 照片 1.png的結尾");
    drag(&mut window, end, end + vec2(3.0 * step, 0.0));
    assert_eq!((window.state().document().items[1].shot.hold, ends(&window)), (3, vec![1.0, 2.5, 3.5, 4.5]));
    press(&mut window, Key::Z);
    assert_eq!(ends(&window), [1.0, 2.0, 3.0, 4.0]);

    // 後面那張照片的開頭也一樣，超過的話後面的全部會跟著跑掉。
    window.state_mut().document_mut().items[2].shot.hold = 6;
    settle(&mut window);
    let step = second(&window);
    let start = grip(&window, "主畫面 3. 照片 2.png的開頭");
    drag(&mut window, start, start + vec2(2.0 * step, 0.0));
    assert_eq!(ends(&window), [1.0, 2.5, 5.0, 6.0]);
    press(&mut window, Key::Z);
    let start = grip(&window, "主畫面 3. 照片 2.png的開頭");
    drag_with(&mut window, Modifiers::ALT, start, start + vec2(2.0 * step, 0.0));
    assert_eq!(ends(&window)[1..3], [2.7, 5.0]);
}

#[test]
fn a_video_during_the_intro_is_trimmed_by_one_beat() {
    let folder = Folder::new("intro_video");
    let mut window = window(&folder);
    fill(&mut window, &folder, 8);
    film(&mut window, 0, 0.0, 9.0);
    window.state_mut().document_mut().items[0].shot.hold = 3;
    settle(&mut window);
    assert_eq!(ends(&window)[0], 1.5);
    let step = second(&window);
    let end = grip(&window, "主畫面 1. 照片 0.png的結尾");
    drag(&mut window, end, end + vec2(0.45 * step, 0.0));
    assert_eq!((window.state().document().items[0].shot.hold, ends(&window)[0]), (4, 2.0));
}

#[test]
fn titles_without_an_end_only_snap_by_their_start() {
    let folder = Folder::new("open_title");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    let mut open = title("片名");
    (open.at, open.seconds) = (0.3, 0.0);
    window.state_mut().document_mut().titles_mut().push(open);
    let mut other = title("另一段");
    (other.at, other.seconds) = (5.0, 1.03);
    window.state_mut().document_mut().titles_mut().push(other);
    settle(&mut window);
    // 往後 0.2 秒會到 0.5 秒的拍點；畫出來的終點靠近別的東西，也不能把它拉走。
    let step = second(&window);
    let place = window.state().spot("文字", 1.0);
    drag(&mut window, place, place + vec2(0.13 * step, 0.0));
    let at = window.state().document().setup.texts.titles[0].at;
    assert!((at - 0.43).abs() < 0.02 || at == 0.5, "{at}");
    assert_eq!(window.state().document().setup.texts.titles[0].seconds, 0.0);
}

#[test]
fn fades_fit_the_music_that_is_left() {
    let folder = Folder::new("short_fades");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    let sound = &mut window.state_mut().document_mut().songs[0].sound;
    (sound.fade_on, sound.fade) = (true, (3.0, 3.0));
    settle(&mut window);
    let fade = |window: &Window, index: usize| window.state().document().songs[index].sound.fade;
    click(&mut window, "音樂", 4.0);
    // 淡入拉到底，碰到淡出就停。
    let step = second(&window);
    let handle = window.get_by_role_and_label(Role::Slider, "音樂 節拍的淡入").rect().center();
    drag(&mut window, handle, handle + vec2(4.0 * step, 0.0));
    let (start, end) = fade(&window, 0);
    assert!((start - 5.0).abs() < 0.02 && end == 3.0, "{start} {end}");
    press(&mut window, Key::Z);

    // 切短之後，淡化不能比剩下的還長。
    click(&mut window, "音樂", 2.0);
    key(&mut window, Key::S);
    assert_eq!(window.state().document().songs.len(), 2);
    let cut = window.state().document().songs[0].sound.seconds();
    assert!((fade(&window, 0).0 - cut).abs() < 1e-9 && fade(&window, 0).1 == 0.0 && fade(&window, 1) == (0.0, 3.0));
    press(&mut window, Key::Z);
    click(&mut window, "音樂", 4.0);
    let end = grip(&window, "音樂 節拍的結尾");
    drag(&mut window, end, end - vec2(4.0 * step, 0.0));
    let (fade_in, fade_out) = fade(&window, 0);
    let length = window.state().document().songs[0].sound.seconds();
    assert!(length < 4.1 && fade_in + fade_out <= length + 1e-9, "{fade_in} {fade_out} {length}");
}

#[test]
fn splitting_respects_the_magnet_and_the_selection() {
    let folder = Folder::new("exact_split");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    window.state_mut().document_mut().items[0].shot.hold = 4;
    settle(&mut window);
    click(&mut window, "主畫面", 1.2);
    key(&mut window, Key::N); // 關掉吸附就切在播放頭上。
    let time = window.state().position();
    key(&mut window, Key::S);
    let first = window.state().document().items[0].shot.seconds.unwrap();
    assert!((first - time).abs() < 1e-6 && (ends(&window)[1] - 2.0).abs() < 1e-6, "{first} {time}");
    press(&mut window, Key::Z);
    key(&mut window, Key::N);
    click(&mut window, "主畫面", 1.2);
    key(&mut window, Key::S);
    assert_eq!(ends(&window)[..2], [1.0, 2.0]);
    press(&mut window, Key::Z);

    // 選到不輸出的片段時，不能切到播放頭下面的別張。
    window.state_mut().document_mut().items[3].shot.skip = true;
    click(&mut window, "主畫面", 1.2);
    window.get_by_label("4. 照片 3.png").click();
    window.run_steps(3);
    key(&mut window, Key::S);
    assert_eq!(names(&window).len(), 4);
    assert!(window.query_by_label("選取的片段不會輸出，不能分割").is_some());
}

#[test]
fn the_playhead_goes_wherever_the_timeline_is_clicked() {
    let folder = Folder::new("playhead_everywhere");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    // 靜音的音樂、隱藏的標題照樣移動播放頭；音樂比影片長的部分也去得了。
    window.state_mut().document_mut().songs[0].sound.mute = true;
    let mut hidden = title("隱藏");
    (hidden.at, hidden.seconds, hidden.style.on) = (0.0, 3.0, false);
    window.state_mut().document_mut().titles_mut().push(hidden);
    settle(&mut window);
    for (lane, time) in [("音樂", 1.3), ("文字", 2.3), ("音樂", 6.3)] {
        click(&mut window, lane, time);
        assert!((window.state().position() - time).abs() < 0.03, "{lane} {time}：{}", window.state().position());
    }
    key(&mut window, Key::S);
    assert_eq!(window.state().document().songs.len(), 2, "影片結束之後的音樂也能分割");
    press(&mut window, Key::Z);

    // 尺規不會取消選取，才能先選片段再移動播放頭；點空白處才會。
    click(&mut window, "音樂", 3.0);
    let ruler = pos2(window.state().spot("主畫面", 1.7).x, window.get_by_role_and_label(Role::Slider, "時間軸").rect().top() + 8.0);
    drag(&mut window, ruler, ruler);
    assert!(matches!(window.state().picked(), Some(Pick::Sound(_))) && (window.state().position() - 1.7).abs() < 0.03);
    click(&mut window, "新的音樂", 1.7);
    assert_eq!(window.state().picked(), None);

    // 選一張照片，播放頭就回到它那裡。
    click(&mut window, "音樂", 6.3);
    window.get_by_label("2. 照片 1.png").click();
    settle(&mut window);
    assert_eq!((window.state().position(), window.state().current()), (1.0, 1));
}

#[test]
fn scrubbing_pauses_and_snaps_to_every_track() {
    let folder = Folder::new("scrub");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    let mut other = title("片名");
    (other.at, other.seconds) = (1.23, 1.0);
    window.state_mut().document_mut().titles_mut().push(other);
    settle(&mut window);
    window.key_press(Key::Space);
    window.run_steps(2);
    let (from, to) = (window.state().spot("新的音樂", 0.3), window.state().spot("新的音樂", 1.23) + vec2(3.0, 0.0));
    window.hover_at(from);
    window.step();
    window.drag_at(from);
    window.step();
    window.hover_at(to);
    window.run_steps(3);
    assert!(!window.state().is_playing(), "拉動時先停下來");
    assert_eq!((window.state().position(), window.state().snapped()), (1.23, Some(1.23)));
    window.drop_at(to);
    window.run_steps(3);
    assert!(window.state().is_playing() && window.state().snapped().is_none(), "放開後接著播");
    advance(0.5);
    window.run_steps(2);
    assert!((window.state().position() - 1.73).abs() < 0.03);
}

#[test]
fn playing_from_the_last_frame_starts_over() {
    let folder = Folder::new("slow_frames");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    window.state_mut().document_mut().setup.fps = 10;
    settle(&mut window);
    click(&mut window, "新的音樂", 0.5);
    key(&mut window, Key::End);
    assert!((window.state().position() - 3.9).abs() < 1e-6);
    window.key_press(Key::Space);
    window.run_steps(2);
    assert!(window.state().is_playing() && window.state().position() < 0.1, "{}", window.state().position());
}

#[test]
fn every_way_to_zoom_has_the_same_limits() {
    let folder = Folder::new("zoom_limits");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    for _ in 0..30 {
        window.get_by_label("縮小時間軸").click();
        window.run_steps(2);
    }
    let (zoom, lowest) = window.state().zoom();
    assert_eq!(zoom, lowest, "縮到最小就是整條放滿");
    for _ in 0..30 {
        window.get_by_label("放大時間軸").click();
        window.run_steps(2);
    }
    assert_eq!(window.state().zoom().0, 800.0);

    // 視窗最窄、時間又很長的時候，播放列也不會蓋到縮放的按鈕。
    window.set_size(vec2(960.0, 600.0));
    window.state_mut().document_mut().items[0].shot.seconds = Some(36_000.0);
    settle(&mut window);
    key(&mut window, Key::End);
    let minus = window.get_by_label("縮小時間軸").rect();
    let split = window.get_by_label("吸附").rect();
    let start = window.get_by_label("回到開頭").rect();
    assert!(start.left() > split.right(), "{split} {start}");
    let stop = window.get_by_label("停止").rect();
    assert!(stop.right() < minus.left(), "{stop} {minus}");
    // 右側的面板也寫著 BPM，要找的是和按鈕同一排的。
    shot(&mut window, "narrow");
    let bpm = window.get_all_by_label_contains(" BPM").map(|node| node.rect());
    let row: Vec<_> = bpm.filter(|area| (area.center().y - minus.center().y).abs() < 12.0).collect();
    assert!(row.len() == 1 && row[0].right() < minus.left(), "{row:?} {minus}");
}

#[test]
fn many_tracks_can_be_scrolled() {
    let folder = Folder::new("many_tracks");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    assert!(window.query_by_label("軌道的捲軸").is_none());
    for _ in 0..12 {
        window.state_mut().document_mut().titles_mut().push(title("同時"));
    }
    settle(&mut window);
    let bar = window.get_by_label("軌道的捲軸").rect();
    let before = window.state().spot("主畫面", 1.0).y;
    drag(&mut window, bar.center_top() + vec2(0.0, 6.0), bar.center_bottom());
    assert!(window.state().spot("主畫面", 1.0).y < before - 50.0);
    shot(&mut window, "tracks");
}

#[test]
fn a_double_click_on_a_title_opens_its_settings() {
    let folder = Folder::new("title_settings");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    window.state_mut().document_mut().titles_mut().push(title("片名"));
    press(&mut window, Key::I);
    settle(&mut window);
    assert!(!window.state().settings().inspector_open);
    let place = window.state().spot("文字", 0.5);
    for _ in 0..2 {
        window.hover_at(place);
        window.drag_at(place);
        window.step();
        window.drop_at(place);
        window.step();
    }
    settle(&mut window);
    assert!(window.state().settings().inspector_open);
}

#[test]
fn exporting_waits_for_the_beats() {
    let folder = Folder::new("no_beats");
    let mut window = window(&folder);
    fill(&mut window, &folder, 0);
    window.state_mut().document_mut().songs[0].sound.pulse = None;
    let error = window.state().document().job(false).map(|_| ()).unwrap_err();
    assert!(error.contains("還在分析") && !error.contains("存檔"), "{error}");
    wait(&mut window, "重新分析", |app| app.document().bpm().is_some());
    assert!(window.state().document().job(false).is_ok());
}
