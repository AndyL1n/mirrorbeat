//! 照片清單與時間軸上容易改錯資料的操作。

use super::{import, settle, wait, window, Folder, Window};
use mirrorbeat::project::Pulse;

/// 四張照片與 8 秒、120 BPM 的音樂；每張停 2 拍，也就是 1 秒。intro 是前面幾拍沒有拍點。
fn fill(window: &mut Window, folder: &Folder, intro: u32) {
    import(window, &folder.0);
    let document = window.state_mut().document_mut();
    document.setup.fit = false;
    let beats: Vec<f64> = (intro..=16).map(|beat| f64::from(beat) / 2.0).collect();
    document.songs[0].sound.pulse = Some(Pulse { bpm: 120.0, beats: beats.into(), covers: (0.0, 8.0) });
    settle(window);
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
