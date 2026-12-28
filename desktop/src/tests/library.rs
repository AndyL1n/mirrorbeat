//! 音樂素材庫的操作：匯入、剪片段、重複使用、試聽與刪除。

use super::{backups, drag, import, photo, press, settle, shot, tune, wait, window, Folder, Window};
use crate::{app::App, model::Song};
use eframe::egui::{Event, Key, Pos2, Role};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::project::{self, Pulse};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// 主要的音樂。
fn main_song(window: &Window) -> Song {
    window.state().document().main_song().expect("還沒有音樂").clone()
}

/// 素材庫裡有沒有列出這一首或這個片段。歌名在時間軸與屬性面板也會出現，所以只看清單。
fn is_listed(window: &Window, name: &str) -> bool {
    window.query_by_role_and_label(Role::TreeItem, name).is_some()
}

/// 選取素材庫裡的一列。
fn pick(window: &mut Window, name: &str) {
    window.get_by_role_and_label(Role::TreeItem, name).click();
    window.run_steps(2);
}

/// 「更多」裡的動作，對選取的歌曲或片段有效。
fn choose(window: &mut Window, action: &str) {
    window.get_by_label("更多").click();
    window.run_steps(3);
    window.get_by_label(action).click();
}

/// 選段視窗選好一段後按下按鈕，等到做完。
fn finish_trim(window: &mut Window, range: (f64, f64), button: &str) {
    wait(window, "波形", App::is_trimming);
    window.state_mut().trim_mut().range = range;
    window.step();
    let buttons: Vec<_> = window.get_all_by_label(button).collect();
    buttons.last().unwrap().click(); // 素材庫面板也有「加到時間軸」，選段視窗畫在後面。
    wait(window, button, |app| !app.is_trimming() && !app.is_busy());
}

fn type_name(window: &mut Window, name: &str) {
    window.event(Event::Text(name.into()));
    window.key_press(Key::Enter);
    window.run_steps(2);
    wait(window, "改名", |app| !app.is_busy());
}

/// 把素材庫的搜尋欄（左上角，畫面上第一個輸入框）換成別的字。
fn search(window: &mut Window, text: &str) {
    window.run_steps(2); // 對話框關掉之後要再畫一格，底下的輸入框才接得到焦點。
    let field = window.get_all_by_role(Role::TextInput).next().unwrap();
    field.focus();
    let old = field.value().unwrap_or_default().chars().count();
    window.run_steps(2);
    window.key_press(Key::End);
    for _ in 0..old {
        window.key_press(Key::Backspace);
    }
    window.event(Event::Text(text.into()));
    window.run_steps(2);
    window.key_press(Key::Escape); // 離開輸入框，快捷鍵才有作用。
    window.run_steps(2);
}

/// 把主音樂換成選取的項目，並在確認視窗同意。
fn replace_main(window: &mut Window) {
    choose(window, "替換主音樂…");
    window.run_steps(3);
    window.get_by_label("替換").click();
    window.run_steps(3);
}

