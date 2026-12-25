//! 右邊的屬性面板。

use super::{
    drag, photo, press, settle, shot,
    timeline::{drag_with, ends, fill, holds},
    video::clip,
    wait, window, Folder, Window,
};
use crate::{
    model::{Cover, Document, Song},
    settings::Settings,
    theme,
};
use eframe::egui::{vec2, Color32, Event, Key, Modifiers, Role, Shape};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::{
    alignment::{Circle, Size},
    overlay::Title,
    project::{Footage, Layer},
};

/// 切到屬性面板的分頁。視窗高一點，整頁才不必捲動。
fn page(window: &mut Window, name: &str) {
    window.set_size(vec2(1440.0, 1500.0));
    window.get_by_role_and_label(Role::Tab, name).click();
    settle(window);
}

fn footage(window: &Window, index: usize) -> Footage {
    window.state().document().items[index].shot.footage.unwrap()
}

#[test]
fn muting_a_video_keeps_its_volume() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("mute");
    let mut window = window(&folder);
    window.state_mut().open_files(vec![clip(&folder)]);
    wait(&mut window, "匯入影片", |app| !app.is_busy());
    settle(&mut window);
    assert!(footage(&window, 0).mute, "剛加入時不播放原聲");
    window.get_by_label("播放影片原本的聲音").click();
    settle(&mut window);
    window.state_mut().document_mut().items[0].shot.footage.as_mut().unwrap().volume = 0.5;
    for _ in 0..2 {
        settle(&mut window);
        window.get_by_label("播放影片原本的聲音").click();
    }
    settle(&mut window);
    assert_eq!((footage(&window, 0).volume, footage(&window, 0).mute), (0.5, false));

    // 主畫面的喇叭也一樣，而且不輸出的影片不算。
    window.get_by_label("關閉主畫面影片的原聲").click();
    settle(&mut window);
    assert_eq!((footage(&window, 0).volume, footage(&window, 0).mute), (0.5, true));
    window.get_by_label("打開主畫面影片的原聲").click();
    settle(&mut window);
    assert_eq!((footage(&window, 0).volume, footage(&window, 0).mute), (0.5, false));
    window.state_mut().document_mut().items[0].shot.skip = true;
    settle(&mut window);
    assert!(window.query_by_label("關閉主畫面影片的原聲").is_none());
}

/// 在數字欄位裡打字，按 Enter 確認。
fn enter(window: &mut Window, name: &str, text: &str) {
    window.get_by_role_and_label(Role::SpinButton, name).click();
    window.run_steps(3);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text(text.into()));
    window.run_steps(2);
    window.key_press(Key::Enter);
    settle(window);
}

/// 欄位或按鈕能不能用。
fn enabled(window: &Window, role: Role, name: &str) -> bool {
    !window.get_by_role_and_label(role, name).accesskit_node().is_disabled()
}

#[test]
fn rhythm_options_that_do_nothing_cannot_be_used() {
    let folder = Folder::new("rhythm");
    let mut window = window(&folder);
    window.state_mut().open_files((0..3).map(|index| photo(&folder.0, index)).collect());
    wait(&mut window, "照片", |app| !app.is_busy());
    page(&mut window, "音樂");

    // 沒有音樂：沒有拍點可以對，只看每張幾秒。
    assert!(!enabled(&window, Role::Button, "拍點對齊"));
    assert!(!enabled(&window, Role::SpinButton, "每張幾拍") && enabled(&window, Role::SpinButton, "每張"));
    assert!(!enabled(&window, Role::CheckBox, "最後一張撐到結尾"));
    assert!(window.query_by_label("鋪滿整首").is_none() && window.query_by_label("略過前幾拍").is_none());
}

#[test]
fn rhythm_options_follow_the_music() {
    let folder = Folder::new("rhythm_music");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    page(&mut window, "音樂");
    assert!(enabled(&window, Role::Button, "拍點對齊") && enabled(&window, Role::SpinButton, "每張幾拍"));

    // 鋪滿整首時由程式分配；有的照片指定了拍數，才需要「每張幾拍」來算比例。
    window.get_by_label("鋪滿整首").click();
    settle(&mut window);
    assert!(!enabled(&window, Role::SpinButton, "每張幾拍"));
    window.state_mut().document_mut().items[0].shot.hold = 4;
    settle(&mut window);
    assert!(enabled(&window, Role::SpinButton, "每張幾拍"));

    // 最後一段撐不到結尾時要說。
    window.get_by_label("最後一張撐到結尾").click();
    settle(&mut window);
    assert!(window.query_by_label_contains("不會撐到結尾").is_none());
    window.state_mut().document_mut().items[3].shot.seconds = Some(0.5);
    settle(&mut window);
    shot(&mut window, "inspector-rhythm");
    assert!(window.query_by_label_contains("自訂秒數，不會撐到結尾").is_some());

    // 照片不跟著這首歌，就和沒有音樂一樣。
    window.get_by_label("畫面跟著這首的節拍").click();
    settle(&mut window);
    assert!(!enabled(&window, Role::Button, "拍點對齊") && window.query_by_label("鋪滿整首").is_none());
}

