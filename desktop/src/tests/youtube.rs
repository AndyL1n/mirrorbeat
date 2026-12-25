//! 從 YouTube 匯入的操作流程，用假的 yt-dlp，不連網路。

#[path = "../../../tests/support/mod.rs"]
mod support;

use super::{launch, settle, shot, song, wait, window, Folder, Window};
use crate::{app::App, settings::Settings};
use eframe::egui::{accesskit::Role, Event, ViewportCommand, ViewportId};
use egui_kittest::kittest::{NodeT, Queryable};
use std::fs;
use support::FakeYtDlp;

const LINK: &str = "https://youtu.be/abcdefghijk?si=x";

/// 打開視窗；剪貼簿的內容會在下一個畫面送到。
fn open(window: &mut Window, clipboard: &str) {
    window.get_by_role_and_label(Role::Tab, "音樂").click();
    window.run_steps(2);
    window.get_by_label("從 YouTube…").click();
    window.step();
    assert!(window.output().viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::RequestPaste));
    window.event(Event::Paste(clipboard.into()));
    window.run_steps(5);
}

fn link(window: &Window) -> String {
    window.get_by_role_and_label(Role::TextInput, "貼上影片的連結").accesskit_node().value().unwrap_or_default()
}

fn press(window: &mut Window, label: &str) {
    window.get_by_label(label).click();
    window.run_steps(5); // 內容換了，視窗要幾個畫面才會重新置中。
}

#[test]
fn imports_music_from_youtube() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("youtube");
    let installed = folder.0.join("程式");
    let fake = FakeYtDlp::new(&installed);
    song(&installed, 8);
    let mut window = window(&folder);
    settle(&mut window);

    // 沒有安裝時說明怎麼裝；裝好後不必重開。
    window.state_mut().use_yt_dlp(None);
    open(&mut window, LINK);
    window.get_by_label("winget install yt-dlp.yt-dlp");
    press(&mut window, "再找一次");
    window.get_by_label("還是找不到 yt-dlp。");
    settle(&mut window);
    shot(&mut window, "youtube-1-install");
    window.state_mut().use_yt_dlp(Some(fake.program.clone()));
    press(&mut window, "再找一次");
    assert_eq!(link(&window), LINK);
    press(&mut window, "取消");

    // 剪貼簿的其他內容和這裡無關，不能顯示出來。
    open(&mut window, "https://example.com/watch?v=abcdefghijk");
    assert_eq!(link(&window), "");
    window.event(Event::Text("https://www.youtube.com/@channel".into()));
    window.run_steps(2);
    window.get_by_label_contains("單一影片");
    assert!(window.get_by_label("下載").accesskit_node().is_disabled());
    settle(&mut window);
    shot(&mut window, "youtube-2-refused");
    press(&mut window, "取消");
    open(&mut window, LINK);
    settle(&mut window);
    shot(&mut window, "youtube-3-link");

    // 卡住的下載可以取消。
    fake.plan("plan", &["progress 2500000 8100000", "wait"]);
    press(&mut window, "下載");
    wait(&mut window, "下載進度", |_| fake.calls().len() == 1);
    settle(&mut window);
    window.get_by_label_contains("2.4 / 7.7 MB");
    shot(&mut window, "youtube-4-downloading");
    press(&mut window, "取消");
    wait(&mut window, "取消", |app| !app.is_busy());
    assert!(window.state().status().contains("已取消"), "{}", window.state().status());

    fake.plan("plan", &["error ERROR: [youtube] abcdefghijk: Private video. Sign in to watch", "exit 1"]);
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "失敗", |app| !app.is_busy());
    window.get_by_label_contains("yt-dlp 的訊息：ERROR: [youtube] abcdefghijk: Private video");
    settle(&mut window);
    shot(&mut window, "youtube-5-failed");
    press(&mut window, "知道了");

    fake.plan("plan", &[r#"info {"title": "合成的\n節拍"}"#, "progress 1 2", "copy 節拍.wav"]);
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    shot(&mut window, "youtube-6-trim");
    press(&mut window, "使用這段");
    wait(&mut window, "拍點", |app| !app.is_busy() && app.document().bpm().is_some());
    let music = window.state().document().songs[0].clone();
    assert_eq!(music.sound.title, "合成的 節拍");
    let bpm = window.state().document().bpm().unwrap();
    assert!((bpm - 120.0).abs() < 3.0, "{bpm}");

    // 整首連同影片代號存進素材庫，下載用的資料夾不留著。
    let library = window.state().library().clone();
    let track = library.find_youtube("abcdefghijk").unwrap();
    assert_eq!((track.title.as_str(), track.youtube.as_str(), track.clips.len()), ("合成的 節拍", "abcdefghijk", 1));
    assert_eq!(fs::read(library.source(&track)).unwrap(), fs::read(installed.join("節拍.wav")).unwrap());
    assert_eq!((music.sound.path, music.library.unwrap().0), (library.source(&track), track.id.clone()));
    let mut session = fs::read_dir(window.state().session()).unwrap().map(|entry| entry.unwrap().path());
    assert!(!session.any(|path| path.is_dir()));

    // 同一支影片再貼一次，連結寫法不同也不重新下載；重新開啟程式也一樣。
    let calls = fake.calls().len();
    open(&mut window, "https://www.youtube.com/watch?v=abcdefghijk&t=30");
    press(&mut window, "下載");
    wait(&mut window, "再選一次", App::is_trimming);
    assert_eq!(fake.calls().len(), calls);
    press(&mut window, "取消");
    drop(window);
    let mut window = self::window(&folder);
    settle(&mut window);
    press(&mut window, "捨棄"); // 剛才的作品沒有存檔，會先詢問要不要還原。
    window.state_mut().use_yt_dlp(Some(fake.program.clone()));
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "再選一次", App::is_trimming);
    assert_eq!(fake.calls().len(), calls);
    press(&mut window, "取消");

    // 從素材庫刪掉之後，就再下載一次。
    library.remove(&track.id).unwrap();
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "重新下載", App::is_trimming);
    assert_eq!(fake.calls().len(), calls + 1);
    assert!(library.find_youtube("abcdefghijk").unwrap().clips.is_empty(), "取消選段也會留下整首");
    press(&mut window, "取消");

    press(&mut window, "設定");
    settle(&mut window);
    window.get_by_label_contains("音樂素材庫：1 首、0 個片段，共 ");
    window.get_by_label("指定 yt-dlp 位置…");
    shot(&mut window, "youtube-7-settings");
    press(&mut window, "完成");
    assert_eq!(Settings::in_folder(&folder.0).yt_dlp, Some(fake.program));
}

