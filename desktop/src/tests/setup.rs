//! 一鍵安裝的操作流程。發行頁換成本機的伺服器，程式換成假的，不連網路，也不管這台電腦裝了什麼。

use super::{
    drag, import, launch, photo, settle, shot, song,
    support::{
        compiled,
        server::{zip, Reply, Server},
        FakeYtDlp,
    },
    wait,
    youtube::{open, press, LINK},
    Folder, Window,
};
use crate::{app::App, settings::Settings};
use eframe::egui::{accesskit::Role, pos2, vec2, Key};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::tools::{Tool, Toolbox};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const QUESTION: &str = "先安裝 FFmpeg 就可以開始";

/// yt-dlp 太舊、跟不上 YouTube 時的樣子。
const REFUSED: [&str; 2] = ["error ERROR: [youtube] abcdefghijk: Requested format is not available", "exit 1"];
const MUSIC: [&str; 3] = [r#"info {"title": "節拍"}"#, "progress 1 2", "copy beat.wav"];

/// 一台測試用的電腦，以及它看得到的發行頁。
struct Bench {
    folder: Folder,
    server: Server,
    /// 真的 FFmpeg。
    ffmpeg: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Option<Self> {
        let Some(ffmpeg) = mirrorbeat::ffmpeg::find() else {
            eprintln!("略過：找不到 FFmpeg");
            return None;
        };
        Some(Self { folder: Folder::new(name), server: Server::start(), ffmpeg })
    }

    fn toolbox(&self) -> Toolbox {
        let sources = ["/ffmpeg.zip", "/yt-dlp.zip", "/deno.zip"].map(|path| self.server.source(path));
        Toolbox::with_sources(self.folder.0.join("使用者資料/tools"), sources)
    }

    /// 安裝好的程式會在的位置。
    fn ours(&self, tool: Tool) -> PathBuf {
        self.toolbox().folder().join(tool.name()).join(format!("{}.exe", tool.name()))
    }

    /// 電腦上原有的只有 found 這些。
    fn settings(&self, found: &[(Tool, &Path)]) -> Settings {
        let found: Vec<_> = found.iter().map(|&(tool, path)| (tool, path.to_owned())).collect();
        Settings {
            toolbox: Some(self.toolbox()),
            search: Box::new(move |wanted| Some(found.iter().find(|(tool, _)| *tool == wanted)?.1.clone())),
            ..Settings::in_folder(&self.folder.0)
        }
    }

    /// 發行的 FFmpeg 會交給真的那一個執行，裝好之後真的能用。
    fn publish_ffmpeg(&self) {
        let about = format!("prints ffmpeg version 9.1-full_build\nforward {}", self.ffmpeg.display());
        let program = fs::read(compiled()).unwrap();
        let files: [(&str, &[u8]); 3] =
            [("build/bin/ffmpeg.exe", &program), ("build/README.txt", about.as_bytes()), ("build/LICENSE", b"GPL")];
        self.server.publish("/ffmpeg.zip", zip(&files));
    }

    fn deno(version: &str) -> Vec<u8> {
        let about = format!("prints deno {version} (stable, release, x86_64-pc-windows-msvc)");
        zip(&[("deno.exe", &fs::read(compiled()).unwrap()), ("README.txt", about.as_bytes())])
    }

    /// 發行的 yt-dlp 會照 plan 做事，要「下載」的音樂也在裡面。
    fn publish_yt_dlp(&self, version: &str, plan: &[&str]) {
        let (about, plan) = (format!("prints {version}"), plan.join("\n"));
        let program = fs::read(compiled()).unwrap();
        let music = fs::read(song(&self.folder.0, 8)).unwrap();
        let files: [(&str, &[u8]); 4] = [
            ("yt-dlp.exe", &program),
            ("README.txt", about.as_bytes()),
            ("plan.txt", plan.as_bytes()),
            ("beat.wav", &music),
        ];
        self.server.publish("/yt-dlp.zip", zip(&files));
    }
}

fn is_shown(window: &Window, text: &str) -> bool {
    window.query_all_by_label_contains(text).count() > 0
}

/// 等到畫面上出現這段文字。
fn find(window: &mut Window, text: &str) {
    let started = Instant::now();
    while !is_shown(window, text) {
        assert!(started.elapsed() < Duration::from_secs(60), "等不到：{text}");
        settle(window);
    }
    settle(window);
}

/// 平常的大小和最小的視窗各存一張。
fn shots(window: &mut Window, name: &str) {
    if std::env::var_os("MIRRORBEAT_SHOTS").is_none() {
        return;
    }
    shot(window, name);
    window.set_size(vec2(860.0, 560.0));
    settle(window);
    shot(window, &format!("{name}-small"));
    window.set_size(vec2(1280.0, 860.0));
    settle(window);
}

fn idle(window: &mut Window) {
    wait(window, "做完", |app| !app.is_busy());
    settle(window);
}

#[test]
fn one_click_installs_ffmpeg_and_the_import_goes_on() {
    let Some(bench) = Bench::new("setup") else {
        return;
    };
    bench.publish_ffmpeg();
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    window.get_by_label(QUESTION);
    shots(&mut window, "setup-1-start");
    press(&mut window, "稍後");
    assert!(!is_shown(&window, QUESTION));

    // 不需要 FFmpeg 的事照樣能做。輪到音樂時再詢問一次，裝好就接著匯入。
    let folder = &bench.folder.0;
    window.state_mut().open_files(vec![photo(folder, 0), song(folder, 8)]);
    idle(&mut window);
    assert_eq!(window.state().document().items.len(), 1);
    window.get_by_label(QUESTION);
    assert!(bench.server.asked().is_empty(), "按下安裝之前不能連線");
    press(&mut window, "一鍵安裝");
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(window.state().tool(Tool::Ffmpeg), Some(&*bench.ours(Tool::Ffmpeg)));
    press(&mut window, "加到時間軸");
    wait(&mut window, "可以播放", App::is_playable);
    drop(window);

    // 重新開啟程式就直接使用，不再詢問。
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    press(&mut window, "捨棄");
    assert!(!is_shown(&window, QUESTION));
    assert_eq!(window.state().tool(Tool::Ffmpeg), Some(&*bench.ours(Tool::Ffmpeg)));
}

#[test]
fn a_failed_installation_is_explained_and_can_be_repeated() {
    let Some(bench) = Bench::new("setup_failed") else {
        return;
    };
    bench.publish_ffmpeg();
    bench.server.set("/ffmpeg.zip", [Reply::Stuck(vec![0; 5 << 20], 2 << 20)]);
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);

    // 取消就回到原本的詢問。
    press(&mut window, "一鍵安裝");
    find(&mut window, " / 5.0 MB");
    shots(&mut window, "setup-2-downloading");
    press(&mut window, "取消");
    idle(&mut window);
    window.get_by_label(QUESTION);

    bench.server.set("/ffmpeg.zip", [Reply::Status(404)]);
    press(&mut window, "一鍵安裝");
    idle(&mut window);
    window.get_by_label("沒有裝好 FFmpeg");
    window.get_by_label("下載網站現在不提供這個檔案，請過一會兒再試。（HTTP 404）");
    window.get_by_label("指定位置…");
    shots(&mut window, "setup-3-failed");
    bench.publish_ffmpeg();
    press(&mut window, "再試一次");
    idle(&mut window);
    assert!(!is_shown(&window, "沒有裝好 FFmpeg") && !is_shown(&window, QUESTION));
    assert_eq!(window.state().tool(Tool::Ffmpeg), Some(&*bench.ours(Tool::Ffmpeg)));

    // 關閉之後兩個詢問都不再出現，直到又要用的時候。
    fs::remove_dir_all(bench.toolbox().folder()).unwrap();
    bench.server.set("/ffmpeg.zip", [Reply::Status(404)]);
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    press(&mut window, "一鍵安裝");
    idle(&mut window);
    press(&mut window, "關閉");
    assert!(!is_shown(&window, "指定位置…") && !is_shown(&window, QUESTION));
    window.state_mut().open_files(vec![song(&bench.folder.0, 8)]);
    settle(&mut window);
    window.get_by_label(QUESTION);

    // 已經有的話就用自己的，剛才的音樂也接著匯入。
    window.state_mut().use_tool(Tool::Ffmpeg, bench.ffmpeg.with_file_name("ffplay.exe"));
    window.run_steps(5);
    window.get_by_label("要選的是 ffmpeg.exe，剛才選的是 ffplay.exe。");
    press(&mut window, "知道了");
    window.get_by_label(QUESTION);
    window.state_mut().use_tool(Tool::Ffmpeg, bench.ffmpeg.clone());
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(Settings::in_folder(&bench.folder.0).ffmpeg.as_ref(), Some(&bench.ffmpeg));
}