#[test]
fn keeps_and_reuses_music_in_the_library() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("library");
    let mut window = window(&folder);
    let library = window.state().library().clone();
    assert!(library.root().starts_with(&folder.0), "測試不能碰到使用者的素材庫");
    let photos: Vec<PathBuf> = (0..3).map(|index| photo(&folder.0, index)).collect();
    let music = tune(&folder.0, "開場曲", 12, 880.0);
    let original = fs::read(&music).unwrap();

    // 照片和音樂一起拖進來：先讀照片，再選取片段。取消選取也會留下整首。
    window.state_mut().open_files(photos.into_iter().chain([music.clone()]).collect());
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(window.state().document().items.len(), 3);
    window.get_by_label("取消").click();
    window.run_steps(2);
    let track = library.tracks().remove(0);
    assert!(!window.state().is_trimming() && window.state().document().songs.is_empty());
    assert_eq!((track.title.as_str(), track.clips.len()), ("開場曲", 0));
    assert_eq!(fs::read(library.source(&track)).unwrap(), original);

    // 再匯入同一首不會重複存；選好的片段和拍點也記在素材庫。
    window.state_mut().open_files(vec![music.clone()]);
    wait(&mut window, "波形", App::is_trimming);
    // 在名稱欄打字時，I、O 與空白鍵不是選段的快捷鍵。
    window.get_by_role_and_label(Role::TextInput, "片段名稱").focus();
    window.run_steps(2);
    for key in [Key::I, Key::O, Key::Space] {
        window.key_press(key);
    }
    window.event(Event::Text("主歌".into()));
    window.run_steps(2);
    let trim = window.state_mut().trim_mut();
    assert_eq!((trim.name.as_str(), trim.range), ("主歌", (0.0, 12.0)));
    assert!(window.query_by_label("■ 停止").is_none());
    shot(&mut window, "library-1-trim");
    finish_trim(&mut window, (2.0, 8.0), "加到時間軸");
    fs::remove_file(&music).unwrap();
    let tracks = library.tracks();
    let [first] = &tracks[0].clips[..] else { panic!("{:?}", tracks[0].clips) };
    assert_eq!((tracks.len(), first.name.as_str(), first.range), (1, "主歌", (2.0, 8.0)));
    assert!((tracks[0].pulse.as_ref().unwrap().bpm - 120.0).abs() < 3.0, "整首的拍點只要找一次");
    let place = Some((track.id.clone(), first.id.clone()));
    let used = main_song(&window);
    assert_eq!((&used.library, used.sound.range), (&place, (2.0, 8.0)));
    assert_eq!((&used.sound.path, used.sound.length), (&library.source(&track), Some(12.0)));
    assert_eq!(window.state().document().items.len(), 3);

    // 在素材庫裡從同一首再剪一段，只存起來，專案不變。
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    pick(&mut window, "開場曲");
    choose(&mut window, "新增片段…");
    finish_trim(&mut window, (4.0, 10.0), "只存到素材庫");
    assert_eq!(main_song(&window), used);
    let second = library.tracks()[0].clips[1].clone();
    assert_eq!((second.name.as_str(), second.range, second.analysis.is_none()), ("片段 1", (4.0, 10.0), true));
    assert_eq!(window.state().chosen_music(), Some((track.id.clone(), Some(second.id.clone()))));
    settle(&mut window);
    shot(&mut window, "library-2-panel");

    // 編輯預設覆蓋原本的片段，也不影響專案；取消勾選就另存一份，不沿用舊名字。
    pick(&mut window, "主歌");
    choose(&mut window, "編輯片段…");
    wait(&mut window, "波形", App::is_trimming);
    let trim = window.state_mut().trim_mut();
    assert_eq!((trim.name.as_str(), trim.replace, trim.range), ("主歌", true, (2.0, 8.0)));
    shot(&mut window, "library-3-edit");
    finish_trim(&mut window, (1.0, 7.0), "只存到素材庫");
    let edited = library.tracks()[0].clip(&first.id).cloned().unwrap();
    assert_eq!((edited.name.as_str(), edited.range, edited.analysis.is_none()), ("主歌", (1.0, 7.0), true));
    assert_eq!(main_song(&window), used);
    choose(&mut window, "編輯片段…");
    wait(&mut window, "波形", App::is_trimming);
    window.get_by_label("覆蓋原本的片段").click();
    window.run_steps(2);
    assert!(window.state_mut().trim_mut().name.is_empty());
    finish_trim(&mut window, (3.0, 9.0), "只存到素材庫");
    assert_eq!(library.tracks()[0].clips.len(), 3);

    // 重複使用：記得的拍點和指定的 BPM 直接拿來用，不重新分析；位置與音量不變。
    let known = Pulse { bpm: 99.0, beats: vec![4.25, 5.0, 9.5].into(), covers: (0.0, 12.0), version: mirrorbeat::beats::VERSION };
    library.set_pulse(&track.id, 66.0, &known).unwrap();
    window.state_mut().document_mut().songs[0].sound.volume = 0.5;
    settle(&mut window);
    pick(&mut window, "片段 1");
    replace_main(&mut window);
    let now = main_song(&window);
    assert_eq!((now.sound.pulse, now.sound.bpm_hint, now.sound.volume), (Some(known.clone()), 66.0, 0.5));
    assert_eq!((now.id, now.library), (used.id, Some((track.id.clone(), second.id.clone()))));
    settle(&mut window);
    shot(&mut window, "library-4-used");
    press(&mut window, Key::Z);
    press(&mut window, Key::Z);
    assert_eq!(main_song(&window), used, "復原連同片段的標示一起還原");
    press(&mut window, Key::Y);
    press(&mut window, Key::Y);

    // 用舊方法分析的拍點會自動換掉，不必自己按；指定的 BPM 留著，素材庫也一起更新，而且不算一次編輯。
    let old = Pulse { version: 1, ..known.clone() };
    library.set_pulse(&track.id, 60.0, &old).unwrap();
    replace_main(&mut window);
    let renewed = |pulse: &Option<Pulse>| pulse.as_ref().is_some_and(Pulse::is_current);
    wait(&mut window, "自動重新分析", |app| app.is_playable() && renewed(&app.document().songs[0].sound.pulse));
    let (stored, now) = (library.track(&track.id).unwrap(), main_song(&window).sound);
    assert!(renewed(&stored.pulse) && now.pulse.as_ref().unwrap().beats.len() > known.beats.len());
    assert_eq!((stored.bpm_hint, now.bpm_hint), (60.0, 60.0));
    settle(&mut window);
    press(&mut window, Key::Z);
    library.set_pulse(&track.id, 66.0, &known).unwrap();
    assert_eq!(main_song(&window).sound.pulse.as_ref(), Some(&known), "按一次復原就回到換歌之前");

    // 改了 BPM 就在背景重新分析，記在歌曲上：同一首的每個片段都用同一份拍點。
    let halve = window.get_by_label("BPM ÷2").rect().center();
    drag(&mut window, halve, halve);
    wait(&mut window, "分析", |app| app.is_playable() && app.document().bpm() != Some(known.bpm));
    let stored = library.track(&track.id).unwrap();
    let (bpm, now) = (stored.pulse.unwrap().bpm, window.state().document().bpm().unwrap());
    assert!(stored.bpm_hint == 49.5 && now < 70.0 && (bpm - now).abs() < 0.01, "{bpm} {now}");
    settle(&mut window);
    press(&mut window, Key::Z);
    assert_eq!(main_song(&window).sound.pulse.as_ref(), Some(&known), "改 BPM 可以復原");
    press(&mut window, Key::Y);

    // 沒有拍點的歌在使用時才分析，結果記回素材庫。
    let song = tune(&folder.0, "間奏", 12, 660.0);
    window.state_mut().store_music(vec![song]);
    wait(&mut window, "加入", |app| !app.is_busy());
    settle(&mut window);
    let other = library.tracks().into_iter().find(|track| track.title == "間奏").unwrap();
    assert!(other.pulse.is_none());
    pick(&mut window, "間奏");
    window.get_by_label("加到時間軸").click();
    window.step();
    wait(&mut window, "分析", |app| app.is_playable() && app.document().songs.len() == 2);
    let pulse = library.track(&other.id).unwrap().pulse.unwrap();
    let added = window.state().document().songs[1].sound.clone();
    let now = added.pulse.unwrap().bpm;
    assert!((pulse.bpm - 120.0).abs() < 3.0 && (pulse.bpm - now).abs() < 0.01, "{} {now}", pulse.bpm);
    assert_eq!((added.title.as_str(), added.bpm_hint, added.volume), ("間奏", 0.0, 1.0));
    assert_eq!((main_song(&window).sound.title.as_str(), main_song(&window).sound.volume), ("開場曲", 0.5));

    // 改名與搜尋；按 Enter 確認改名不能順便換掉專案的音樂。
    let before = main_song(&window);
    search(&mut window, "開場曲");
    pick(&mut window, "片段 1");
    window.key_press(Key::F2);
    window.run_steps(2);
    type_name(&mut window, " 副  歌 ");
    let name = || library.track(&track.id).unwrap().clip(&second.id).unwrap().name.clone();
    assert_eq!(name(), "副 歌");
    window.key_press(Key::F2);
    window.run_steps(2);
    window.event(Event::Text("不要".into()));
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert_eq!(name(), "副 歌", "按 Esc 放棄改名");
    assert!(main_song(&window) == before && !window.state().is_busy());
    search(&mut window, "");

    // 一次加入多首：壞的逐一回報，其他照樣加入。
    let mut files: Vec<PathBuf> =
        (0..3).map(|index| tune(&folder.0, &format!("第 {index} 首"), 3, 300.0 + 90.0 * f64::from(index))).collect();
    files.insert(1, folder.0.join("壞掉.mp3"));
    fs::write(&files[1], b"not audio".repeat(50)).unwrap();
    window.state_mut().store_music(files);
    wait(&mut window, "加入多首", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "library-5-added");
    assert!(window.query_by_label_contains("壞掉.mp3").is_some());
    window.get_by_label("知道了").click();
    window.run_steps(2);
    assert_eq!(library.tracks().len(), 5);
    search(&mut window, "主歌 開場");
    shot(&mut window, "library-6-search");
    assert!(is_listed(&window, "主歌") && !is_listed(&window, "副 歌"));
    assert!(is_listed(&window, "開場曲") && !is_listed(&window, "第 0 首"));
    window.key_press(Key::Delete);
    window.run_steps(3);
    assert!(window.query_by_label("刪除音樂").is_none(), "選取的歌曲被搜尋濾掉了，不能刪除看不見的東西");
    search(&mut window, "第");
    assert!(is_listed(&window, "第 2 首") && !is_listed(&window, "開場曲"));
    search(&mut window, "");

    // 改名改到一半就切換分頁，打好的名稱要留著；收合之後改選歌曲。
    pick(&mut window, "副 歌");
    window.key_press(Key::F2);
    window.run_steps(2);
    window.event(Event::Text("最後一段".into()));
    press(&mut window, Key::M);
    wait(&mut window, "改名", |app| !app.is_busy());
    assert_eq!(name(), "最後一段");
    press(&mut window, Key::M);
    settle(&mut window);
    window.get_by_label("收合 開場曲").click();
    window.run_steps(2);
    assert_eq!(window.state().chosen_music(), Some((track.id.clone(), None)));
    assert!(!is_listed(&window, "主歌"));
    window.key_press(Key::ArrowRight);
    window.run_steps(2);
    assert!(is_listed(&window, "主歌"));
}

