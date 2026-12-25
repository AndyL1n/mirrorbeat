//! 把文字排成向量路徑。
//!
//! 挑字型、字寬取整數、行高與合成粗體的規則都和 Python 版用的 Qt 相同，
//! 舊專案的標題換到這一版才不會變成別的字型，或是移了位置。

use fontdb::{Database, FaceInfo, Source, Style, ID};
use harfrust::{Buffer, Direction, Font, Script, ShapeOptions, ShaperFont, Tag};
use rayon::prelude::*;
use skrifa::{
    font::{name::Names, Source as Data},
    instance::{LocationRef, Size},
    outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlineGlyphCollection, OutlinePen, Target},
    raw::{tables::os2::SelectionFlags, types::NameId, FontRef, TableProvider},
    GlyphId,
};
use std::{
    fs,
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};
use tiny_skia::{Path, PathBuilder};
use unicode_bidi::ParagraphBidiInfo;
use unicode_script::{Script as Writing, UnicodeScript};

/// 排好的文字。路徑以文字方塊的中心為原點，y 向下。
#[derive(Debug)]
pub struct Shaped {
    pub path: Option<Path>,
    pub width: f32,
    pub height: f32,
}

struct Face {
    id: ID,
    /// 可變字型裡具名的樣式，例如 Bahnschrift Light。
    instance: Option<u32>,
    /// 檔案本身預設的樣式；一般字型都是。
    default: bool,
    /// 各種語言的字型名稱，以及要不要列在選單裡。
    names: Vec<(String, bool)>,
    weight: u16,
    /// 寬度百分比，100 是一般寬度。
    width: u16,
    upright: bool,
}

struct Fonts {
    database: Database,
    faces: Vec<Face>,
    /// 沒有指定字型時依序嘗試的介面字型。
    interface: Vec<&'static str>,
    /// 字型缺字時依序嘗試的字型。
    fallbacks: Vec<&'static str>,
    /// 最近用過的字型。中文字型一套有幾十 MB，不能全部留著。
    loaded: Vec<(usize, Font)>,
}

fn fonts() -> &'static Mutex<Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| Mutex::new(Fonts::new(&sys_locale::get_locale().unwrap_or_default())))
}