#[test]
fn an_open_project_gets_its_sound_and_encoder_check_after_the_installation() {
    let Some(bench) = Bench::new("setup_project") else {
        return;
    };
    let folder = &bench.folder.0;
    let mut window = launch(bench.settings(&[(Tool::Ffmpeg, &bench.ffmpeg)]), Vec::new());
    import(&mut window, folder);
    let path = folder.join("作品.mbproj");
    window.state_mut().save_to(path.clone());
    idle(&mut window);
    drop(window);

    bench.publish_ffmpeg();
    let mut settings = bench.settings(&[]);
    settings.gpu = true;
    let mut window = launch(settings, vec![path]);
    wait(&mut window, "開啟專案", |app| !app.is_busy() && !app.document().songs.is_empty());
    settle(&mut window);
    assert!(!window.state().is_playable() && !window.state().has_checked_encoders());
    press(&mut window, "一鍵安裝");
    wait(&mut window, "可以播放", App::is_playable);
    wait(&mut window, "檢查編碼器", App::has_checked_encoders);
    assert!(!window.state().is_dirty());
}

#[test]
fn settings_install_update_and_choose_the_components() {
    let Some(bench) = Bench::new("setup_settings") else {
        return;
    };
    // 正要按下去的按鈕不能因為狀態改變而移動。
    let places = |window: &Window| {
        ["指定 FFmpeg 的位置…", "指定 yt-dlp 的位置…", "重新檢查"].map(|label| window.get_by_label(label).rect())
    };
    let mut window = launch(bench.settings(&[(Tool::Ffmpeg, &bench.ffmpeg)]), Vec::new());
    settle(&mut window);
    press(&mut window, "設定");
    wait(&mut window, "檢查編碼器", App::has_checked_encoders);
    settle(&mut window);
    window.get_by_label_contains("✓ FFmpeg　電腦上原有的：");
    window.get_by_label("✗ yt-dlp　還沒有安裝，下載約 23 MB");
    window.get_by_label("✗ Deno　還沒有安裝，下載約 42 MB");
    shots(&mut window, "setup-4-settings");
    let before = places(&window);

    // 進度要蓋在設定視窗上面。取消時，已經裝好的留著。
    bench.publish_yt_dlp("2026.01.02", &MUSIC);
    bench.server.publish("/deno.zip", Bench::deno("2.9.10"));
    bench.server.set("/deno.zip", [Reply::Stuck(vec![0; 5 << 20], 2 << 20)]);
    press(&mut window, "一鍵安裝 yt-dlp 和 Deno");
    find(&mut window, " / 5.0 MB");
    shots(&mut window, "setup-5-over-settings");
    press(&mut window, "取消");
    idle(&mut window);
    window.get_by_label_contains("✓ yt-dlp 2026.01.02　");
    window.get_by_label_contains("✗ Deno　");
    assert_eq!(places(&window), before);

    bench.server.publish("/deno.zip", Bench::deno("2.9.10"));
    press(&mut window, "一鍵安裝 Deno"); // 裝好的 yt-dlp 不必再來一次。
    idle(&mut window);
    window.get_by_label_contains("✓ Deno 2.9.10　");
    press(&mut window, "更新 yt-dlp 和 Deno");
    idle(&mut window);
    assert_eq!(window.query_all_by_label_contains("由 MirrorBeat 安裝，不需要更新").count(), 2);
    shots(&mut window, "setup-6-installed");
    bench.publish_yt_dlp("2026.03.04", &MUSIC);
    press(&mut window, "更新 yt-dlp 和 Deno");
    idle(&mut window);
    window.get_by_label_contains("✓ yt-dlp 2026.03.04　");
    assert_eq!(places(&window), before);

    // 自己指定的優先，隨時可以改回來。
    let chosen = FakeYtDlp::new(&bench.folder.0.join("自己的")).program;
    window.state_mut().use_tool(Tool::YtDlp, chosen.clone());
    window.run_steps(5);
    window.get_by_label_contains("✓ yt-dlp　自己指定的：");
    let saved = || Settings::in_folder(&bench.folder.0).yt_dlp;
    assert!(window.state().tool(Tool::YtDlp) == Some(&*chosen) && saved().as_ref() == Some(&chosen));
    shot(&mut window, "setup-7-chosen");
    assert_eq!(places(&window), before);
    window.get_by_label("更新 Deno"); // 自己指定的不會被換掉。
    // 指定的檔案不見了就改用裝好的，說明原因；已經是自動了，不必再「改回自動」。
    let away = chosen.with_extension("bak");
    fs::rename(&chosen, &away).unwrap();
    press(&mut window, "完成");
    press(&mut window, "設定");
    settle(&mut window);
    window.get_by_label_contains("yt-dlp（自己指定的檔案不見了） 2026.03.04　");
    assert!(window.query_by_label("yt-dlp 改回自動").is_none());
    fs::rename(&away, &chosen).unwrap();
    press(&mut window, "完成");
    press(&mut window, "設定");
    settle(&mut window);
    press(&mut window, "yt-dlp 改回自動");
    assert!(window.state().tool(Tool::YtDlp) == Some(&*bench.ours(Tool::YtDlp)) && saved().is_none());

    // 裝了我們的就改用我們的，並且用它重新檢查編碼器。
    bench.publish_ffmpeg();
    press(&mut window, "另外安裝 FFmpeg");
    idle(&mut window);
    window.get_by_label_contains("✓ FFmpeg 9.1　");
    wait(&mut window, "重新檢查", App::has_checked_encoders);
    settle(&mut window);
    assert_eq!(window.state().tool(Tool::Ffmpeg), Some(&*bench.ours(Tool::Ffmpeg)));
    assert_eq!(places(&window), before);
}