#[test]
fn a_fixed_rhythm_keeps_the_seconds_that_were_typed() {
    let folder = Folder::new("rhythm_step");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.state_mut().document_mut().setup.step = 0.8;
    page(&mut window, "音樂");
    window.get_by_label("固定節奏（每張等長）").click();
    settle(&mut window);
    assert_eq!(ends(&window), [0.8, 1.6, 2.4, 3.2]);
    // 音樂比較長，不能建議把它拉長。
    assert!(window.query_by_label_contains("把音樂剪短").is_some() && window.query_by_label_contains("把音樂拉長").is_none());
    window.get_by_label("照 BPM 改成 1.000 秒").click();
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 2.0, 3.0, 4.0]);

    // 再按一次已經選好的模式，不能清掉單獨調整過的長度。
    window.state_mut().document_mut().items[1].shot.hold = 4;
    settle(&mut window);
    window.get_by_label("固定節奏（每張等長）").click();
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 3.0, 4.0, 5.0]);
}

#[test]
fn encoding_preferences_are_in_the_settings() {
    let folder = Folder::new("encoding");
    let mut window = window(&folder);
    page(&mut window, "畫面");
    assert!(window.query_by_role_and_label(Role::CheckBox, "快速輸出").is_none(), "這是電腦的設定，不是專案的");
    assert!(window.query_by_label("快速輸出：關　顯示卡編碼：關").is_some());
    window.get_by_label("到「設定」調整…").click();
    settle(&mut window);
    shot(&mut window, "inspector-settings");
    for name in ["快速輸出", "使用顯示卡編碼"] {
        window.get_by_role_and_label(Role::CheckBox, name).click();
        settle(&mut window);
    }
    window.get_by_label("完成").click();
    settle(&mut window);
    let saved = Settings::in_folder(&folder.0);
    assert!(saved.fast && saved.gpu && !window.state().is_dirty());
    assert!(window.query_by_label("快速輸出：開　顯示卡編碼：開").is_some());

    // 還沒有 FFmpeg 時根本沒有檢查過，不能說這台電腦沒有可用的。
    window.state_mut().forget_ffmpeg();
    settle(&mut window);
    shot(&mut window, "inspector-encoding");
    assert!(window.query_by_label_contains("還沒有 FFmpeg").is_some());
    assert!(window.query_by_label_contains("會用處理器").is_none());
}

#[test]
fn changing_one_length_keeps_the_others_like_the_timeline_does() {
    let folder = Folder::new("lengths");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.state_mut().document_mut().setup.fit = true;
    page(&mut window, "剪輯");
    assert_eq!(ends(&window), [2.0, 4.0, 6.0, 8.0]);
    enter(&mut window, "長度", "2");
    assert_eq!((ends(&window), holds(&window)), (vec![1.0, 3.0, 5.0, 7.0], vec![2, 4, 4, 4]));
    assert!(!window.state().document().setup.fit);
    assert!(window.query_by_label_contains("已取消「鋪滿整首」").is_some(), "要告訴使用者");

    // 勾選自訂秒數的當下，每一段都維持原本的長度。
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    settle(&mut window);
    window.get_by_label("自訂秒數").click();
    settle(&mut window);
    assert_eq!(ends(&window), [1.0, 3.0, 5.0, 7.0]);
}

#[test]
fn own_seconds_cannot_outlast_the_video() {
    let folder = Folder::new("rest");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.state_mut().document_mut().items[0].shot.footage = Some(Footage { start: 1.0, ..Footage::new(3.5) });
    page(&mut window, "剪輯");
    window.get_by_label("自訂秒數").click();
    settle(&mut window);
    enter(&mut window, "從影片的", "2");
    let shot = window.state().document().items[0].shot.clone();
    assert_eq!((shot.footage.unwrap().start, shot.seconds), (2.0, Some(1.5)), "換了起點，剩下的長度也變短");
}