/// 這台電腦上可以選的字型。
pub fn families() -> Vec<String> {
    let fonts = fonts().lock().unwrap_or_else(|error| error.into_inner());
    let names = fonts.faces.iter().filter(|face| face.upright).flat_map(|face| &face.names);
    let mut names: Vec<String> =
        names.filter(|(name, listed)| *listed && !name.starts_with(['@', '.'])).map(|(name, _)| name.clone()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// 排版。font 是空字串時用系統的介面字型，size 是像素。
pub fn shape(text: &str, font: &str, bold: bool, size: f32) -> Arc<Shaped> {
    type Known = (String, String, bool, f32, Arc<Shaped>);
    // 拖曳文字時每一格都會問大小；內容沒變就不必重排。
    static RECENT: Mutex<Vec<Known>> = Mutex::new(Vec::new());
    let mut recent = RECENT.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(known) = recent.iter().find(|known| known.0 == text && known.1 == font && known.2 == bold && known.3 == size)
    {
        return known.4.clone();
    }
    let shaped = Arc::new(fonts().lock().unwrap_or_else(|error| error.into_inner()).shape(text, font, bold, size));
    if recent.len() >= 16 {
        recent.remove(0);
    }
    recent.push((text.into(), font.into(), bold, size, shaped.clone()));
    shaped
}

/// 依系統語言排出介面字型與缺字時的替代順序。Windows 的部分和 Qt 相同，另外補上其他系統常見的字型。
fn preferences(locale: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let simplified = ["zh-CN", "zh-SG", "zh-Hans"].iter().any(|prefix| locale.starts_with(prefix));
    let (interface, windows, others): (_, &[&str], [_; 2]) = match locale.split(['-', '_']).next() {
        Some("zh") if simplified => (
            "Microsoft YaHei UI",
            &["SimSun", "Arial", "PMingLiU", "Gulim", "MS UI Gothic"],
            ["PingFang SC", "Noto Sans CJK SC"],
        ),
        Some("zh") => (
            "Microsoft JhengHei UI",
            &["PMingLiU", "Arial", "SimSun", "Gulim", "MS UI Gothic"],
            ["PingFang TC", "Noto Sans CJK TC"],
        ),
        Some("ja") => (
            "Yu Gothic UI",
            &["Yu Gothic UI", "MS UI Gothic", "Arial", "Gulim", "SimSun", "PMingLiU"],
            ["Hiragino Sans", "Noto Sans CJK JP"],
        ),
        Some("ko") => (
            "Malgun Gothic",
            &["Gulim", "Arial", "PMingLiU", "SimSun", "MS UI Gothic"],
            ["Apple SD Gothic Neo", "Noto Sans CJK KR"],
        ),
        _ => (
            "Segoe UI",
            &["Arial", "MS UI Gothic", "Gulim", "SimSun", "PMingLiU"],
            ["PingFang TC", "Noto Sans CJK TC"],
        ),
    };
    let common = ["Segoe UI", "Helvetica Neue", "Noto Sans", "Ubuntu", "Cantarell", "DejaVu Sans", "Liberation Sans"];
    let fallbacks = ["Tahoma"]
        .iter()
        .chain(windows)
        .chain(&["Arial Unicode MS", "Segoe UI Emoji", "Segoe UI Symbol"])
        .chain(&others)
        .chain(&common);
    ([interface].into_iter().chain(common).collect(), fallbacks.copied().collect())
}

/// 讀出一個字型檔案的名稱；可變字型的每個具名樣式各算一個。
fn describe(info: &FaceInfo, font: &FontRef, locale: &str) -> Vec<Face> {
    // 只有點陣圖的字型（部分彩色表情符號）沒有外框可以描邊。
    if ![b"glyf", b"CFF ", b"CFF2"].iter().any(|tag| font.data_for_tag(Tag::new(tag)).is_some()) {
        return Vec::new();
    }
    let names = Names::from_sfnt(font);
    // 舊式名稱把 Light、Black 等字重當成另一個字型，新式名稱則放在同一個家族，兩種都有人用。
    let families = |id| {
        let name = names.get(id);
        let english = name.as_ref().and_then(|name| name.english_or_first()).map(|name| name.name().to_string());
        let localized = name.into_iter().flat_map(|name| name.iter()).map(|name| {
            let listed = name.language().is_some_and(|language| locale.eq_ignore_ascii_case(&language.to_string()));
            (name.name().to_string(), listed)
        });
        english.into_iter().map(|name| (name, true)).chain(localized).collect::<Vec<_>>()
    };
    let (legacy, typographic) = (families(NameId::FAMILY_NAME), families(NameId::TYPOGRAPHIC_FAMILY_NAME));
    let base = Face {
        id: info.id,
        instance: None,
        default: true,
        names: legacy.iter().chain(&typographic).cloned().collect(),
        weight: info.weight.0,
        width: [50, 63, 75, 88, 100, 113, 125, 150, 200][usize::from(info.stretch.to_number()).clamp(1, 9) - 1],
        upright: info.style == Style::Normal,
    };
    let Ok(arrays) = font.fvar().and_then(|table| table.axis_instance_arrays()) else {
        return vec![base];
    };
    let family = if typographic.is_empty() { &legacy } else { &typographic };
    let instances = arrays.instances().iter().enumerate().filter_map(|(index, instance)| {
        let instance = instance.ok()?;
        let style = names.get(instance.subfamily_name_id)?.english_or_first()?.name().to_string();
        let setting = |tag: &[u8; 4], other: u16| {
            let mut axes = arrays.axes().iter().zip(instance.coordinates);
            let value = axes.find(|(axis, _)| axis.axis_tag() == Tag::new(tag))?.1;
            Some(value.get().to_f64().round() as u16).or(Some(other))
        };
        // Bold 只是同一個家族的粗體，其餘的樣式各自有名稱。
        let mut words: Vec<&str> =
            style.split(' ').filter(|word| !["Regular", "Bold", "Italic"].contains(word)).collect();
        let mut names = family.clone();
        // 「Semibold Display」在 Windows 裡叫做「Display Semibold」，兩種順序都要找得到。
        for _ in 0..words.len().min(2) {
            let single = words.len() == 1;
            names.extend(family.iter().map(|(name, listed)| (format!("{name} {}", words.join(" ")), *listed && single)));
            words.reverse();
        }
        Some(Face {
            id: info.id,
            instance: Some(index as u32),
            default: arrays.axes().iter().zip(instance.coordinates).all(|(axis, value)| axis.default_value() == value.get()),
            names,
            weight: setting(b"wght", base.weight).unwrap_or(base.weight),
            width: setting(b"wdth", base.width).unwrap_or(base.width),
            upright: base.upright && !style.contains("Italic"),
        })
    });
    let instances: Vec<Face> = instances.collect();
    if instances.is_empty() {
        vec![base]
    } else {
        instances
    }
}

impl Fonts {
    fn new(locale: &str) -> Self {
        let mut database = Database::new();
        database.load_system_fonts();
        let known: Vec<&FaceInfo> = database.faces().collect();
        let read = |info: &&FaceInfo| {
            let faces = database.with_face_data(info.id, |data, index| {
                FontRef::from_index(data, index).map(|font| describe(info, &font, locale)).unwrap_or_default()
            });
            faces.unwrap_or_default()
        };
        let faces = known.par_iter().flat_map_iter(read).collect();
        let (interface, fallbacks) = preferences(locale);
        Self {
            database,
            faces,
            interface,
            fallbacks,
            loaded: Vec::new(),
        }
    }

    /// 名稱相同的字型裡，樣式最接近的那一個。
    fn find(&self, name: &str, bold: bool) -> Option<usize> {
        let wanted: u16 = if bold { 700 } else { 400 };
        let named = |face: &Face| face.names.iter().any(|(known, _)| known.eq_ignore_ascii_case(name));
        let faces = self.faces.iter().enumerate().filter(|(_, face)| named(face));
        let closest = |face: &Face| (!face.upright, face.width.abs_diff(100), face.weight.abs_diff(wanted));
        let (index, face) = faces.min_by_key(|(_, face)| closest(face))?;
        // 可變字型的樣式沒有粗體時（例如 Bahnschrift Light），Windows 是拿檔案預設的樣式加粗。
        let plain = || self.faces.iter().position(|other| other.id == face.id && other.default);
        (bold && face.weight < 600 && !face.default).then(plain).flatten().or(Some(index))
    }

    fn covers(&self, face: usize, letter: char) -> bool {
        if let Some((_, font)) = self.loaded.iter().find(|(index, _)| *index == face) {
            return font.charmap().map_unicode(letter).is_some();
        }
        let glyph = self.database.with_face_data(self.faces[face].id, |data, index| {
            FontRef::from_index(data, index).ok()?.cmap().ok()?.map_codepoint(letter)
        });
        glyph.flatten().is_some_and(|glyph| glyph.to_u32() != 0)
    }

    /// 字型缺字時改用哪一個。清單裡都沒有才找遍所有字型。
    fn substitute(&self, letter: char, bold: bool, preferred: &[&str]) -> Option<usize> {
        let listed = preferred.iter().chain(&self.fallbacks).filter_map(|name| self.find(name, bold));
        let wanted: u16 = if bold { 700 } else { 400 };
        let closest = |face: &Face| (!face.upright, face.width.abs_diff(100), face.weight.abs_diff(wanted));
        listed.into_iter().find(|face| self.covers(*face, letter)).or_else(|| {
            let mut faces: Vec<usize> = (0..self.faces.len()).collect();
            faces.sort_by_key(|face| closest(&self.faces[*face]));
            faces.into_iter().find(|face| self.covers(*face, letter))
        })
    }

    fn load(&mut self, face: usize) -> Option<Font> {
        if let Some(position) = self.loaded.iter().position(|(index, _)| *index == face) {
            let known = self.loaded.remove(position);
            self.loaded.push(known);
        } else {
            let Face { id, instance, .. } = self.faces[face];
            let info = self.database.face(id)?;
            let index = info.index;
            let font = match &info.source {
                Source::Binary(data) | Source::SharedFile(_, data) => Font::new(data.clone(), index),
                Source::File(path) => Font::new(fs::read(path).ok()?, index),
            }?;
            let font = match instance {
                Some(instance) => font.instance_builder().named_instance(instance).build(),
                None => font,
            };
            if self.loaded.len() >= 4 {
                self.loaded.remove(0);
            }
            self.loaded.push((face, font));
        }
        self.loaded.last().map(|(_, font)| font.clone())
    }

    fn shape(&mut self, text: &str, name: &str, bold: bool, size: f32) -> Shaped {
        let interface = self.interface.clone();
        let preferred = if name.is_empty() { &interface[..] } else { &[] };
        let primary = (!name.is_empty())
            .then(|| self.find(name, bold))
            .flatten()
            .or_else(|| preferred.iter().chain(&self.fallbacks).find_map(|name| self.find(name, bold)))
            .or_else(|| self.substitute('A', bold, &[]));
        let Some((primary, font)) = primary.and_then(|face| Some((face, self.load(face)?))) else {
            // 沒有任何字型的系統畫不出文字，也不該中斷。
            return Shaped { path: None, width: 0.0, height: 0.0 };
        };
        let (ascent, spacing) = line_metrics(&font, size);
        // 字型本身就是粗的，缺字補上的字也要粗，混排才一致。
        let bold = bold || self.faces[primary].weight >= 600;
        let height = spacing * text.lines().count().max(1) as f32;
        let mut builder = PathBuilder::new();
        let mut width = 0.0_f32;
        for (number, line) in text.lines().enumerate() {
            let glyphs = self.line(line, primary, bold, size, preferred);
            let end = glyphs.last().map_or(0.0, |(_, start, advance)| start + advance);
            let baseline = spacing * number as f32 + ascent - height / 2.0;
            for (outline, start, _) in &glyphs {
                outline.draw(&mut builder, start - end / 2.0, baseline);
            }
            width = width.max(end);
        }
        Shaped { path: builder.finish(), width, height }
    }

    /// 一行裡每個字的外框、左緣與寬度，由左到右。
    fn line(&mut self, line: &str, primary: usize, bold: bool, size: f32, preferred: &[&str]) -> Vec<(Outline, f32, f32)> {
        let (mut drawn, mut x) = (Vec::new(), 0.0);
        for Run { range, rtl, writing, face } in self.runs(line, primary, bold, preferred) {
            let Some(font) = self.load(face) else {
                continue;
            };
            let mut buffer = Buffer::new();
            buffer.push_str(&line[range]);
            buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
            buffer.set_script(Script::from_iso15924_tag(Tag::from_u32(writing.as_iso15924_tag())));
            if harfrust::shape(&ShaperFont::new(&font), &mut buffer, ShapeOptions::new()).is_err() {
                continue;
            }
            // 沒有粗體的字型就把外框加粗，每個字也跟著變寬。
            let strength = if bold && self.faces[face].weight < 600 { size / 50.0 } else { 0.0 };
            let scale = f64::from(size) / f64::from(font.units_per_em().max(1));
            let index = self.database.face(self.faces[face].id).map_or(0, |info| info.index);
            let Some(glyphs) = Glyphs::new(&font, index, size) else {
                continue;
            };
            for (glyph, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
                let mut outline = glyphs.outline(glyph.glyph_id.into());
                let empty = outline.steps.is_empty();
                outline.embolden(strength);
                // 字寬和位移都取整數像素，四捨五入。空格和沒有寬度的附加符號不會因為加粗而變寬。
                let whole = |value: f64| (value + 0.5).floor() as f32;
                outline.shift(whole(f64::from(position.x_offset) * scale), whole(f64::from(position.y_offset) * scale));
                let advance = f64::from(position.x_advance) * scale;
                let wider = if empty || advance <= 0.0 { 0.0 } else { f64::from(strength) };
                let advance = whole(advance + wider);
                drawn.push((outline, x, advance));
                x += advance;
            }
        }
        drawn
    }

    /// 把一行切成方向、文字系統與字型都相同的段落，由左到右排好。
    fn runs(&self, line: &str, primary: usize, bold: bool, preferred: &[&str]) -> Vec<Run> {
        let real = |letter: char| {
            let writing = letter.script();
            (![Writing::Common, Writing::Inherited, Writing::Unknown].contains(&writing)).then_some(writing)
        };
        // 數字與標點沒有自己的文字系統，跟著前面的字；開頭的跟著後面第一個字。
        let mut writing = line.chars().find_map(real).unwrap_or(Writing::Common);
        let mut face = primary;
        let letters: Vec<(usize, char, Writing, usize)> = line
            .char_indices()
            .map(|(offset, letter)| {
                writing = real(letter).unwrap_or(writing);
                if line[offset + letter.len_utf8()..].starts_with('\u{fe0f}') {
                    // 後面註明要用表情符號的樣子，例如紅心。
                    face = self.substitute(letter, bold, &["Segoe UI Emoji"]).unwrap_or(primary);
                } else if !joins(letter) {
                    face = if self.covers(primary, letter) {
                        primary
                    } else {
                        self.substitute(letter, bold, preferred).unwrap_or(primary)
                    };
                }
                (offset, letter, writing, face)
            })
            .collect();
        let bidi = ParagraphBidiInfo::new(line, None);
        let (levels, visual) = bidi.visual_runs(0..line.len());
        let mut runs = Vec::new();
        for level in visual {
            let rtl = levels[level.start].is_rtl();
            let mut parts: Vec<Run> = Vec::new();
            for &(offset, letter, writing, face) in letters.iter().filter(|letter| level.contains(&letter.0)) {
                let end = offset + letter.len_utf8();
                match parts.last_mut() {
                    Some(run) if run.writing == writing && run.face == face => run.range.end = end,
                    _ => parts.push(Run { range: offset..end, rtl, writing, face }),
                }
            }
            if rtl {
                parts.reverse();
            }
            runs.append(&mut parts);
        }
        runs
    }
}

struct Run {
    range: Range<usize>,
    rtl: bool,
    writing: Writing,
    face: usize,
}

/// 附加符號、變體選擇符等要和前一個字用同一個字型，才會組合在一起。
fn joins(letter: char) -> bool {
    letter.script() == Writing::Inherited
        || letter.is_control()
        || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e01ef}')
}

/// 基線到行頂的距離與行距，單位像素。規則和 Qt 相同，標題的高低位置才會一樣。
fn line_metrics(font: &Font, size: f32) -> (f32, f32) {
    let tables = font.tables();
    let scale = f64::from(size) / f64::from(font.units_per_em().max(1));
    let hhea = tables.hhea().map(|table| {
        [table.ascender().to_i16(), -table.descender().to_i16(), table.line_gap().to_i16()].map(f64::from)
    });
    let os2 = tables.os2().ok();
    let typographic = os2.as_ref().is_some_and(|table| table.fs_selection().contains(SelectionFlags::USE_TYPO_METRICS));
    let windows = os2.as_ref().map(|table| {
        if typographic {
            [table.s_typo_ascender(), -table.s_typo_descender(), table.s_typo_line_gap()].map(f64::from)
        } else {
            [f64::from(table.us_win_ascent()), f64::from(table.us_win_descent()), 0.0]
        }
    });
    let windows = windows.filter(|[ascent, descent, _]| *ascent != 0.0 || *descent != 0.0);
    let hhea = hhea.ok();
    let Some(mut metrics) = windows.or(hhea) else {
        return (size, size * 1.2);
    };
    if tables.eblc().is_ok() || tables.cblc().is_ok() {
        // 含點陣字的字型由 DirectWrite 決定行距，不取整數。
        if let (Some([ascent, descent, gap]), false) = (hhea, typographic) {
            metrics[2] = (gap - (metrics[0] + metrics[1] - ascent - descent)).max(0.0);
        }
        let [ascent, descent, gap] = metrics.map(|value| value * scale);
        return (ascent as f32, (ascent + descent + gap) as f32);
    }
    let [ascent, descent, gap] = metrics.map(|value| value * scale);
    let round = |value: f64| (value + 0.5).floor();
    (round(ascent) as f32, round(ascent + descent + gap) as f32)
}

/// 某個字型在某個大小的所有外框。
struct Glyphs<'a> {
    outlines: OutlineGlyphCollection<'a>,
    location: LocationRef<'a>,
    size: f32,
    /// 標楷體等舊字型把筆畫的位置寫在微調指令裡，不執行指令筆畫就會散開。
    /// 以字型本身的格線執行，得到的是沒有對齊像素的原始形狀，再縮成需要的大小。
    hinter: Option<(HintingInstance, f32)>,
}

