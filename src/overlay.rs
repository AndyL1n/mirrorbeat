//! 疊加文字：標題與拍攝日期。
//!
//! 大小以畫面短邊的百分比、位置以畫面比例儲存，換解析度時構圖不變。
//! 編輯預覽、即時預覽和輸出都用同一份排版，看到的就是輸出的樣子。

use crate::{
    alignment::Size,
    text::{self, Shaped},
};
use chrono::{Datelike, NaiveDateTime, Timelike};
use std::sync::{Arc, Mutex};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Pixmap, Stroke, Transform};

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub on: bool,
    /// 字型名稱；空字串是系統的介面字型。
    pub font: String,
    pub size: f64,
    pub color: [u8; 3],
    pub bold: bool,
    pub x: f64,
    pub y: f64,
}

impl Style {
    fn new(on: bool, size: f64, y: f64) -> Self {
        Self {
            on,
            font: String::new(),
            size,
            color: [255; 3],
            bold: true,
            x: 0.5,
            y,
        }
    }
}

/// 文字軌上的一段標題。
#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    pub style: Style,
    pub text: String,
    /// 從影片的第幾秒開始顯示。
    pub at: f64,
    /// 顯示的秒數；0 是一直到影片結束。
    pub seconds: f64,
}

impl Default for Title {
    fn default() -> Self {
        Self {
            style: Style::new(true, 8.0, 0.16),
            text: String::new(),
            at: 0.0,
            seconds: 3.0,
        }
    }
}

impl Title {
    pub fn end(&self) -> f64 {
        if self.seconds > 0.0 { self.at + self.seconds } else { f64::INFINITY }
    }

