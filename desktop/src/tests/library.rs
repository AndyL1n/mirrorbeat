//! 音樂素材庫的操作：匯入、剪片段、重複使用、試聽與刪除。

use super::{backups, drag, import, photo, press, settle, shot, tune, wait, window, Folder, Window};
use crate::app::App;
use eframe::egui::{Event, Key, Pos2, Role};
use egui_kittest::kittest::Queryable;
use mirrorbeat::project;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// 選段視窗選好一段後按下按鈕，等到做完。
fn finish_trim(window: &mut Window, range: (f64, f64), button: &str) {
    wait(window, "波形", App::is_trimming);
    window.state_mut().trim_mut().range = range;
    window.step();
    let buttons: Vec<_> = window.get_all_by_label(button).collect();
    buttons.last().unwrap().click(); // 素材庫面板也有「使用這段」，選段視窗畫在後面。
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
    assert!(!window.state().is_trimming() && window.state().document().music.is_none());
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
    finish_trim(&mut window, (2.0, 8.0), "使用這段");
    fs::remove_file(&music).unwrap();
    let tracks = library.tracks();
    let [first] = &tracks[0].clips[..] else { panic!("{:?}", tracks[0].clips) };
    assert_eq!((tracks.len(), first.name.as_str(), first.range), (1, "主歌", (2.0, 8.0)));
    assert!((first.analysis.as_ref().unwrap().bpm - 120.0).abs() < 3.0);
    let place = Some((track.id.clone(), first.id.clone()));
    let used = window.state().document().music.clone().unwrap();
    assert_eq!((used.library.clone(), used.range, &used.source), (place.clone(), (2.0, 8.0), &library.source(&track)));
    assert!(used.clip.starts_with(window.state().session()), "專案用的是自己的一份片段");
    assert_eq!(window.state().document().items.len(), 3);

    // 在素材庫裡從同一首再剪一段，只存起來，專案不變。
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    window.get_by_label("開場曲").click();
    window.run_steps(2);
    window.get_by_label("新增片段…").click();
    finish_trim(&mut window, (4.0, 10.0), "只存到素材庫");
    assert_eq!(window.state().document().music.as_ref(), Some(&used));
    let second = library.tracks()[0].clips[1].clone();
    assert_eq!((second.name.as_str(), second.range, second.analysis.is_none()), ("片段 1", (4.0, 10.0), true));
    assert_eq!(window.state().chosen_music(), Some((track.id.clone(), Some(second.id.clone()))));
    settle(&mut window);
    shot(&mut window, "library-2-panel");

    // 編輯預設覆蓋原本的片段，也不影響專案；取消勾選就另存一份，不沿用舊名字。
    window.get_by_label("主歌").click();
    window.run_steps(2);
    window.get_by_label("編輯片段…").click();
    wait(&mut window, "波形", App::is_trimming);
    let trim = window.state_mut().trim_mut();
    assert_eq!((trim.name.as_str(), trim.replace, trim.range), ("主歌", true, (2.0, 8.0)));
    shot(&mut window, "library-3-edit");
    finish_trim(&mut window, (1.0, 7.0), "只存到素材庫");
    let edited = library.tracks()[0].clip(&first.id).cloned().unwrap();
    assert_eq!((edited.name.as_str(), edited.range, edited.analysis.is_none()), ("主歌", (1.0, 7.0), true));
    assert_eq!(window.state().document().music.as_ref(), Some(&used));
    window.get_by_label("編輯片段…").click();
    wait(&mut window, "波形", App::is_trimming);
    window.get_by_label("覆蓋原本的片段").click();
    window.run_steps(2);
    assert!(window.state_mut().trim_mut().name.is_empty());
    finish_trim(&mut window, (3.0, 9.0), "只存到素材庫");
    assert_eq!(library.tracks()[0].clips.len(), 3);

    // 重複使用：記得的拍點和指定的 BPM 直接拿來用，不重新分析。
    let known = mirrorbeat::audio::Analysis { bpm: 99.0, duration: 6.0, beats: vec![0.25, 1.0, 5.5] };
    library.set_analysis(&track.id, &second.id, second.range, 66.0, &known).unwrap();
    window.state_mut().document_mut().bpm_hint = 77.0;
    settle(&mut window);
    window.get_by_label("片段 1").click();
    window.run_steps(2);
    window.get_by_label("使用這段").click();
    wait(&mut window, "使用片段", |app| !app.is_busy());
    let document = window.state().document();
    let now = document.music.as_ref().unwrap();
    assert_eq!((now.bpm, now.beats.to_vec(), document.bpm_hint), (99.0, known.beats, 66.0));
    assert_eq!(now.library, Some((track.id.clone(), second.id.clone())));
    settle(&mut window);
    shot(&mut window, "library-4-used");
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().music.as_ref(), Some(&used), "復原連同片段的標示一起還原");
    press(&mut window, Key::Y);

    // 沒分析過的片段在使用時分析，結果記回素材庫；指定 BPM 也跟著片段。
    window.get_by_label("主歌").click();
    window.run_steps(2);
    window.key_press(Key::Enter);
    window.step();
    wait(&mut window, "分析", |app| !app.is_busy());
    assert_eq!(window.state().document().bpm_hint, 0.0);
    let bpm = |clip: &str| library.tracks()[0].clip(clip).unwrap().analysis.as_ref().unwrap().bpm;
    assert!((bpm(&first.id) - 120.0).abs() < 3.0);
    window.get_by_label("BPM ÷2").click();
    window.step();
    wait(&mut window, "分析", |app| !app.is_busy());
    assert!((bpm(&first.id) - 60.0).abs() < 2.0 && library.tracks()[0].clip(&first.id).unwrap().bpm_hint > 50.0);

    // 改名與搜尋；按 Enter 確認改名不能順便換掉專案的音樂。
    let before = window.state().document().music.clone();
    window.get_by_label("片段 1").click();
    window.run_steps(2);
    window.key_press(Key::F2);
    window.run_steps(2);
    type_name(&mut window, " 副  歌 ");
    assert_eq!(library.tracks()[0].clip(&second.id).unwrap().name, "副 歌");
    window.key_press(Key::F2);
    window.run_steps(2);
    window.event(Event::Text("不要".into()));
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert_eq!(library.tracks()[0].clip(&second.id).unwrap().name, "副 歌", "按 Esc 放棄改名");
    assert!(window.state().document().music == before && !window.state().is_busy());

    // 一次加入多首：壞的逐一回報，其他照樣加入。
    let mut files: Vec<PathBuf> =
        (0..3).map(|index| tune(&folder.0, &format!("第 {index} 首"), 3, 300.0 + 90.0 * f64::from(index))).collect();
    files.insert(1, folder.0.join("壞掉.mp3"));
    fs::write(&files[1], b"not audio".repeat(50)).unwrap();
    window.state_mut().open_files(files);
    wait(&mut window, "加入多首", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "library-5-added");
    assert!(window.query_by_label_contains("壞掉.mp3").is_some());
    window.get_by_label("知道了").click();
    window.run_steps(2);
    assert_eq!(library.tracks().len(), 4);
    search(&mut window, "主歌 開場");
    shot(&mut window, "library-6-search");
    assert!(window.query_by_label("主歌").is_some() && window.query_by_label("副 歌").is_none());
    assert!(window.query_by_label("開場曲").is_some() && window.query_by_label("第 0 首").is_none());
    window.key_press(Key::Delete);
    window.run_steps(3);
    assert!(window.query_by_label("刪除音樂").is_none(), "選取的歌曲被搜尋濾掉了，不能刪除看不見的東西");
    search(&mut window, "第");
    assert!(window.query_by_label("第 2 首").is_some() && window.query_by_label("開場曲").is_none());
    search(&mut window, "");

    // 改名改到一半就切換分頁，打好的名稱要留著；收合之後改選歌曲。
    pick(&mut window, "副 歌");
    window.key_press(Key::F2);
    window.run_steps(2);
    window.event(Event::Text("最後一段".into()));
    press(&mut window, Key::M);
    wait(&mut window, "改名", |app| !app.is_busy());
    assert_eq!(library.track(&track.id).unwrap().clip(&second.id).unwrap().name, "最後一段");
    press(&mut window, Key::M);
    settle(&mut window);
    pick(&mut window, "收合 開場曲");
    assert_eq!(window.state().chosen_music(), Some((track.id.clone(), None)));
    assert!(window.query_by_label("主歌").is_none());
    window.key_press(Key::ArrowRight);
    window.run_steps(2);
    assert!(window.query_by_label("主歌").is_some());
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
    finish_trim(&mut window, (1.0, 7.0), "使用這段");
    let used = window.state().document().music.clone().unwrap();
    assert_eq!((used.library, used.source, used.range), (None, music, (1.0, 7.0)));

    let broken = folder.0.join("壞掉.mp3");
    fs::write(&broken, b"not audio".repeat(50)).unwrap();
    window.state_mut().open_files(vec![broken]);
    wait(&mut window, "失敗", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "library-14-broken");
    assert!(!window.state().is_trimming() && window.query_by_label("知道了").is_some());
    assert_eq!(window.state().document().music.as_ref().unwrap().title, "開場曲");
}

