//! 不編碼，直接檢查送進編碼器的畫格。

use mirrorbeat::{
    alignment::{Fill, Size},
    encode::Quality,
    encoders::Encoder,
    export::{frames, Clip, Job},
    fx::Effects,
    overlay::Texts,
    planner::Span,
    project::Layer,
};
use std::{path::PathBuf, sync::atomic::AtomicBool};

const CANVAS: Size = Size { width: 40, height: 60 };

fn picture(name: &str, size: (u32, u32), color: [u8; 3]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mirrorbeat_export_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    image::RgbImage::from_pixel(size.0, size.1, image::Rgb(color)).save(&path).unwrap();
    path
}

fn layer(path: PathBuf, track: u32, (at, length): (f64, f64), (x, width): (f64, f64)) -> Layer {
    Layer { path, name: String::new(), footage: None, track, at, length, x, y: 0.5, width, origin: None }
}

#[test]
fn layers_cover_the_main_picture_only_while_they_last() {
    let clip = |path| Clip { path, subject: None, date: String::new(), footage: None };
    let blue = picture("blue.png", (20, 20), [0, 0, 250]);
    let white = picture("white.png", (10, 10), [250; 3]);
    let job = Job {
        clips: vec![clip(picture("red.png", (40, 60), [250, 0, 0])), clip(picture("green.png", (40, 60), [0, 250, 0]))],
        spans: vec![Span { start: 0.0, end: 1.0 }, Span { start: 1.0, end: 2.0 }],
        layers: vec![layer(blue, 0, (0.5, 1.0), (0.5, 0.5)), layer(white, 1, (0.8, 5.0), (0.5, 0.25))],
        canvas: CANVAS,
        target: None,
        fill: Fill::Black,
        fps: 10,
        quality: Quality { encoder: Encoder::X264, crf: 18, fast: true },
        parts: Vec::new(),
        fade: (0.0, 0.0),
        effects: Effects::default(),
        beats: Vec::new(),
        texts: Texts::default(),
        notice: None,
    };
    let (red, green, blue, white) = ([0, 0, 250], [0, 250, 0], [250, 0, 0], [250; 3]);
    let mut seen = Vec::new();
    frames(None, &job, &AtomicBool::new(false), |frame| {
        // 正中央、只有大塊蓋得到的地方，以及角落。
        let at = |x: usize, y: usize| frame.as_chunks::<3>().0[y * 40 + x];
        seen.push([at(20, 30), at(12, 22), at(1, 1)]);
        Ok(())
    })
    .unwrap();
    assert_eq!(seen.len(), 20);
    for (number, shown) in seen.into_iter().enumerate() {
        let base = if number < 10 { red } else { green };
        let large = if (5..15).contains(&number) { blue } else { base };
        let expected = [if number >= 8 { white } else { large }, large, base];
        assert_eq!(shown, expected, "第 {number} 格");
    }
}