    fn shows_at(&self, time: f64) -> bool {
        self.style.on && !self.text.trim().is_empty() && (self.at..self.end()).contains(&time)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Texts {
    pub titles: Vec<Title>,
    pub date: Style,
    pub date_format: String,
}

impl Default for Texts {
    fn default() -> Self {
        Self {
            titles: Vec::new(),
            date: Style::new(false, 4.0, 0.93),
            date_format: "yyyy.MM.dd".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 第幾段標題。
    Title(usize),
    Date,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub text: String,
    pub style: Style,
}

impl Texts {
    /// 時間 time 要畫的文字，後面的疊在上面。
    pub fn visible(&self, date: &str, time: f64) -> Vec<Item> {
        let titles = self.titles.iter().enumerate().filter(|(_, title)| title.shows_at(time));
        let mut items: Vec<Item> = titles
            .map(|(index, title)| Item {
                kind: Kind::Title(index),
                text: title.text.trim().into(),
                style: title.style.clone(),
            })
            .collect();
        if self.date.on && !date.is_empty() {
            items.push(Item {
                kind: Kind::Date,
                text: date.into(),
                style: self.date.clone(),
            });
        }
        items
    }
}

/// 把 yyyy、yy、MM、dd、HH、mm、ss 換成時間，其他文字原樣保留。
/// 一整串都是代碼、前後不接其他英文字母才算數，所以 summer 裡的 mm 不會被換掉。
pub fn format_time(template: &str, time: NaiveDateTime) -> String {
    let mut output = String::new();
    let mut rest = template;
    while let Some(letter) = rest.chars().next() {
        if !letter.is_ascii_alphabetic() {
            output.push(letter);
            rest = &rest[letter.len_utf8()..];
            continue;
        }
        let end = rest.find(|letter: char| !letter.is_ascii_alphabetic()).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        output += &expand(word, time).unwrap_or_else(|| word.into());
        rest = after;
    }
    output
}

fn expand(mut word: &str, time: NaiveDateTime) -> Option<String> {
    let mut output = String::new();
    while !word.is_empty() {
        let (token, value) = [
            ("yyyy", format!("{:04}", time.year())),
            ("yy", format!("{:02}", time.year().rem_euclid(100))),
            ("MM", format!("{:02}", time.month())),
            ("dd", format!("{:02}", time.day())),
            ("HH", format!("{:02}", time.hour())),
            ("mm", format!("{:02}", time.minute())),
            ("ss", format!("{:02}", time.second())),
        ]
        .into_iter()
        .find(|(token, _)| word.starts_with(token))?;
        output += &value;
        word = &word[token.len()..];
    }
    Some(output)
}

fn pixels(style: &Style, canvas: Size) -> f32 {
    (f64::from(canvas.width.min(canvas.height)) * style.size / 100.0)
        .round_ties_even()
        .max(4.0) as f32
}

fn shape(item: &Item, canvas: Size) -> (Arc<Shaped>, f32) {
    let size = pixels(&item.style, canvas);
    (text::shape(&item.text, &item.style.font, item.style.bold, size), size)
}

/// 文字方塊（畫面像素）：左、上、寬、高。
pub fn bounds(item: &Item, canvas: Size) -> [f64; 4] {
    let (shaped, _) = shape(item, canvas);
    let (width, height) = (f64::from(shaped.width), f64::from(shaped.height));
    [
        item.style.x * f64::from(canvas.width) - width / 2.0,
        item.style.y * f64::from(canvas.height) - height / 2.0,
        width,
        height,
    ]
}

/// 畫好的文字，只存有內容的那一塊。
#[derive(Debug, PartialEq)]
pub struct Layer {
    x: usize,
    y: usize,
    width: usize,
    /// 預乘 alpha 的 RGBA。
    pixels: Vec<u8>,
}

/// 以輸出尺寸 canvas 排版，再等比畫到 frame 大小，預覽和成品的字寬才會相同。
pub fn render(items: &[Item], canvas: Size, frame: Size) -> Option<Layer> {
    let scale = frame.width as f32 / canvas.width as f32;
    let mut shapes = Vec::new();
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for item in items {
        let (shaped, size) = shape(item, canvas);
        let place = Transform::from_translate(
            (item.style.x * f64::from(canvas.width)) as f32,
            (item.style.y * f64::from(canvas.height)) as f32,
        )
        .post_scale(scale, scale);
        let Some(path) = shaped.path.clone().and_then(|path| path.transform(place)) else {
            continue;
        };
        let stroke = (size * 0.11).max(1.0) * scale;
        let area = path.bounds();
        left = left.min(area.left() - stroke);
        top = top.min(area.top() - stroke);
        right = right.max(area.right() + stroke);
        bottom = bottom.max(area.bottom() + stroke);
        shapes.push((path, stroke, item.style.color));
    }
    let (left, top) = (left.floor().max(0.0), top.floor().max(0.0));
    let right = right.ceil().min(frame.width as f32);
    let bottom = bottom.ceil().min(frame.height as f32);
    if shapes.is_empty() || right <= left || bottom <= top {
        return None;
    }
    let mut pixmap = Pixmap::new((right - left) as u32, (bottom - top) as u32)?;
    let shift = Transform::from_translate(-left, -top);
    for (path, stroke, [red, green, blue]) in &shapes {
        let mut paint = Paint::default();
        // 描邊與字的亮度相反，亮暗背景都看得清楚。
        let brightest = f32::from(*red.max(green).max(blue));
        let darkest = f32::from(*red.min(green).min(blue));
        if (brightest + darkest) / 510.0 > 0.35 {
            paint.set_color_rgba8(0, 0, 0, 150);
        } else {
            paint.set_color_rgba8(255, 255, 255, 170);
        }
        let outline = Stroke {
            width: *stroke,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(path, &paint, &outline, shift, None);
        paint.set_color_rgba8(*red, *green, *blue, 255);
        pixmap.fill_path(path, &paint, FillRule::Winding, shift, None);
    }
    Some(Layer {
        x: left as usize,
        y: top as usize,
        width: pixmap.width() as usize,
        pixels: pixmap.take(),
    })
}

impl Layer {
    /// 左上角、寬高，以及預乘 alpha 的 RGBA，給自己會疊圖的介面用。
    pub fn picture(&self) -> ([usize; 2], [usize; 2], &[u8]) {
        ([self.x, self.y], [self.width, self.pixels.len() / 4 / self.width], &self.pixels)
    }

    /// 疊到同樣大小的 BGR24 畫格上。
    pub fn blend(&self, frame: &mut [u8], size: Size) {
        let stride = size.width as usize * 3;
        for (row, line) in self.pixels.chunks_exact(self.width * 4).enumerate() {
            let start = (self.y + row) * stride + self.x * 3;
            let target = &mut frame[start..start + self.width * 3];
            for (pixel, &[red, green, blue, alpha]) in
                target.as_chunks_mut::<3>().0.iter_mut().zip(line.as_chunks::<4>().0)
            {
                if alpha == 0 {
                    continue;
                }
                let keep = 255 - u32::from(alpha);
                for (value, new) in pixel.iter_mut().zip([blue, green, red]) {
                    *value = (u32::from(new) + (u32::from(*value) * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

type Drawn = (Vec<Item>, Option<Arc<Layer>>);

/// 記住最近畫過的文字；同樣的內容整支影片只畫一次。
pub struct Layers {
    canvas: Size,
    frame: Size,
    cache: Mutex<Vec<Drawn>>,
}

impl Layers {
    pub fn new(canvas: Size, frame: Size) -> Self {
        Self {
            canvas,
            frame,
            cache: Mutex::default(),
        }
    }

    pub fn get(&self, items: &[Item]) -> Option<Arc<Layer>> {
        if items.is_empty() {
            return None;
        }
        let mut cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, layer)) = cache.iter().find(|(known, _)| known == items) {
            return layer.clone();
        }
        let layer = render(items, self.canvas, self.frame).map(Arc::new);
        if cache.len() >= 32 {
            cache.remove(0);
        }
        cache.push((items.to_vec(), layer.clone()));
        layer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_whole_time_codes() {
        let time = chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap().and_hms_opt(3, 4, 5).unwrap();
        assert_eq!(format_time("yyyy.MM.dd HH:mm summer", time), "2026.01.02 03:04 summer");
        assert_eq!(format_time("yyyyMMdd_HHmmss 年yy", time), "20260102_030405 年26");
    }

    #[test]
    fn shows_every_title_at_its_time() {
        let title = |text: &str, at, seconds| Title { text: text.into(), at, seconds, ..Title::default() };
        let mut texts = Texts {
            titles: vec![title(" 片頭 ", 0.0, 1.0), title("一直到最後", 0.5, 0.0), title(" ", 0.0, 9.0)],
            ..Texts::default()
        };
        let kinds = |texts: &Texts, time| texts.visible("2026.01.02", time).iter().map(|item| item.kind).collect::<Vec<_>>();
        assert_eq!(texts.visible("", 0.0)[0].text, "片頭");
        assert_eq!(kinds(&texts, 0.5), [Kind::Title(0), Kind::Title(1)]);
        assert_eq!(kinds(&texts, 1.0), [Kind::Title(1)]);
        texts.titles[1].style.on = false;
        texts.date.on = true;
        assert_eq!(kinds(&texts, 100.0), [Kind::Date]);
    }

    #[test]
    fn draws_at_the_same_place_in_preview_and_output() {
        let mut title = Title { text: "Title Ab".into(), ..Title::default() };
        (title.style.x, title.style.y) = (0.3, 0.7);
        let items = Texts { titles: vec![title], ..Texts::default() }.visible("", 0.0);
        let canvas = Size { width: 600, height: 800 };
        let centre = |frame: Size| {
            let mut data = vec![90; (frame.width * frame.height * 3) as usize];
            // 沒有任何字型的系統畫不出文字，也不該中斷。
            render(&items, canvas, frame)?.blend(&mut data, frame);
            let (mut x, mut y, mut count) = (0.0, 0.0, 0.0);
            for (index, pixel) in data.as_chunks::<3>().0.iter().enumerate() {
                if pixel != &[90; 3] {
                    x += f64::from(index as u32 % frame.width) / f64::from(frame.width);
                    y += f64::from(index as u32 / frame.width) / f64::from(frame.height);
                    count += 1.0;
                }
            }
            Some((x / count, y / count))
        };
        let (Some(full), Some(half)) = (centre(canvas), centre(Size { width: 300, height: 400 })) else {
            return;
        };
        assert!((full.0 - 0.3).abs() < 0.03 && (full.1 - 0.7).abs() < 0.03, "{full:?}");
        assert!((full.0 - half.0).abs() < 0.003 && (full.1 - half.1).abs() < 0.003);
    }
}