#[test]
fn music_works_when_the_library_cannot_be_written() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("unwritable");
    let mut window = window(&folder);
    let root = window.state().library().root().to_owned();
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::write(&root, b"").unwrap(); // 同名的檔案佔住了資料夾的位置。
    let music = tune(&folder.0, "開場曲", 8, 880.0);
    window.state_mut().open_files(vec![music.clone()]);
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    shot(&mut window, "library-13-not-stored");
    window.get_by_label("知道了").click();
    window.run_steps(3);
    assert!(window.query_by_label("只存到素材庫").is_none());
    finish_trim(&mut window, (1.0, 7.0), "加到時間軸");
    let used = main_song(&window);
    assert_eq!((used.library, used.sound.path, used.sound.range), (None, music, (1.0, 7.0)));

    let broken = folder.0.join("壞掉.mp3");
    fs::write(&broken, b"not audio".repeat(50)).unwrap();
    window.state_mut().open_files(vec![broken]);
    wait(&mut window, "失敗", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "library-14-broken");
    assert!(!window.state().is_trimming() && window.query_by_label("知道了").is_some());
    assert_eq!(main_song(&window).sound.title, "開場曲");
}

/// 刪除選取的項目，並在確認視窗回答。
fn remove(window: &mut Window, answer: &str) {
    window.key_press(Key::Delete);
    window.run_steps(3);
    window.get_by_label(answer).click();
    window.run_steps(2);
    wait(window, "刪除", |app| !app.is_busy());
}