/// 沒有素材庫，或素材庫寫不進去時，下載好的音樂還是要能用。
#[test]
fn youtube_music_works_without_a_library() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    for name in ["youtube-missing", "youtube-unwritable"] {
        let folder = Folder::new(name);
        let installed = folder.0.join("程式");
        let fake = FakeYtDlp::new(&installed);
        song(&installed, 8);
        fake.plan("plan", &[r#"info {"title": "節拍"}"#, "copy 節拍.wav"]);
        let mut settings = Settings::in_folder(&folder.0);
        let unwritable = name == "youtube-unwritable";
        if unwritable {
            let root = settings.folder.as_ref().unwrap();
            fs::create_dir_all(root).unwrap();
            fs::write(root.join("music"), b"").unwrap(); // 同名的檔案佔住了資料夾的位置。
        } else {
            settings.folder = None;
        }
        let mut window = launch(settings, Vec::new());
        settle(&mut window);
        window.state_mut().use_yt_dlp(Some(fake.program.clone()));
        open(&mut window, LINK);
        press(&mut window, "下載");
        wait(&mut window, "波形", App::is_trimming);
        settle(&mut window);
        shot(&mut window, name);
        if unwritable {
            window.get_by_label("沒有存進素材庫");
            press(&mut window, "知道了");
        }
        assert!(window.query_by_label("只存到素材庫").is_none());
        press(&mut window, "使用這段");
        wait(&mut window, "拍點", |app| !app.is_busy() && app.document().bpm().is_some());
        let music = window.state().document().songs[0].clone();
        assert!(music.library.is_none() && music.sound.path.starts_with(window.state().session()));
        assert_eq!(fs::read(&music.sound.path).unwrap(), fs::read(installed.join("節拍.wav")).unwrap());
        open(&mut window, LINK);
        press(&mut window, "下載");
        wait(&mut window, "再選一次", App::is_trimming);
        assert_eq!(fake.calls().len(), 1, "這次執行下載過，不必再下載");
    }
}
