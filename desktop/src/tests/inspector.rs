//! 右邊的屬性面板。

use super::{
    photo, settle, shot,
    timeline::{ends, fill},
    video::clip,
    wait, window, Folder, Window,
};
use crate::settings::Settings;
use eframe::egui::{vec2, Role};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::project::Footage;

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
    window.get_by_label("照片跟著這首的節拍").click();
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