impl<'a> Glyphs<'a> {
    fn new(font: &'a Font, index: u32, size: f32) -> Option<Self> {
        let Data::Blob(data) = font.source() else {
            return None;
        };
        let outlines = OutlineGlyphCollection::new(&FontRef::from_index(data, index).ok()?);
        let location = LocationRef::new(font.normalized_coords());
        let grid = f32::from(font.units_per_em());
        let options = HintingOptions { engine: Engine::Interpreter, target: Target::Mono };
        let hinter = font
            .is_hint_reliant()
            .then(|| HintingInstance::new(&outlines, Size::new(grid), location, options).ok())
            .flatten()
            .map(|hinter| (hinter, size / grid));
        Some(Self { outlines, location, size, hinter })
    }

    fn outline(&self, glyph: GlyphId) -> Outline {
        let mut outline = Outline::default();
        let Some(glyph) = self.outlines.get(glyph) else {
            return outline;
        };
        if let Some((hinter, scale)) = &self.hinter {
            if glyph.draw(hinter, &mut outline).is_ok() {
                outline.points.iter_mut().flatten().for_each(|value| *value *= scale);
                return outline;
            }
            outline = Outline::default();
        }
        // 畫不出來的字就留空，不讓整支影片失敗。
        let _ = glyph.draw(DrawSettings::unhinted(Size::new(self.size), self.location), &mut outline);
        outline
    }
}