/// 選取素材庫裡的一列。
fn pick(window: &mut Window, name: &str) {
    window.get_by_label(name).click();
    window.run_steps(2);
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
    let music = |window: &Window| window.state().document().music.clone().unwrap();
    let used = music(&window);

    // 就算設定成不把素材複製到專案旁邊，素材庫裡的音樂還是要複製，存好的專案才不怕素材庫刪掉歌曲。
    window.state_mut().settings_mut().bundle = false;
    let path = folder.0.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    wait(&mut window, "存檔", |app| !app.is_busy());
    let saved = project::load(&path).unwrap().project.audio.unwrap().source.unwrap();
    assert!(!saved.starts_with(library.root()) && fs::read(&saved).unwrap() == original);
    let assets = |path: &Path| fs::read_dir(project::assets_folder(path)).unwrap().count();
    let count = assets(&path);

    // 留一步可以重做的編輯：刪除音樂不能多出一步、不能清掉重做，也不能讓專案變成沒存檔。
    window.state_mut().document_mut().setup.crf = 25;
    settle(&mut window);
    press(&mut window, Key::Z);
    assert!(window.state().document().setup.crf == 18 && !window.state().is_dirty());

    // 顯示素材庫時，刪除鍵和方向鍵動的是素材庫，不是看不見的照片。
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
    assert!(window.state().document().items.len() == 4 && music(&window) == used && !window.state().is_dirty());

    // 刪掉整首：專案改用自己搬出來的一份，復原與重做的內容也一起換。
    pick(&mut window, "節拍");
    window.key_press(Key::Delete);
    window.run_steps(3);
    shot(&mut window, "library-8-remove-song");
    window.key_press(Key::Escape);
    window.run_steps(3);
    remove(&mut window, "刪除");
    assert!(library.tracks().is_empty() && !library.root().join(&place.id).exists());
    let kept = music(&window);
    assert!(kept.source.starts_with(window.state().session()) && fs::read(&kept.source).unwrap() == original);
    assert_eq!((&kept.clip, &kept.beats, kept.range), (&used.clip, &used.beats, used.range));
    assert!(!window.state().is_dirty(), "刪除素材庫的音樂不算編輯專案");
    press(&mut window, Key::Y);
    assert!(window.state().document().setup.crf == 25 && music(&window).source == kept.source);
    press(&mut window, Key::S);
    wait(&mut window, "存檔", |app| !app.is_busy());
    let saved = project::load(&path).unwrap();
    assert!(saved.missing.is_empty() && fs::read(saved.project.audio.unwrap().source.unwrap()).unwrap() == original);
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
    assert_eq!((track.title.as_str(), track.clips.len(), clip.range), ("節拍", 1, used.range));
    let beats = &clip.analysis.as_ref().unwrap().beats; // 存檔時四捨五入到小數四位。
    assert_eq!(beats.len(), used.beats.len());
    assert!(beats.iter().zip(used.beats.iter()).all(|(kept, beat)| (kept - beat).abs() < 1e-4));
    assert_eq!(music(&window).library, Some((track.id.clone(), clip.id.clone())));
    assert!(window.query_by_label_contains("收藏").is_none() && !window.state().is_dirty());

    // 有些舊專案只留下片段，那不是完整的音樂：不提供收藏，重新選取時也不會收進素材庫。
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for key in ["source", "source_rel"] {
        assert!(data["audio"][key].is_string());
        data["audio"][key] = serde_json::Value::Null;
    }
    let old = folder.0.join("舊專案.mbproj");
    fs::write(&old, data.to_string()).unwrap();
    window.state_mut().open_files(vec![old]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    settle(&mut window);
    assert!(window.query_by_label_contains("收藏").is_none());
    window.get_by_label("重新選取片段…").click();
    wait(&mut window, "波形", App::is_trimming);
    assert!(window.query_by_label("只存到素材庫").is_none());
    window.get_by_label("取消").click();
    window.run_steps(3);
    assert_eq!(library.tracks().len(), 1);
    window.state_mut().open_files(vec![path.clone()]);
    wait(&mut window, "開啟專案", |app| !app.is_busy());
    settle(&mut window);

    // 試聽和專案的音樂不能疊在一起；空白鍵播的是最後點的那一邊。
    wait(&mut window, "可以播放", App::is_playable);
    pick(&mut window, "片段 1");
    window.key_press(Key::Space);
    wait(&mut window, "試聽", App::is_auditioning);
    shot(&mut window, "library-10-listen");
    window.set_size([1000.0, 680.0].into());
    let edge = window.get_by_label("素材庫的寬度").rect().center();
    drag(&mut window, edge, Pos2::new(60.0, edge.y));
    shot(&mut window, "library-12-narrow");
    let narrow = window.get_by_label("素材庫的寬度").rect().center();
    assert!(narrow.x < edge.x);
    drag(&mut window, narrow, edge);
    window.set_size([1280.0, 860.0].into());
    window.run_steps(3);
    let empty = Pos2::new(700.0, 836.0);
    drag(&mut window, empty, empty);
    window.key_press(Key::Space);
    window.run_steps(3);
    assert!(window.state().is_playing() && !window.state().is_auditioning());
    window.get_by_label("片段 1").click_secondary();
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

    // 雙擊就是使用這段。先停一下，才不會連同前一下算成三連擊。
    settle(&mut window);
    library.set_analysis(&track.id, &clip.id, clip.range, 0.0, &mirrorbeat::audio::Analysis {
        bpm: 90.0,
        ..clip.analysis.clone().unwrap()
    }).unwrap();
    let row = window.get_by_label("片段 1");
    row.click();
    row.click();
    window.run_steps(2);
    wait(&mut window, "使用片段", |app| !app.is_busy());
    assert_eq!(music(&window).bpm, 90.0);

    // 換過片段還沒存檔，所以有自動備份，裡面的音源指著素材庫。
    let backed_up = || {
        let opened = backups(&folder).iter().find_map(|path| project::load(path).ok());
        opened?.project.audio?.source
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
        let source = music(&window).source;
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
    press(&mut window, Key::M);
    window.key_press(Key::Delete);
    settle(&mut window);
    assert_eq!(window.state().document().items.len(), 3, "回到照片分頁，刪除鍵才是移除照片");
}