#[test]
fn deleting_library_music_never_breaks_a_project() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("remove");
    let mut window = window(&folder);
    let library = window.state().library().clone();
    import(&mut window, &folder.0);
    let original = fs::read(folder.0.join("節拍.wav")).unwrap();
    fs::remove_file(folder.0.join("節拍.wav")).unwrap();
    let used = main_song(&window);

    // 就算設定成不把素材複製到專案旁邊，素材庫裡的音樂還是要複製，存好的專案才不怕素材庫刪掉歌曲。
    window.state_mut().settings_mut().bundle = false;
    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    let source = |path: &Path| project::load(path).unwrap().project.sounds[0].path.clone();
    let saved = source(&path);
    assert!(!saved.starts_with(library.root()) && fs::read(&saved).unwrap() == original);
    let assets = |path: &Path| fs::read_dir(project::assets_folder(path)).unwrap().count();
    let count = assets(&path);

    // 留一步可以重做的編輯：刪除音樂不能多出一步、不能清掉重做，也不能讓專案變成沒存檔。
    window.state_mut().document_mut().setup.crf = 25;
    settle(&mut window);
    press(&mut window, Key::Z);
    assert!(window.state().document().setup.crf == 18 && !window.state().is_dirty());

    // 剛打開素材庫時，刪除鍵和方向鍵動的是素材庫，不是看不見的照片。
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    let place = library.tracks().remove(0);
    pick(&mut window, "片段 1");
    window.key_press(Key::ArrowUp);
    window.run_steps(2);
    assert_eq!(window.state().chosen_music(), Some((place.id.clone(), None)));
    window.key_press(Key::ArrowDown);
    window.run_steps(2);
    assert_eq!(window.state().chosen_music(), Some((place.id.clone(), Some(place.clips[0].id.clone()))));
    window.key_press(Key::Delete);
    window.run_steps(3);
    shot(&mut window, "library-7-remove-clip");
    window.key_press(Key::Escape);
    window.run_steps(3);
    remove(&mut window, "取消");
    assert_eq!(library.track(&place.id).as_ref(), Some(&place));
    remove(&mut window, "刪除");
    assert!(library.tracks()[0].clips.is_empty());
    assert!(window.state().document().items.len() == 4 && main_song(&window) == used && !window.state().is_dirty());

    // 刪掉整首：專案改用自己搬出來的一份，復原與重做的內容也一起換。
    pick(&mut window, "節拍");
    window.key_press(Key::Delete);
    window.run_steps(3);
    shot(&mut window, "library-8-remove-song");
    window.key_press(Key::Escape);
    window.run_steps(3);
    remove(&mut window, "刪除");
    assert!(library.tracks().is_empty() && !library.root().join(&place.id).exists());
    let kept = main_song(&window).sound;
    assert!(kept.path.starts_with(window.state().session()) && fs::read(&kept.path).unwrap() == original);
    assert_eq!((&kept.pulse, kept.range, kept.length), (&used.sound.pulse, used.sound.range, used.sound.length));
    assert!(!window.state().is_dirty(), "刪除素材庫的音樂不算編輯專案");
    press(&mut window, Key::Y);
    assert!(window.state().document().setup.crf == 25 && main_song(&window).sound.path == kept.path);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    let saved = project::load(&path).unwrap();
    assert!(saved.missing.is_empty() && fs::read(&saved.project.sounds[0].path).unwrap() == original);
    assert_eq!(assets(&path), count, "同一份音樂不必再複製一次");

    // 從專案檔開啟的音樂不在素材庫裡，可以收藏；拍點一起存，下次使用不必重新分析。
    press(&mut window, Key::N);
    assert!(window.state().document().is_empty() && window.query_by_label_contains("收藏").is_none());
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "library-9-keep");
    window.get_by_label("＋ 收藏目前專案的音樂").click();
    window.run_steps(2);
    wait(&mut window, "收藏", |app| !app.is_busy());
    let track = library.tracks().remove(0);
    let clip = &track.clips[0];
    assert_eq!((track.title.as_str(), track.clips.len(), clip.range), ("節拍", 1, used.sound.range));
    let [kept, known] = [&track.pulse, &used.sound.pulse].map(|pulse| pulse.as_ref().unwrap().beats.clone());
    assert_eq!(kept.len(), known.len()); // 存檔時四捨五入到小數四位。
    assert!(kept.iter().zip(known.iter()).all(|(kept, beat)| (kept - beat).abs() < 1e-4));
    assert_eq!(main_song(&window).library, Some((track.id.clone(), clip.id.clone())));
    assert!(window.query_by_label_contains("收藏").is_none() && !window.state().is_dirty());

    // 試聽和專案的音樂不能疊在一起；空白鍵播的是最後點的那一邊。
    wait(&mut window, "可以播放", App::is_playable);
    pick(&mut window, "片段 1");
    window.key_press(Key::Space);
    wait(&mut window, "試聽", App::is_auditioning);
    shot(&mut window, "library-10-listen");
    window.set_size([1000.0, 680.0].into());
    let edge = window.get_by_label("素材面板的寬度").rect().center();
    drag(&mut window, edge, Pos2::new(60.0, edge.y));
    shot(&mut window, "library-12-narrow");
    let narrow = window.get_by_label("素材面板的寬度").rect().center();
    assert!(narrow.x < edge.x);
    drag(&mut window, narrow, edge);
    window.set_size([1440.0, 900.0].into());
    window.run_steps(3);
    let empty = window.state().spot("新的音樂", 1.0);
    drag(&mut window, empty, empty);
    window.key_press(Key::Space);
    window.run_steps(3);
    assert!(window.state().is_playing() && !window.state().is_auditioning());
    window.get_by_role_and_label(Role::TreeItem, "片段 1").click_secondary();
    window.run_steps(3);
    shot(&mut window, "library-11-menu");
    assert!(window.query_by_label("開啟檔案所在資料夾").is_some());
    let listen: Vec<_> = window.get_all_by_label("▶ 試聽").collect();
    listen.last().unwrap().click(); // 選單畫在面板的按鈕後面。
    wait(&mut window, "試聽", App::is_auditioning);
    assert!(!window.state().is_playing());
    window.get_by_label("■ 停止試聽").click();
    window.run_steps(2);
    assert!(!window.state().is_auditioning());

    // 雙擊就是加到時間軸，原本的音樂不變。先停一下，才不會連同前一下算成三連擊。
    settle(&mut window);
    library.set_pulse(&track.id, 0.0, &Pulse { bpm: 90.0, ..track.pulse.clone().unwrap() }).unwrap();
    let before = main_song(&window).sound;
    let row = window.get_by_role_and_label(Role::TreeItem, "片段 1");
    row.click();
    row.click();
    window.run_steps(2);
    let [old, new] = &window.state().document().songs[..] else { panic!("雙擊要新增一段") };
    assert!(old.sound == before && new.sound.pulse.as_ref().unwrap().bpm == 90.0);
    press(&mut window, Key::Z);
    replace_main(&mut window);
    assert_eq!((window.state().document().bpm(), window.state().document().songs.len()), (Some(90.0), 1));

    // 換過片段還沒存檔，所以有自動備份，裡面的音源指著素材庫。
    let backed_up = || {
        let opened = backups(&folder).iter().find_map(|path| project::load(path).ok());
        Some(opened?.project.sounds.first()?.path.clone())
    };
    let started = Instant::now();
    wait(&mut window, "備份", |_| backed_up() == Some(library.source(&track)));

    // 片段正被別的程式開著：整首都留著，等一下可以再刪一次；專案照樣完整。
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = library.clip_file(&track.id, &clip.id, Path::new("ffmpeg"), &Default::default()).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap();
        pick(&mut window, "節拍");
        remove(&mut window, "刪除");
        shot(&mut window, "library-15-in-use");
        assert!(window.query_all_by_label_contains("正在使用中").count() > 0);
        let source = main_song(&window).sound.path;
        assert!(source.starts_with(window.state().session()) && fs::read(source).unwrap() == original);
        assert_eq!(library.track(&track.id).unwrap().clips.len(), 1);
        drop(held);
        window.get_by_label("知道了").click();
        window.run_steps(3);
    }

    // 刪掉之後，備份馬上改用搬出來的音源，當機時才不會指著已經不在的歌。
    pick(&mut window, "節拍");
    remove(&mut window, "刪除");
    let is_complete = |source: PathBuf| !source.starts_with(library.root()) && fs::read(source).unwrap() == original;
    wait(&mut window, "換成新的備份", |_| backed_up().is_some_and(is_complete));
    assert!(library.tracks().is_empty() && started.elapsed() < Duration::from_secs(40), "不能等到下一次定期備份");

    // 左側面板收起來時，Ctrl+M 會展開並顯示素材庫；這時刪除鍵不會動到看不見的照片。
    press(&mut window, Key::M);
    press(&mut window, Key::B);
    settle(&mut window);
    assert!(window.query_by_label("音樂素材庫").is_none());
    press(&mut window, Key::M);
    settle(&mut window);
    assert!(window.query_by_label("加入音樂檔…").is_some());
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!(window.state().document().items.len(), 4);
    assert_eq!(window.state().document().songs.len(), 1, "素材庫是空的，刪除鍵也不能漏到時間軸");
    press(&mut window, Key::M);
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!(window.state().document().items.len(), 3, "回到照片分頁，刪除鍵才是移除照片");
}