#[test]
fn youtube_installs_what_is_missing_and_downloads() {
    let Some(bench) = Bench::new("setup_youtube") else {
        return;
    };
    bench.publish_ffmpeg();
    bench.publish_yt_dlp("2026.01.02", &MUSIC);
    bench.server.publish("/deno.zip", Bench::deno("2.9.10"));
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    press(&mut window, "稍後");
    open(&mut window, LINK);
    settle(&mut window);
    assert!(is_shown(&window, "約 165 MB") && window.query_by_label("下載").is_none());
    shots(&mut window, "setup-8-youtube");
    // 在網址後面按 Enter 不算同意安裝，只會移到按鈕上。
    window.get_by_role_and_label(Role::TextInput, "貼上影片的連結").focus();
    window.run_steps(2);
    window.key_press(Key::Enter);
    window.run_steps(5);
    assert!(!window.state().is_busy() && bench.server.asked().is_empty());
    assert!(window.get_by_label("安裝並下載").accesskit_node().is_focused());
    press(&mut window, "安裝並下載");
    wait(&mut window, "波形", App::is_trimming);
    settle(&mut window);
    shot(&mut window, "setup-9-downloaded");

    // 下載時用的就是剛裝好的這三個。
    let fake = FakeYtDlp::at(&bench.toolbox().folder().join("yt-dlp"));
    assert_eq!(fake.calls().len(), 1);
    let call = fake.calls().remove(0);
    let used = |argument: String| call.lines().any(|line| line == argument);
    assert!(used(format!("deno:{}", bench.ours(Tool::Deno).display())), "{call}");
    assert!(used(bench.ours(Tool::Ffmpeg).display().to_string()), "{call}");
    press(&mut window, "加到時間軸");
    wait(&mut window, "可以播放", |app| !app.is_busy() && app.is_playable());

    open(&mut window, "https://youtu.be/ABCDEFGHIJK");
    assert!(!is_shown(&window, "授權") && window.query_by_label("下載").is_some());
    settle(&mut window);
    shot(&mut window, "setup-10-youtube-again");
}