/// 一個字的外框，y 向上。每個輪廓從 Move 開始。
#[derive(Default)]
struct Outline {
    steps: Vec<Step>,
    points: Vec<[f32; 2]>,
    /// 目前這個輪廓在 steps 與 points 裡的起點。
    start: (usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Move,
    Line,
    Quad,
    Cubic,
    Close,
}

impl Step {
    fn points(self) -> usize {
        match self {
            Self::Close => 0,
            Self::Move | Self::Line => 1,
            Self::Quad => 2,
            Self::Cubic => 3,
        }
    }
}

impl OutlinePen for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = (self.steps.len(), self.points.len());
        self.steps.push(Step::Move);
        self.points.push([x, y]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.steps.push(Step::Line);
        self.points.push([x, y]);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.steps.push(Step::Quad);
        self.points.extend([[cx, cy], [x, y]]);
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.steps.push(Step::Cubic);
        self.points.extend([[ax, ay], [bx, by], [x, y]]);
    }

    fn close(&mut self) {
        let (steps, points) = self.start;
        // 只有一個點的輪廓是字型內部的記號，描邊時會變成多餘的圓點。
        if self.points[points..].windows(2).all(|pair| pair[0] == pair[1]) {
            self.steps.truncate(steps);
            self.points.truncate(points);
        } else {
            self.steps.push(Step::Close);
        }
    }
}