#[test]
fn a_reopened_project_knows_its_music_in_the_library() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("known");
    let mut window = window(&folder);
    let library = window.state().library().clone();
    import(&mut window, &folder.0);
    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    press(&mut window, Key::N);
    window.state_mut().open_files(vec![path]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    settle(&mut window);
    assert!(!main_song(&window).sound.path.starts_with(library.root()), "專案用的是自己的一份");
    assert!(window.query_by_label_contains("收藏").is_none(), "已經在素材庫裡，不必再收藏");
    assert!(!window.state().is_dirty());

    // 重新選取時也認得原本的片段，可以選擇覆蓋；預設另存，取了名字也不會改到原本的。
    window.get_by_role_and_label(Role::Tab, "音樂").click();
    window.run_steps(2);
    window.get_by_label("重新選取片段…").click();
    wait(&mut window, "波形", App::is_trimming);
    assert!(window.query_by_label("覆蓋原本的片段").is_some() && !window.state().trim().replace);
    window.state_mut().trim_mut().name = "全曲".into();
    let range = window.state().trim().range;
    finish_trim(&mut window, range, "只存到素材庫");
    let [track] = &library.tracks()[..] else { panic!("同一首歌存了兩份") };
    let names: Vec<_> = track.clips.iter().map(|clip| clip.name.as_str()).collect();
    assert_eq!(names, ["片段 1", "全曲"]);

    // 從素材庫刪掉之後才需要收藏。
    pick(&mut window, "節拍");
    remove(&mut window, "刪除");
    settle(&mut window);
    assert!(window.query_by_label_contains("收藏").is_some());
}