#[test]
fn an_old_yt_dlp_is_updated_and_tried_once_more() {
    let Some(bench) = Bench::new("setup_update") else {
        return;
    };
    bench.publish_yt_dlp("2026.01.02", &REFUSED);
    let found: [(Tool, &Path); 2] = [(Tool::Ffmpeg, &bench.ffmpeg), (Tool::Deno, compiled())];
    let mut window = launch(bench.settings(&found), Vec::new());
    settle(&mut window);
    let calls = || FakeYtDlp::at(&bench.toolbox().folder().join("yt-dlp")).calls().len();

    // 沒有新版就說明，不必一直重試。
    open(&mut window, LINK);
    press(&mut window, "安裝並下載");
    idle(&mut window);
    assert!(is_shown(&window, "yt-dlp 已經是最新版") && calls() == 1);
    press(&mut window, "知道了");

    bench.publish_yt_dlp("2026.03.04", &MUSIC);
    bench.server.asked();
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!((calls(), bench.server.asked()), (1, vec!["/yt-dlp.zip.sums".into(), "/yt-dlp.zip".into()]));
    press(&mut window, "取消");

    // 更新不了的話，要說原本是為什麼失敗。
    bench.publish_yt_dlp("2026.05.06", &REFUSED);
    press(&mut window, "設定");
    press(&mut window, "另外安裝 yt-dlp 和 Deno");
    idle(&mut window);
    window.get_by_label("沒有裝好 Deno"); // 沒有發行 Deno；先裝好的 yt-dlp 還是換成新的了。
    press(&mut window, "關閉");
    press(&mut window, "完成");
    bench.server.set("/yt-dlp.zip.sums", [Reply::Status(404)]);
    open(&mut window, "https://youtu.be/ABCDEFGHIJK");
    press(&mut window, "下載");
    idle(&mut window);
    assert!(is_shown(&window, "跟不上 YouTube 的改變"));
    assert!(is_shown(&window, "想更新 yt-dlp 再試一次，但是沒有成功：下載網站現在不提供"));
}

