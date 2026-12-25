//! 照片清單與時間軸上容易改錯資料的操作。

use super::{drag, import, press, settle, wait, window, Folder, Window};
use eframe::egui::{vec2, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use mirrorbeat::project::Pulse;
use std::sync::Arc;

fn fill(window: &mut Window, folder: &Folder, intro: u32) {
    import(window, &folder.0);
    let document = window.state_mut().document_mut();
    document.setup.fit = false;
    let beats: Vec<f64> = (intro..=16).map(|beat| f64::from(beat) / 2.0).collect();
    document.songs[0].sound.pulse = Some(Pulse { bpm: 120.0, beats: beats.into(), covers: (0.0, 8.0) });
    settle(window);
}

fn names(window: &Window) -> Vec<String> {
    window.state().document().items.iter().map(|item| item.media.name.clone()).collect()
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
    window.get_by_label("⚠ 需檢查 2 張").click();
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
    let left = |node: &egui_kittest::Node<'_>| node.rect().left();
    let open = |window: &mut Window| {
        window.get_by_label("2. 照片 1.png").click();
        window.run_steps(3);
        window.get_by_label("4. 照片 3.png").click_modifiers(Modifiers::SHIFT);
        window.run_steps(3);
        window.get_by_label("4. 照片 3.png").click_secondary();
        window.run_steps(3);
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
        // 右側的面板也有一個同名的，選單在它左邊。
        window.get_all_by_label("不輸出").min_by(|a, b| left(a).total_cmp(&left(b))).unwrap().click();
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
    assert!(window.query_by_label("需檢查的照片都看完了").is_some());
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