/// 等音樂放上時間軸，而且都分析好了。
fn ready(window: &mut Window, songs: usize) {
    wait(window, "可以播放", |app| !app.is_busy() && app.is_playable() && app.document().songs.len() == songs);
}

#[test]
fn imported_music_never_replaces_what_is_there() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("import_adds");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    let sound = &mut window.state_mut().document_mut().songs[0].sound;
    (sound.volume, sound.fade_on, sound.fade) = (0.5, true, (1.0, 2.0));
    let place = window.state().spot("主畫面", 2.5);
    drag(&mut window, place, place);
    let before = main_song(&window);
    let at = window.state().position();
    assert!(at > 2.0);

    // 匯入另一首：從播放位置新增一段，不沿用原本那首的音量與淡化。
    window.state_mut().open_files(vec![tune(&folder.0, "第二首", 12, 660.0)]);
    finish_trim(&mut window, (1.0, 11.5), "加到時間軸");
    ready(&mut window, 2);
    assert_eq!(main_song(&window), before);
    let added = window.state().document().songs[1].clone();
    assert_eq!((added.sound.title.as_str(), added.sound.range), ("第二首", (1.0, 11.5)));
    assert_eq!((added.sound.volume, added.sound.fading()), (1.0, (0.0, 0.0)));
    assert!((added.sound.at - at).abs() < 0.05 && added.sound.track == 1, "{:?}", added.sound);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().songs, std::slice::from_ref(&before));

    // 按鈕、雙擊與 Enter 都是新增。
    press(&mut window, Key::M);
    settle(&mut window);
    pick(&mut window, "第二首");
    window.key_press(Key::ArrowDown);
    window.run_steps(2);
    window.key_press(Key::Enter);
    window.run_steps(3);
    assert_eq!((window.state().document().songs.len(), main_song(&window)), (2, before.clone()));
    press(&mut window, Key::Z);

    // 替換要先確認：取消就什麼都不變，同意才換掉內容，位置與音量留著。
    choose(&mut window, "替換主音樂…");
    window.run_steps(3);
    shot(&mut window, "library-16-replace");
    let [cancel, agree] = ["取消", "替換"].map(|label| window.get_by_label(label).rect());
    assert!(cancel.right() < agree.left(), "取消在左，主要的動作在右");
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(window.query_by_label("替換").is_none() && window.state().document().songs == [before.clone()]);
    replace_main(&mut window);
    ready(&mut window, 1);
    let now = main_song(&window);
    assert_eq!((now.id, now.sound.title.as_str(), now.sound.volume, now.sound.fading()), (before.id, "第二首", 0.5, (1.0, 2.0)));

    // 重新選取片段只換指定的那一段。
    window.get_by_role_and_label(Role::Tab, "音樂").click();
    window.run_steps(2);
    window.get_by_label("重新選取片段…").click();
    wait(&mut window, "波形", App::is_trimming);
    window.get_by_label("重新選取片段");
    finish_trim(&mut window, (2.0, 9.0), "換成這段");
    let again = main_song(&window);
    assert_eq!((window.state().document().songs.len(), again.id, again.sound.range), (1, before.id, (2.0, 9.0)));

    // 沒有主音樂就沒有東西可以替換；第一首從頭開始，不管播放頭在哪裡。
    window.state_mut().document_mut().songs.clear();
    settle(&mut window);
    let place = window.state().spot("主畫面", 1.5);
    drag(&mut window, place, place);
    pick(&mut window, "第二首");
    window.get_by_label("更多").click();
    window.run_steps(3);
    assert!(window.get_by_label("替換主音樂…").accesskit_node().is_disabled());
    window.key_press(Key::Escape);
    window.run_steps(3);
    window.get_by_label("加到時間軸").click();
    ready(&mut window, 1);
    assert_eq!(main_song(&window).sound.at, 0.0);
}

