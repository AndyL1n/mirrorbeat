//! 影片素材：匯入、底片、預覽與輸出。

use super::{decode, settle, shot, wait, window, Folder};
use egui_kittest::kittest::Queryable;
use mirrorbeat::alignment::Size;
use std::{fs, path::PathBuf};

/// 前兩秒紅色、後兩秒藍色，全程有聲音。
pub(super) fn clip(folder: &Folder) -> PathBuf {
    let path = folder.0.join("片段.mp4");
    let mut command = mirrorbeat::ffmpeg::command(&mirrorbeat::ffmpeg::find().unwrap());
    command.args(["-v", "error"]);
    for source in ["color=red:s=320x180:r=30:d=2", "color=blue:s=320x180:r=30:d=2", "sine=frequency=440:duration=4"] {
        command.args(["-f", "lavfi", "-i", source]);
    }
    command.args(["-filter_complex", "[0][1]concat=n=2[v]", "-map", "[v]", "-map", "2", "-pix_fmt", "yuv420p"]).arg(&path);
    mirrorbeat::ffmpeg::capture(&mut command, &Default::default(), None).unwrap();
    path
}

#[test]
fn video_clips_are_previewed_and_exported_from_the_chosen_moment() {
    let Some(program) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("video");
    let mut window = window(&folder);
    let broken = folder.0.join("壞掉.mp4");
    fs::write(&broken, b"not a video").unwrap();
    window.state_mut().open_files(vec![clip(&folder), broken]);
    wait(&mut window, "匯入影片", |app| !app.is_busy());
    settle(&mut window);
    shot(&mut window, "video-0-broken");
    window.get_by_label("知道了").click(); // 壞掉的說明原因，好的照樣加入。
    window.run_steps(3);
    assert_eq!(window.state().document().items.len(), 1);
    let media = window.state().document().items[0].media.clone();
    assert!(media.size == Size { width: 320, height: 180 } && (media.video.as_ref().unwrap().seconds - 4.0).abs() < 0.1);
    wait(&mut window, "底片", |app| app.film(&media) == 8);

    // 從 1 秒開始用 2 秒：先紅後藍，原聲一起輸出。
    {
        let document = window.state_mut().document_mut();
        document.setup.canvas = Size { width: 160, height: 90 };
        document.setup.uniform = true;
        document.setup.fps = 30;
        let shot = &mut document.items[0].shot;
        (shot.whole, shot.seconds) = (true, Some(2.0));
        let footage = shot.footage.as_mut().unwrap();
        (footage.start, footage.mute) = (1.0, false);
    }
    settle(&mut window);
    wait(&mut window, "原聲", |app| app.is_playable());
    shot(&mut window, "video-1-clip");
    let output = folder.0.join("成品.mp4");
    window.state_mut().export_to(program, output.clone()).unwrap();
    wait(&mut window, "輸出", |app| !app.is_busy());
    let video = decode(&output, &["-f", "rawvideo", "-pix_fmt", "rgb24"]);
    let frames: Vec<&[u8]> = video.chunks(160 * 90 * 3).collect();
    assert_eq!(frames.len(), 60);
    let middle = (45 * 160 + 80) * 3;
    for (number, frame) in frames.iter().enumerate() {
        let (red, blue) = (frame[middle], frame[middle + 2]);
        assert!(if number < 30 { red > 200 && blue < 60 } else { blue > 200 && red < 60 }, "第 {number} 格：{red} {blue}");
    }
    let sound = decode(&output, &["-vn", "-f", "s16le", "-ac", "1"]);
    let loudest = sound.as_chunks::<2>().0.iter().map(|&pair| i16::from_le_bytes(pair).unsigned_abs()).max();
    assert!(loudest.unwrap() > 1000);
}
