//! 右邊的屬性面板。

use super::{import, settle, video::clip, wait, window, Folder, Window};
use eframe::egui::Role;
use egui_kittest::kittest::Queryable;
use mirrorbeat::project::Footage;

/// 切到屬性面板的分頁。
fn page(window: &mut Window, name: &str) {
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
