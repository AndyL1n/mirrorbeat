//! 真的連上官方的發行頁與 YouTube，走一遍第一次使用的流程，確認網址、檢查碼與程式都還能用。
//!
//! 會下載約 165 MB，所以平常略過，發行前再指定影片執行，方法見 docs/building.md。
//! 所有檔案都放在暫存資料夾，結束就刪掉。

use super::{
    launch, settle, shot, wait,
    youtube::{open, press},
    Folder, Window,
};
use crate::{app::App, settings::Settings};
use egui_kittest::kittest::{NodeT, Queryable};
use mirrorbeat::tools::Toolbox;
use std::time::{Duration, Instant};

/// 等背景的工作做完，並印出花了多久。
fn finish(window: &mut Window, what: &str) {
    let started = Instant::now();
    while window.state().is_busy() {
        assert!(started.elapsed() < Duration::from_secs(1800), "等太久：{what}");
        window.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(window);
    println!("{what}：{:.1} 秒，{}", started.elapsed().as_secs_f64(), window.state().status());
}

#[test]
#[ignore = "會連上網路；影片的連結放在環境變數 MIRRORBEAT_LINK"]
fn first_use_with_the_official_sites() {
    let link = std::env::var("MIRRORBEAT_LINK").expect("請把一支影片的連結放在環境變數 MIRRORBEAT_LINK");
    let folder = Folder::new("online");
    let settings = Settings {
        toolbox: Some(Toolbox::new(folder.0.join("使用者資料/tools"))),
        gpu: true,
        ..Settings::in_folder(&folder.0)
    };
    // 當成什麼都沒有的電腦。
    let mut window = launch(Settings { search: Box::new(|_| None), ..settings }, Vec::new());
    settle(&mut window);
    press(&mut window, "一鍵安裝");
    finish(&mut window, "安裝 FFmpeg");
    wait(&mut window, "檢查編碼器", App::has_checked_encoders);

    press(&mut window, "⚙ 設定…");
    press(&mut window, "一鍵安裝 yt-dlp 和 Deno");
    finish(&mut window, "安裝 yt-dlp 和 Deno");
    press(&mut window, "更新 yt-dlp 和 Deno");
    finish(&mut window, "確認最新版");
    wait(&mut window, "檢查編碼器", App::has_checked_encoders);
    settle(&mut window);
    for text in ["✓", "顯示卡（"] {
        for node in window.query_all_by_label_contains(text) {
            println!("{}", node.accesskit_node().value().unwrap_or_default());
        }
    }
    assert_eq!(window.query_all_by_label_contains("由 MirrorBeat 安裝").count(), 3);
    shot(&mut window, "online-1-settings");
    press(&mut window, "完成");

    open(&mut window, &link);
    press(&mut window, "下載");
    finish(&mut window, "從 YouTube 匯入");
    shot(&mut window, "online-2-import");
    assert!(window.state().is_trimming(), "{}", window.state().status());
    press(&mut window, "使用這段");
    wait(&mut window, "可以播放", App::is_playable);
}