#[test]
fn several_songs_are_added_one_after_the_other() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    for writable in [true, false] {
        let folder = Folder::new("import_many");
        let mut window = window(&folder);
        let root = window.state().library().root().to_owned();
        if !writable {
            fs::create_dir_all(root.parent().unwrap()).unwrap();
            fs::write(&root, b"").unwrap(); // 同名的檔案佔住了資料夾的位置。
        }
        let mut files = vec![tune(&folder.0, "第一首", 11, 880.0), tune(&folder.0, "第二首", 12, 660.0)];
        files.insert(1, folder.0.join("壞掉.mp3"));
        fs::write(&files[1], b"not audio".repeat(50)).unwrap();
        window.state_mut().open_files(files.clone());
        ready(&mut window, 2);
        settle(&mut window);
        shot(&mut window, "library-17-many");
        assert!(window.query_by_label_contains("壞掉.mp3").is_some());
        window.get_by_label("知道了").click();
        window.run_steps(3);
        let [first, second] = &window.state().document().songs[..] else { panic!("兩首都要放上去") };
        assert_eq!((first.sound.title.as_str(), first.sound.at), ("第一首", 0.0));
        assert_eq!((second.sound.title.as_str(), second.sound.at, second.sound.track), ("第二首", first.sound.end(), 0));
        assert!((second.sound.at - 11.0).abs() < 0.05);
        assert_eq!(first.sound.path.starts_with(&root), writable);
        press(&mut window, Key::Z);
        assert!(window.state().document().songs.is_empty(), "一起匯入的算一步");
    }
}

