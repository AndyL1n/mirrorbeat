//! 疊加文字：片頭標題與拍攝日期。
//!
//! 大小以畫面短邊的百分比、位置以畫面比例儲存，換解析度時構圖不變。
//! 編輯預覽、即時預覽和輸出都用同一份排版，看到的就是輸出的樣子。

use crate::alignment::Size;
use chrono::{Datelike, NaiveDateTime, Timelike};
use cosmic_text::{Attrs, Buffer, Command, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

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

#[derive(Clone, Debug, PartialEq)]
pub struct Texts {
    pub title: Style,
    pub title_text: String,
    /// 標題顯示的秒數；0 代表整支影片。
    pub title_seconds: f64,
    pub date: Style,
    pub date_format: String,
}

impl Default for Texts {
    fn default() -> Self {
        let style = |size, y| Style {
            on: false,
            font: String::new(),
            size,
            color: [255; 3],
            bold: true,
            x: 0.5,
            y,
        };
        Self {
            title: style(8.0, 0.16),
            title_text: String::new(),
            title_seconds: 3.0,
            date: style(4.0, 0.93),
            date_format: "yyyy.MM.dd".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Title,
    Date,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub text: String,
    pub style: Style,
}

impl Texts {
    pub fn is_active(&self) -> bool {
        self.date.on || (self.title.on && !self.title_text.trim().is_empty())
    }

    pub fn shows_title_at(&self, time: Option<f64>) -> bool {
        self.title.on
            && !self.title_text.trim().is_empty()
            && (self.title_seconds <= 0.0 || time.is_none_or(|time| time < self.title_seconds))
    }

    /// 時間 time 要畫的文字。None 表示編輯中，標題一律顯示。
    pub fn visible(&self, date: &str, time: Option<f64>) -> Vec<Item> {
        let mut items = Vec::new();
        if self.shows_title_at(time) {
            items.push(Item {
                kind: Kind::Title,
                text: self.title_text.trim().into(),
                style: self.title.clone(),
            });
        }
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

struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    default: Option<String>,
}

fn fonts() -> &'static Mutex<Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let system = FontSystem::new();
        // 系統介面字型優先用有完整中日文字的那一款，混排時筆畫粗細才會一致。
        let default = ["Microsoft JhengHei UI", "Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic", "Segoe UI"]
            .into_iter()
            .find(|name| has_family(&system, name))
            .map(str::to_owned);
        Mutex::new(Fonts {
            system,
            cache: SwashCache::new(),
            default,
        })
    })
}

fn has_family(system: &FontSystem, name: &str) -> bool {
    system
        .db()
        .faces()
        .any(|face| face.families.iter().any(|(family, _)| family == name))
}

/// 這台電腦上可以選的字型。
pub fn families() -> Vec<String> {
    let fonts = fonts().lock().unwrap_or_else(|error| error.into_inner());
    let mut names: Vec<String> = fonts
        .system
        .db()
        .faces()
        .filter_map(|face| face.families.first())
        .map(|(name, _)| name.clone())
        .filter(|name| !name.starts_with('@') && !name.starts_with('.'))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

struct Shaped {
    path: Option<Path>,
    /// 以錨點為中心的文字方塊寬高。
    width: f32,
    height: f32,
}

fn pixels(style: &Style, canvas: Size) -> f32 {
    (f64::from(canvas.width.min(canvas.height)) * style.size / 100.0)
        .round_ties_even()
        .max(4.0) as f32
}

fn shape(text: &str, style: &Style, size: f32) -> Shaped {
    let mut fonts = fonts().lock().unwrap_or_else(|error| error.into_inner());
    let Fonts { system, cache, default } = &mut *fonts;
    let line_height = size * 1.33;
    let mut buffer = Buffer::new(system, Metrics::new(size, line_height));
    buffer.set_wrap(Wrap::None);
    buffer.set_size(None, None);
    let family = match (style.font.as_str(), default.as_deref()) {
        ("", Some(name)) | (name, _) if !name.is_empty() => Family::Name(name),
        _ => Family::SansSerif,
    };
    let weight = if style.bold { Weight::BOLD } else { Weight::NORMAL };
    let attributes = Attrs::new().family(family).weight(weight);
    buffer.set_text(text, &attributes, Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);

    let lines = text.lines().count().max(1) as f32;
    let height = line_height * lines;
    let mut width = 0.0_f32;
    let mut builder = PathBuilder::new();
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
        for glyph in run.glyphs {
            let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
            let x = glyph.x + glyph.font_size * glyph.x_offset - run.line_w / 2.0;
            let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset - height / 2.0;
            for command in cache.get_outline_commands(system, key).into_iter().flatten() {
                match command {
                    Command::MoveTo(a) => builder.move_to(x + a.x, y - a.y),
                    Command::LineTo(a) => builder.line_to(x + a.x, y - a.y),
                    Command::QuadTo(a, b) => builder.quad_to(x + a.x, y - a.y, x + b.x, y - b.y),
                    Command::CurveTo(a, b, c) => {
                        builder.cubic_to(x + a.x, y - a.y, x + b.x, y - b.y, x + c.x, y - c.y)
                    }
                    Command::Close => builder.close(),
                }
            }
        }
    }
    Shaped {
        path: builder.finish(),
        width,
        height,
    }
}

/// 文字方塊（畫面像素）：左、上、寬、高。
pub fn bounds(item: &Item, canvas: Size) -> [f64; 4] {
    let shaped = shape(&item.text, &item.style, pixels(&item.style, canvas));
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
        let size = pixels(&item.style, canvas);
        let Some(path) = shape(&item.text, &item.style, size).path else {
            continue;
        };
        let place = Transform::from_translate(
            (item.style.x * f64::from(canvas.width)) as f32,
            (item.style.y * f64::from(canvas.height)) as f32,
        )
        .post_scale(scale, scale);
        let Some(path) = path.transform(place) else {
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
    fn hides_the_title_after_its_time() {
        let mut texts = Texts::default();
        texts.title.on = true;
        texts.title_text = " 標題 ".into();
        texts.title_seconds = 1.0;
        assert_eq!(texts.visible("", Some(0.5))[0].text, "標題");
        assert!(texts.visible("", Some(1.0)).is_empty() && !texts.visible("", None).is_empty());
        texts.date.on = true;
        assert_eq!(texts.visible("2026.01.02", Some(2.0))[0].kind, Kind::Date);
    }

    #[test]
    fn draws_at_the_same_place_in_preview_and_output() {
        let mut texts = Texts::default();
        texts.title.on = true;
        texts.title_text = "Title Ab".into();
        (texts.title.x, texts.title.y) = (0.3, 0.7);
        let items = texts.visible("", None);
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