impl Outline {
    fn shift(&mut self, x: f32, y: f32) {
        for point in &mut self.points {
            *point = [point[0] + x, point[1] + y];
        }
    }

    /// 把筆畫加粗 strength 像素，左緣與底部不動。做法和 FreeType 相同：每個點沿兩邊的角平分線往外推。
    fn embolden(&mut self, strength: f32) {
        if strength <= 0.0 {
            return;
        }
        let mut contours: Vec<Range<usize>> = Vec::new();
        let mut end = 0;
        for step in &self.steps {
            if *step == Step::Move {
                contours.push(end..end);
            }
            end += step.points();
            if let Some(contour) = contours.last_mut() {
                contour.end = end;
            }
        }
        // 外圈順時針或逆時針由面積的正負判斷，兩種字型格式剛好相反。
        let area: f32 = contours
            .iter()
            .flat_map(|contour| {
                let points = &self.points[contour.clone()];
                points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            })
            .sum();
        let (half, side) = (strength / 2.0, if area < 0.0 { -1.0 } else { 1.0 });
        for contour in contours {
            let points = &mut self.points[contour];
            // 重疊的點沒有方向，和前一個點一起移動。
            let mut corners: Vec<Range<usize>> = Vec::new();
            for index in 0..points.len() {
                match corners.last_mut() {
                    Some(corner) if points[corner.start] == points[index] => corner.end = index + 1,
                    _ => corners.push(index..index + 1),
                }
            }
            let wraps = corners.len() > 1 && points[corners[0].start] == points[corners[corners.len() - 1].start];
            let count = corners.len() - usize::from(wraps);
            if count < 2 {
                continue;
            }
            let place: Vec<[f32; 2]> = corners[..count].iter().map(|corner| points[corner.start]).collect();
            let edge = |from: usize| {
                let ([ax, ay], [bx, by]) = (place[from % count], place[(from + 1) % count]);
                let length = (bx - ax).hypot(by - ay);
                ((bx - ax) / length, (by - ay) / length, length)
            };
            let moved = |corner: usize| {
                let (ix, iy, before) = edge(corner + count - 1);
                let (ox, oy, after) = edge(corner);
                let turn = 1.0 + ix * ox + iy * oy;
                let [mut x, mut y] = [0.0, 0.0];
                // 幾乎折返的尖角不推，否則會射出去。
                if turn > 0.0625 {
                    let cross = (ox * iy - oy * ix) * side;
                    let shortest = before.min(after);
                    let push = if half * cross <= shortest * turn { half / turn } else { shortest / cross };
                    (x, y) = ((iy + oy) * side * push, -(ix + ox) * side * push);
                }
                [place[corner][0] + half + x, place[corner][1] + half + y]
            };
            let results: Vec<[f32; 2]> = (0..count).map(moved).collect();
            for (index, corner) in corners.into_iter().enumerate() {
                points[corner].fill(results[index % count]);
            }
        }
    }