/// 沒有 FFmpeg 的電腦：分析過的音樂照樣能放上時間軸，等著安裝的檔案不能弄丟。
#[test]
fn the_library_works_as_far_as_possible_without_ffmpeg() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("library_no_ffmpeg");
    let library = {
        let mut window = window(&folder);
        import(&mut window, &folder.0);
        window.state_mut().document_mut().songs.clear();
        window.state().library().clone()
    };
    for path in backups(&folder) {
        fs::remove_file(path).unwrap();
    }
    let mut settings = crate::settings::Settings::in_folder(&folder.0);
    settings.search = Box::new(|_| None);
    let mut window = super::launch(settings, Vec::new());
    window.state_mut().skip_setup();
    settle(&mut window);
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    let question = |window: &Window| window.query_by_label("先安裝 FFmpeg 就可以開始").is_some();
    pick(&mut window, "片段 1");
    window.get_by_label("加到時間軸").click();
    window.run_steps(3);
    assert!(!question(&window) && window.state().document().bpm().is_some());
    replace_main(&mut window);
    assert!(!question(&window) && window.state().document().songs.len() == 1);

    // 「加入音樂檔…」選好的檔案，裝好之後接著存進素材庫，不放上時間軸。
    window.state_mut().store_music(vec![tune(&folder.0, "等一下", 4, 550.0)]);
    window.run_steps(3);
    assert!(question(&window));
    window.state_mut().use_tool(mirrorbeat::tools::Tool::Ffmpeg, program);
    wait(&mut window, "加入", |app| !app.is_busy() && app.library().tracks().len() == 2);
    assert!(library.tracks().iter().any(|track| track.title == "等一下"));
    assert_eq!(window.state().document().songs.len(), 1);
}
