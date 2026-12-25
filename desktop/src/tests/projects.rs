//! 保護專案檔：缺素材、輸出之後再改、關閉視窗、好幾份備份與拖放檔案。

use super::{close, photo, settle, shot, wait, window, window_with, Folder, Window};
use crate::settings::Settings;
use egui_kittest::kittest::Queryable;
use mirrorbeat::{alignment::Size, project};
use std::{fs, path::PathBuf};

fn idle(window: &mut Window) {
    wait(window, "做完", |app| !app.is_busy());
    settle(window);
}

/// 有 count 張照片、已經存好的專案。
fn stored(folder: &Folder, name: &str, count: u32, bundle: bool) -> PathBuf {
    let mut window = window(folder);
    window.state_mut().settings_mut().bundle = bundle;
    window.state_mut().open_files((0..count).map(|index| photo(&folder.0, index)).collect());
    idle(&mut window);
    let path = folder.0.join(format!("{name}.mbproj"));
    window.state_mut().save_to(path.clone());
    idle(&mut window);
    path
}

#[test]
fn a_project_with_missing_files_is_not_saved_over_the_original() {
    let folder = Folder::new("projects_missing");
    let path = stored(&folder, "作品", 2, false);
    let before = fs::read(&path).unwrap();
    fs::rename(folder.0.join("照片 1.png"), folder.0.join("搬走了.png")).unwrap();

    let mut window = window_with(&folder, vec![path.clone()]);
    idle(&mut window);
    shot(&mut window, "projects-1-missing");
    window.get_by_label("有素材找不到");
    window.get_by_label_contains("存檔時會另存成新的檔案");
    window.get_by_label("知道了").click();
    window.run_steps(3);
    assert_eq!(window.state().document().items.len(), 1);
    assert!(window.state().project_path().is_none(), "再存一次就會永遠少掉一張");
    assert!(window.state().is_dirty(), "內容和專案檔不一樣，離開之前要問");
    window.get_by_label("作品（缺素材）.mbproj*");
    drop(window);
    assert_eq!(fs::read(&path).unwrap(), before);

    // 從備份還原的也一樣，舊的備份留著，說明也看得到。
    let mut window = self::window(&folder);
    settle(&mut window);
    fs::rename(folder.0.join("照片 0.png"), folder.0.join("也搬走了.png")).unwrap();
    window.get_by_label("還原").click();
    idle(&mut window);
    assert!(window.state().project_path().is_none());
    let status = window.state().status();
    assert!(status.contains("已還原自動備份") && status.contains("原本的自動備份先留著"), "{status}");
    drop(window);

    // 放回去之後就和原本一樣。
    fs::rename(folder.0.join("搬走了.png"), folder.0.join("照片 1.png")).unwrap();
    fs::rename(folder.0.join("也搬走了.png"), folder.0.join("照片 0.png")).unwrap();
    let mut window = window_with(&folder, vec![path.clone()]);
    idle(&mut window);
    assert_eq!((window.state().project_path(), window.state().document().items.len()), (Some(&*path), 2));
    assert!(!window.state().is_dirty() && project::load(&path).unwrap().missing.is_empty());
    let status = window.state().status();
    assert!(status.contains("另外還有沒存檔的自動備份"), "{status}");
}

#[test]
fn work_changed_after_an_export_is_asked_about() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("projects_exported");
    let mut window = window(&folder);
    window.state_mut().open_files(vec![photo(&folder.0, 0)]);
    idle(&mut window);
    window.state_mut().document_mut().setup.canvas = Size { width: 180, height: 320 };
    window.state_mut().export_to(program, folder.0.join("成品.mp4")).unwrap();
    idle(&mut window);
    window.get_by_label("關閉").click();
    window.state_mut().document_mut().setup.crf = 27;
    settle(&mut window);
    let beside = folder.0.join("成品.mbproj");
    assert!(!close(&mut window) && window.state().is_asking());
    assert!(!beside.exists(), "還沒問過，不能在影片旁邊建立專案");
    window.run_steps(2);
    window.get_by_label("取消").click();
    window.run_steps(2);

    // 改回輸出時的樣子就直接存在影片旁邊。
    window.state_mut().document_mut().setup.crf = 18;
    settle(&mut window);
    assert!(!close(&mut window) && !window.state().is_asking());
    idle(&mut window);
    assert_eq!(project::load(&beside).unwrap().project.setup.crf, 18);
}

#[test]
fn closing_the_window_keeps_settings_and_asks_one_thing_at_a_time() {
    let folder = Folder::new("projects_closing");
    let mut window = window(&folder);
    settle(&mut window);
    window.get_by_label("設定").click();
    window.run_steps(3);
    window.state_mut().settings_mut().bundle = false;
    assert!(close(&mut window), "沒有東西要存就直接關閉");
    drop(window);
    assert!(!Settings::in_folder(&folder.0).bundle, "設定開著的時候關閉，改過的也要留著");

    let mut window = self::window(&folder);
    window.state_mut().open_files(vec![photo(&folder.0, 0)]);
    idle(&mut window);
    window.get_by_label("設定").click();
    window.run_steps(3);
    window.state_mut().tell("還沒看完的訊息");
    window.run_steps(3);
    assert!(!close(&mut window));
    window.run_steps(3);
    shot(&mut window, "projects-2-closing");
    let shown = |window: &Window, label: &str| window.query_by_label(label).is_some();
    assert!(shown(&window, "尚未儲存") && !shown(&window, "完成") && !shown(&window, "還沒看完的訊息"));
    window.get_by_label("取消").click();
    window.run_steps(3);
    assert!(!shown(&window, "尚未儲存") && shown(&window, "完成") && shown(&window, "還沒看完的訊息"));
}

#[test]
fn opening_says_everything_at_once() {
    let folder = Folder::new("projects_status");
    let path = stored(&folder, "作品", 1, false);
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data["photos"][0]["conf"] = 0.1.into();
    fs::write(&path, data.to_string()).unwrap();
    let mut window = window(&folder);
    window.state_mut().open_files(vec![path]);
    idle(&mut window);
    let status = window.state().status();
    for part in ["已開啟專案：作品.mbproj", "1 個素材不在專案旁邊", "主體需要檢查"] {
        assert!(status.contains(part), "{part}：{status}");
    }
}