    /// 以 (x, baseline) 為原點畫進路徑，改成 y 向下。
    fn draw(&self, builder: &mut PathBuilder, x: f32, baseline: f32) {
        let mut points = self.points.iter().map(|point| (x + point[0], baseline - point[1]));
        let mut next = || points.next().unwrap_or_default();
        for step in &self.steps {
            match step {
                Step::Move => {
                    let a = next();
                    builder.move_to(a.0, a.1);
                }
                Step::Line => {
                    let a = next();
                    builder.line_to(a.0, a.1);
                }
                Step::Quad => {
                    let (a, b) = (next(), next());
                    builder.quad_to(a.0, a.1, b.0, b.1);
                }
                Step::Cubic => {
                    let (a, b, c) = (next(), next(), next());
                    builder.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
                }
                Step::Close => builder.close(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thickens_strokes_without_moving_the_left_and_bottom_edges() {
        for square in [[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]]] {
            let mut outline = Outline::default();
            outline.move_to(square[0][0], square[0][1]);
            square[1..].iter().chain(&square[..1]).for_each(|point| outline.line_to(point[0], point[1]));
            outline.close();
            outline.move_to(50.0, 50.0);
            outline.line_to(50.0, 50.0);
            outline.close();
            assert_eq!(outline.steps.len(), 6, "只有一個點的輪廓要拿掉");
            outline.embolden(2.0);
            let edge = |axis: usize, pick: fn(f32, f32) -> f32| {
                outline.points.iter().map(|point| point[axis]).reduce(pick).unwrap()
            };
            assert_eq!([edge(0, f32::min), edge(1, f32::min), edge(0, f32::max), edge(1, f32::max)], [0.0, 0.0, 12.0, 12.0]);
        }
    }

    #[test]
    fn picks_substitutes_by_language() {
        let first = |locale| {
            let (interface, fallbacks) = preferences(locale);
            (interface[0], fallbacks[1])
        };
        assert_eq!(first("zh-TW"), ("Microsoft JhengHei UI", "PMingLiU"));
        assert_eq!(first("zh-Hans-CN"), ("Microsoft YaHei UI", "SimSun"));
        assert_eq!(first("en-US"), first(""));
    }

    #[test]
    fn stacks_lines_and_widens_with_the_text() {
        let [one, two, long] = ["Ab", "Ab\nAb", "AbAb"].map(|text| shape(text, "", true, 40.0));
        // 沒有任何字型的系統畫不出文字，也不該中斷。
        if one.path.is_none() {
            return;
        }
        assert_eq!((two.width, two.height), (one.width, one.height * 2.0));
        assert!(long.width > one.width * 1.8 && shape("", "", true, 40.0).path.is_none());
        assert!(shape("Ab", "沒有這個字型", false, 40.0).path.is_some(), "找不到字型要用替代的");
        assert!(!families().is_empty());
    }
}
