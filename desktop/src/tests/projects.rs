//! 保護專案檔：缺素材、輸出之後再改、關閉視窗、好幾份備份與拖放檔案。

use super::{
    backed_up, close, drag, photo, press, settle, shot, song, video::clip, wait, window, window_with, Folder, Window,
};
use crate::{app::App, settings::Settings};
use eframe::egui::{pos2, DroppedFile, Key, Pos2};
use egui_kittest::kittest::Queryable;
use mirrorbeat::{alignment::Size, project};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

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
    let left = |label: &str| window.get_by_label(label).rect().left();
    assert!(left("關閉") < left("開啟資料夾"), "主要的按鈕在右邊");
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
    assert!(!close(&mut window) && !close(&mut window));
    window.run_steps(3);
    shot(&mut window, "projects-2-closing");
    let shown = |window: &Window, label: &str| window.query_by_label(label).is_some();
    assert!(shown(&window, "尚未儲存") && !shown(&window, "完成") && !shown(&window, "還沒看完的訊息"));
    window.get_by_label("取消").click();
    window.run_steps(3);
    assert!(!shown(&window, "尚未儲存") && shown(&window, "完成") && shown(&window, "還沒看完的訊息"));
}

#[test]
fn every_backup_is_asked_about() {
    let folder = Folder::new("projects_backups");
    let leave_backups = |marks: &[u32]| {
        // 同時開著的視窗各留一份。依序結束，時間才分得出先後。
        let mut windows: Vec<_> = marks.iter().map(|_| window(&folder)).collect();
        for (window, &crf) in windows.iter_mut().zip(marks) {
            window.state_mut().open_files(vec![photo(&folder.0, 0)]);
            idle(window);
            window.state_mut().document_mut().setup.crf = crf;
            window.run_steps(2);
        }
        for window in windows {
            drop(window);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    let sorted = || {
        let mut marks = backed_up(&folder);
        marks.sort_unstable();
        marks
    };
    let shown = |window: &Window, label: &str| window.query_by_label(label).is_some();
    leave_backups(&[21, 22, 23]);
    assert_eq!(sorted(), [21, 22, 23]);

    // 「稍後再說」只跳過這一份，點背景或按 Esc 也一樣，都不會刪掉。
    let mut window = window(&folder);
    settle(&mut window);
    shot(&mut window, "projects-3-backups");
    assert!(shown(&window, "1 / 3"));
    window.get_by_label("稍後再說").click();
    window.run_steps(3);
    assert!(shown(&window, "2 / 3"));
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(shown(&window, "3 / 3"));
    drag(&mut window, pos2(20.0, 450.0), pos2(20.0, 450.0));
    assert!(!shown(&window, "還原上次的內容") && sorted() == [21, 22, 23]);
    drop(window);

    // 跳過第一份，捨棄第二份，還原第三份。
    let mut window = self::window(&folder);
    settle(&mut window);
    window.get_by_label("稍後再說").click();
    window.run_steps(3);
    window.get_by_label("捨棄").click();
    window.run_steps(3);
    assert!(shown(&window, "3 / 3") && sorted() == [21, 23]);
    window.get_by_label("還原").click();
    idle(&mut window);
    assert_eq!(window.state().document().setup.crf, 21);
    drop(window);

    // 還原之後還有沒問到的，要說明它們還在。
    let mut window = self::window(&folder);
    settle(&mut window);
    assert!(shown(&window, "1 / 2"));
    window.get_by_label("還原").click();
    idle(&mut window);
    let status = window.state().status();
    assert!(status.contains("已還原自動備份") && status.contains("另外還有沒存檔的自動備份"), "{status}");
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("只用到位置".into())
    }
}

/// 從外面把檔案拖到 place 放開。
fn drop_at(window: &mut Window, place: Pos2, files: &[&Path]) {
    window.hover_at(place);
    window.step();
    for file in files {
        window.input_mut().dropped_files.push(Arc::new(Dropped(file.to_path_buf())));
    }
    window.step();
    idle(window);
}

#[test]
fn nothing_that_is_dropped_disappears_silently() {
    let folder = Folder::new("projects_drop");
    let path = stored(&folder, "作品", 2, true);
    let another = folder.0.join("另一份.mbproj");
    fs::copy(&path, &another).unwrap();
    let text = folder.0.join("筆記.txt");
    fs::write(&text, "x").unwrap();
    let fresh = photo(&folder.0, 5);
    let middle = pos2(700.0, 200.0);

    // 和專案一起拖進來的照片，開好專案就接著加入；多的專案要說明。
    let mut window = window(&folder);
    settle(&mut window);
    drop_at(&mut window, middle, &[&fresh, &path, &another, &text]);
    assert_eq!((window.state().project_path(), window.state().document().items.len()), (Some(&*path), 3));
    assert!(window.state().document().items.iter().all(|item| item.shot.whole && item.shot.found.is_none()));
    window.get_by_label("有專案沒有開啟");
    assert!(window.state().status().contains("有 1 個檔案不支援：筆記.txt"), "{}", window.state().status());

    // 對話框開著時不加入，但要說。
    let other = photo(&folder.0, 6);
    drop_at(&mut window, middle, &[&other]);
    window.get_by_label_contains("現在不能加入檔案");
    window.get_by_label("知道了").click();
    window.run_steps(3);
    assert_eq!(window.state().document().items.len(), 3);

    // 重複的照片不加，其他照樣加入，兩件事都說。
    drop_at(&mut window, middle, &[&fresh]);
    assert!(window.state().status().contains("1 個已經在主畫面"), "{}", window.state().status());
    drop_at(&mut window, middle, &[&fresh, &other, &other]);
    let status = window.state().status();
    assert!(status.contains("加入 1 張照片") && status.contains("2 個已經在主畫面"), "{status}");
    assert_eq!(window.state().document().items.len(), 4);
}

#[test]
fn music_is_found_in_folders_and_in_videos_dropped_on_the_music() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("projects_music");
    let mixed = folder.0.join("素材");
    fs::create_dir(&mixed).unwrap();
    photo(&mixed, 0);
    song(&mixed, 4);
    let movie = clip(&folder);
    let mut window = window(&folder);
    settle(&mut window);
    drop_at(&mut window, pos2(700.0, 200.0), &[&mixed]);
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(window.state().document().items.len(), 1);
    window.key_press(Key::Escape);
    window.run_steps(3);

    // 拖到音樂軌或音樂素材庫的影片只取聲音，拖到別的地方仍然是影片。
    let lane = window.state().spot("新的音樂", 1.0);
    drop_at(&mut window, lane, &[&movie]);
    wait(&mut window, "波形", App::is_trimming);
    window.key_press(Key::Escape);
    window.run_steps(3);
    press(&mut window, Key::M);
    settle(&mut window);
    drop_at(&mut window, pos2(150.0, 300.0), &[&movie]);
    wait(&mut window, "波形", App::is_trimming);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert_eq!(window.state().document().items.len(), 1);
    drop_at(&mut window, pos2(700.0, 200.0), &[&movie]);
    assert_eq!(window.state().document().items.len(), 2);
}

#[test]
fn opening_says_everything_at_once() {
    let folder = Folder::new("projects_status");
    let path = stored(&folder, "作品", 1, false);
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    data["photos"][0]["conf"] = 0.1.into();
    // 新匯入預設未對齊；明確建立舊專案已啟用且信心偏低的圓，才應提醒檢查。
    data["photos"][0]["whole"] = false.into();
    data["photos"][0]["cx"] = 380.0.into();
    data["photos"][0]["cy"] = 300.0.into();
    data["photos"][0]["r"] = 164.0.into();
    fs::write(&path, data.to_string()).unwrap();
    let mut window = window(&folder);
    window.state_mut().open_files(vec![path]);
    idle(&mut window);
    let shot = &window.state().document().items[0].shot;
    assert!(!shot.whole && shot.found.is_some_and(|found| found.confidence == 0.1));
    let status = window.state().status();
    for part in ["已開啟專案：作品.mbproj", "1 個素材不在專案旁邊", "主體需要檢查"] {
        assert!(status.contains(part), "{part}：{status}");
    }
}