#[test]
fn the_panel_follows_the_selection() {
    let folder = Folder::new("selection");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    page(&mut window, "剪輯");
    // 按住 Ctrl 加選第三張，面板說的就是剛點的這一張。
    window.state_mut().document_mut().items[2].shot.whole = true;
    let toggle = |window: &mut Window, time: f64| {
        let place = window.state().spot("主畫面", time);
        drag_with(window, Modifiers::COMMAND, place, place);
    };
    toggle(&mut window, 2.5);
    assert_eq!(window.state().chosen(), (2, vec![0, 2]));
    assert!(window.query_by_label("選取的 2 個片段").is_some() && window.query_by_label("主體定位").is_none());
    // 取消選取剛點的，就換成還選著的那一張。
    toggle(&mut window, 2.5);
    assert_eq!(window.state().chosen(), (2, vec![0]));
    assert!(window.query_by_label("主體定位").is_some() && window.query_by_label("重新偵測這個片段").is_some());
    // 全部取消就沒有東西可以調。
    toggle(&mut window, 0.5);
    assert_eq!(window.state().chosen().1, Vec::<usize>::new());
    shot(&mut window, "inspector-nothing");
    assert!(window.query_by_label_contains("還沒有選取片段").is_some() && window.query_by_label("主體定位").is_none());
}

/// 成品預覽上「此張 …%」的顏色。
fn scale_color(window: &Window) -> Color32 {
    fn find(shape: &Shape) -> Option<Color32> {
        match shape {
            Shape::Vec(shapes) => shapes.iter().find_map(find),
            Shape::Text(text) if text.galley.job.text.starts_with("此張") => Some(text.galley.job.sections[0].format.color),
            _ => None,
        }
    }
    window.output().shapes.iter().find_map(|clipped| find(&clipped.shape)).expect("成品上沒有縮放比例")
}

#[test]
fn only_a_reduced_subject_is_a_warning() {
    let folder = Folder::new("scale");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    page(&mut window, "畫面");
    let native = window.state().document().items[0].subject().unwrap().radius;
    for (scale, warned) in [(0.5, true), (1.0, false), (2.0, false)] {
        let document = window.state_mut().document_mut();
        let target = document.target_pixels();
        document.set_target_pixels(Circle { radius: native * scale, ..target });
        settle(&mut window);
        assert_eq!(scale_color(&window) == theme::WARN, warned, "成品上的顏色：{scale}");
        assert_eq!(window.query_by_label_contains("個片段被縮小").is_some(), warned, "屬性面板的提醒：{scale}");
    }
}

#[test]
fn the_native_canvas_keeps_the_shape_when_it_gets_smaller() {
    let folder = Folder::new("native");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let document = window.state_mut().document_mut();
    document.setup.canvas = Size { width: 1080, height: 1920 };
    for item in &mut document.items {
        item.shot.found.as_mut().unwrap().circle.radius = 12.0;
    }
    page(&mut window, "畫面");
    window.get_by_label("依原圖解析度").click();
    settle(&mut window);
    let document = window.state().document();
    let Size { width, height } = document.setup.canvas;
    assert_eq!((width, height), (64, 114), "短邊停在下限，長寬比不變");
    assert!(document.scales().all(|scale| scale >= 1.0));
}

#[test]
fn the_original_size_explains_why_it_is_off() {
    let folder = Folder::new("reason");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.state_mut().document_mut().items[0].shot.whole = true;
    page(&mut window, "畫面");
    assert!(!enabled(&window, Role::Button, "原始大小 100%"));
    let button = window.get_by_label("原始大小 100%").rect().center();
    window.hover_at(button);
    settle(&mut window);
    assert!(window.query_by_label_contains("不對齊主體").is_some());
}

/// 疊一個子畫面，回傳它的編號。
fn overlay(document: &mut Document, track: u32, at: f64, footage: Option<Footage>) -> u64 {
    let media = document.items[0].media.clone();
    let (path, name) = (media.path.to_path_buf(), media.name.clone());
    let cover = Cover::new(media, Layer { path, name, footage, track, at, length: 1.0, x: 0.3, y: 0.4, width: 0.3, origin: None });
    let id = cover.id;
    document.covers.push(cover);
    id
}