#[test]
fn an_old_copy_on_the_computer_gives_way_only_when_asked() {
    let Some(bench) = Bench::new("setup_outdated") else {
        return;
    };
    let old = FakeYtDlp::new(&bench.folder.0.join("原有的"));
    old.plan("plan", &REFUSED);
    let found: [(Tool, &Path); 2] = [(Tool::Ffmpeg, &bench.ffmpeg), (Tool::Deno, compiled())];
    let mut settings = bench.settings(&found);
    settings.yt_dlp = Some(old.program.clone());
    settings.save().unwrap();
    let mut window = launch(settings, Vec::new());
    settle(&mut window);
    for _ in 0..2 {
        open(&mut window, LINK);
        press(&mut window, "下載");
        idle(&mut window);
        window.get_by_label("改用最新的 yt-dlp 再試一次？");
        window.get_by_label_contains("現在用的是你自己指定的 yt-dlp。");
        assert!(bench.server.asked().is_empty());
        shots(&mut window, "setup-11-outdated");
        press(&mut window, "關閉");
        assert!(!window.state().is_busy());
    }

    open(&mut window, LINK);
    press(&mut window, "下載");
    idle(&mut window);
    press(&mut window, "安裝最新版並再試一次");
    idle(&mut window);
    window.get_by_label("沒有裝好 yt-dlp"); // 還沒有發行。
    bench.publish_yt_dlp("2026.03.04", &MUSIC);
    bench.server.publish("/deno.zip", Bench::deno("2.9.10"));
    press(&mut window, "再試一次");
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(old.calls().len(), 3);
    assert_eq!(fs::read(&old.program).unwrap(), fs::read(compiled()).unwrap(), "原有的不能更動");
    for tool in [Tool::YtDlp, Tool::Deno] {
        assert_eq!(window.state().tool(tool), Some(&*bench.ours(tool)));
    }
    assert!(Settings::in_folder(&bench.folder.0).yt_dlp.is_none(), "之後也用新的");
}

/// 放在「電腦上」這個位置的程式；檔案出現之後才找得到。
fn settings_with(bench: &Bench, places: Vec<(Tool, PathBuf)>) -> Settings {
    let search = move |wanted| Some(places.iter().find(|(tool, path)| *tool == wanted && path.is_file())?.1.clone());
    Settings { search: Box::new(search), ..bench.settings(&[]) }
}

#[test]
fn a_program_put_in_place_by_hand_is_found_when_trying_again() {
    let Some(bench) = Bench::new("setup_by_hand") else {
        return;
    };
    let fake = FakeYtDlp::new(&bench.folder.0.join("原有的"));
    song(&bench.folder.0.join("原有的"), 8);
    fake.plan("plan", &[r#"info {"title": "節拍"}"#, "copy 節拍.wav"]);
    let deno = bench.folder.0.join("deno.exe");
    let places = vec![(Tool::Ffmpeg, bench.ffmpeg.clone()), (Tool::YtDlp, fake.program.clone()), (Tool::Deno, deno.clone())];
    let mut window = launch(settings_with(&bench, places), Vec::new());
    settle(&mut window);

    // 從設定安裝：放好之後再試一次，不必再下載。
    press(&mut window, "設定");
    press(&mut window, "一鍵安裝 Deno");
    idle(&mut window);
    window.get_by_label("沒有裝好 Deno");
    fs::copy(compiled(), &deno).unwrap();
    bench.server.asked();
    press(&mut window, "再試一次");
    idle(&mut window);
    assert!(window.query_by_label("沒有裝好 Deno").is_none() && bench.server.asked().is_empty());
    assert_eq!(window.state().tool(Tool::Deno), Some(&*deno));
    press(&mut window, "完成");

    // 從 YouTube 下載：接著下載剛才的那一首。
    fs::remove_file(&deno).unwrap();
    open(&mut window, LINK);
    press(&mut window, "安裝並下載");
    idle(&mut window);
    window.get_by_label("沒有裝好 Deno");
    fs::copy(compiled(), &deno).unwrap();
    bench.server.asked();
    press(&mut window, "再試一次");
    wait(&mut window, "波形", App::is_trimming);
    assert!(bench.server.asked().is_empty() && fake.calls().len() == 1);
}

#[test]
fn choosing_the_missing_program_continues_the_download() {
    let Some(bench) = Bench::new("setup_continue") else {
        return;
    };
    let own = FakeYtDlp::new(&bench.folder.0.join("自己的"));
    song(&bench.folder.0.join("自己的"), 8);
    own.plan("plan", &[r#"info {"title": "節拍"}"#, "copy 節拍.wav"]);
    let mut window = launch(bench.settings(&[(Tool::Ffmpeg, &bench.ffmpeg), (Tool::Deno, compiled())]), Vec::new());
    settle(&mut window);
    open(&mut window, LINK);
    press(&mut window, "安裝並下載");
    idle(&mut window);
    window.get_by_label("沒有裝好 yt-dlp");
    window.state_mut().use_tool(Tool::YtDlp, own.program.clone());
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!(own.calls().len(), 1);
}

#[test]
fn installing_never_replaces_a_chosen_program() {
    let Some(bench) = Bench::new("setup_own") else {
        return;
    };
    let mut settings = bench.settings(&[(Tool::Deno, compiled())]);
    settings.ffmpeg = Some(bench.ffmpeg.clone());
    let mut window = launch(settings, Vec::new());
    settle(&mut window);
    press(&mut window, "設定");
    wait(&mut window, "檢查編碼器", App::has_checked_encoders);
    settle(&mut window);
    shots(&mut window, "setup-12-own");
    window.get_by_label_contains("✓ FFmpeg　自己指定的：");
    assert!(window.get_by_label("另外安裝 FFmpeg").accesskit_node().is_disabled());
    press(&mut window, "FFmpeg 改回自動");
    settle(&mut window);
    assert!(!window.get_by_label("一鍵安裝 FFmpeg").accesskit_node().is_disabled());
    // 大小與授權不必把滑鼠移上去才看得到。
    assert!(is_shown(&window, "由 MirrorBeat 安裝時下載約 100 MB") && is_shown(&window, "（GPL-3.0 授權）"));
}

#[test]
fn setup_dialogs_close_like_the_others() {
    let Some(bench) = Bench::new("setup_dialogs") else {
        return;
    };
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    let outside = pos2(20.0, 450.0);
    // 主要的按鈕在最右邊。
    let left = |window: &Window, label: &str| window.get_by_label(label).rect().left();
    assert!(left(&window, "稍後") < left(&window, "一鍵安裝"));
    drag(&mut window, outside, outside);
    assert!(!is_shown(&window, QUESTION));

    for close in [Key::Escape, Key::Enter] {
        window.state_mut().open_files(vec![song(&bench.folder.0, 8)]);
        settle(&mut window);
        press(&mut window, "一鍵安裝");
        idle(&mut window);
        assert!(left(&window, "關閉") < left(&window, "再試一次"));
        // 上面還有訊息時，Esc 只關掉訊息。
        window.state_mut().tell("上面的訊息");
        window.run_steps(3);
        window.key_press(Key::Escape);
        window.run_steps(3);
        // 狀態列也有這句話，所以只比對對話框的標題。
        let failed = |window: &Window| window.query_by_label("沒有裝好 FFmpeg").is_some();
        assert!(failed(&window) && !is_shown(&window, "上面的訊息"));
        if close == Key::Escape {
            window.key_press(Key::Escape);
            window.run_steps(3);
        } else {
            drag(&mut window, outside, outside);
        }
        assert!(!failed(&window) && !is_shown(&window, QUESTION), "{close:?}");
    }
}

#[test]
fn downloaded_music_only_needs_ffmpeg() {
    let Some(bench) = Bench::new("setup_cached") else {
        return;
    };
    let fake = FakeYtDlp::new(&bench.folder.0.join("原有的"));
    song(&bench.folder.0.join("原有的"), 8);
    fake.plan("plan", &[r#"info {"title": "節拍"}"#, "copy 節拍.wav"]);
    let found: [(Tool, &Path); 3] =
        [(Tool::Ffmpeg, &bench.ffmpeg), (Tool::YtDlp, &fake.program), (Tool::Deno, compiled())];
    let mut window = launch(bench.settings(&found), Vec::new());
    settle(&mut window);
    open(&mut window, LINK);
    press(&mut window, "下載");
    wait(&mut window, "波形", App::is_trimming);
    press(&mut window, "取消");
    drop(window);

    // 之後三個程式都不見了。下載過的不需要 yt-dlp 與 Deno，裝好 FFmpeg 就接著使用。
    bench.publish_ffmpeg();
    let mut window = launch(bench.settings(&[]), Vec::new());
    settle(&mut window);
    press(&mut window, "稍後");
    open(&mut window, LINK);
    settle(&mut window);
    shots(&mut window, "setup-13-cached");
    assert!(is_shown(&window, "約 100 MB") && window.query_by_label("安裝並下載").is_none());
    press(&mut window, "安裝並使用");
    wait(&mut window, "波形", App::is_trimming);
    assert_eq!((window.state().tool(Tool::Ffmpeg), fake.calls().len()), (Some(&*bench.ours(Tool::Ffmpeg)), 1));
    assert!(!is_shown(&window, QUESTION));
}