#[test]
fn typed_times_do_not_put_clips_on_top_of_each_other() {
    let folder = Folder::new("overlap");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let document = window.state_mut().document_mut();
    overlay(document, 0, 2.0, None);
    let id = overlay(document, 0, 0.0, None);
    settle(&mut window);
    let tab = |window: &mut Window, lane: &str| {
        let place = window.state().spot(lane, 0.5);
        drag(window, place, place);
        settle(window);
    };
    page(&mut window, "剪輯");
    tab(&mut window, "子畫面");
    let place = |window: &Window| {
        let layer = &window.state().document().cover(id).unwrap().layer;
        (layer.track, layer.at, layer.length)
    };
    enter(&mut window, "開始", "2.5");
    assert_eq!(place(&window), (1, 2.5, 1.0), "同一軌那段時間有別的子畫面，讓到上面一軌");
    press(&mut window, Key::Z);
    enter(&mut window, "長度", "2.5");
    assert_eq!(place(&window), (1, 0.0, 2.5));
    press(&mut window, Key::Z);
    enter(&mut window, "開始", "4");
    assert_eq!(place(&window), (0, 4.0, 1.0), "沒有擋到就留在原本那一軌");

    // 音樂也一樣。
    let document = window.state_mut().document_mut();
    let mut second = document.songs[0].sound.clone();
    (second.at, second.track, second.leads) = (20.0, 0, false);
    document.songs.push(Song::new(second, None));
    settle(&mut window);
    tab(&mut window, "音樂");
    enter(&mut window, "開始", "18");
    let tracks: Vec<u32> = window.state().document().songs.iter().map(|song| song.sound.track).collect();
    assert_eq!(tracks, [1, 0]);
}

#[test]
fn covers_are_centred_one_axis_at_a_time_and_start_inside_the_video() {
    let folder = Folder::new("covers");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let id = overlay(window.state_mut().document_mut(), 0, 0.0, Some(Footage::new(3.0)));
    settle(&mut window);
    page(&mut window, "剪輯");
    let place = window.state().spot("子畫面", 0.5);
    drag(&mut window, place, place);
    settle(&mut window);
    let layer = |window: &Window| window.state().document().cover(id).unwrap().layer.clone();
    window.get_by_label("置中 X").click();
    settle(&mut window);
    assert_eq!((layer(&window).x, layer(&window).y), (0.5, 0.4));
    window.get_by_label("置中 Y").click();
    settle(&mut window);
    assert_eq!((layer(&window).x, layer(&window).y), (0.5, 0.5));
    shot(&mut window, "inspector-cover");
    enter(&mut window, "從影片的", "2.5");
    let layer = layer(&window);
    assert_eq!((layer.footage.unwrap().start, layer.length), (2.5, 0.5), "只剩半秒可以放");
}

#[test]
fn a_title_is_never_too_short_to_see() {
    let folder = Folder::new("title");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    window.key_press(Key::T);
    settle(&mut window);
    window.set_size(vec2(1440.0, 1500.0));
    settle(&mut window);
    for (text, seconds) in [("0.01", 0.05), ("2", 2.0), ("0", 0.0)] {
        enter(&mut window, "顯示時間", text);
        assert_eq!(window.state().document().setup.texts.titles[0].seconds, seconds);
    }
    window.get_by_role_and_label(Role::CheckBox, "顯示這個標題").click();
    settle(&mut window);
    assert!(!window.state().document().setup.texts.titles[0].style.on);
}

#[test]
fn the_page_follows_what_is_picked_on_the_preview_and_by_key() {
    let folder = Folder::new("pages");
    let mut window = window(&folder);
    fill(&mut window, &folder);
    let texts = &mut window.state_mut().document_mut().setup.texts;
    texts.titles.push(Title { text: "標題".into(), ..Title::default() });
    let (x, y) = (texts.titles[0].style.x as f32, texts.titles[0].style.y as f32);
    settle(&mut window);
    let page = |window: &mut Window, name: &str| {
        window.get_by_role_and_label(Role::Tab, name).click();
        settle(window);
    };
    let (text, clip) = ("＋ 加入標題", "主體定位");
    page(&mut window, "剪輯");
    assert!(window.query_by_label(clip).is_some() && window.query_by_label(text).is_none());
    // 在成品上點標題，就換到有它的設定的那一頁；再點主體就換回來。
    let area = window.state().output_area();
    let place = area.min + vec2(x, y) * area.size();
    drag(&mut window, place, place);
    settle(&mut window);
    assert!(window.query_by_label(text).is_some());
    let center = window.state().output_center();
    drag(&mut window, center, center);
    settle(&mut window);
    assert!(window.query_by_label(clip).is_some());
    // 跳到下一張需檢查的照片也一樣；全選也是。
    window.state_mut().document_mut().items[2].shot.found.as_mut().unwrap().confidence = 0.0;
    page(&mut window, "文字");
    window.key_press(Key::F3);
    settle(&mut window);
    assert_eq!(window.state().chosen().0, 2);
    assert!(window.query_by_label(clip).is_some());
    page(&mut window, "音樂");
    press(&mut window, Key::A);
    settle(&mut window);
    assert!(window.query_by_label("選取的 4 個片段").is_some());
    // 正在調整整支影片的畫面時，點主體不會跳走。
    page(&mut window, "畫面");
    drag(&mut window, center, center);
    settle(&mut window);
    assert!(window.query_by_label("置中 X").is_some());
}
