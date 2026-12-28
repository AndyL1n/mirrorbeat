//! 專案檔（`.mbproj`，內容是 JSON）的讀寫。
//!
//! 第 5 版開始有好幾條軌道，第 6 版開始每段音樂的淡入淡出有自己的開關。
//! 第 1 到 4 版（Python 版存的）照樣打得開：唯一的音樂和標題各變成軌道上的一段。
//! 第 7 版的轉場有自己的開關；更早的沒有，由當時共用的開關與種類推出來。影片的原聲也分成靜音與音量，
//! 更早的把音量 0 當作靜音。
//! 第 8 版的子畫面記得原本在主畫面上的主體圓與長度；更早的沒有記，放回主畫面時就借用同一個素材的主體圓。
//! 第 9 版的拍點記得是用哪一版的方法分析的；更早的沒有記，打開後會自動重新分析。
//! 第 10 版可以指定只用哪一條音樂軌的節拍；更早的沒有記，就是全部的音樂。
//!
//! 專案檔可能是別人給的，裡面的路徑和數值都檢查過才使用。存檔時把素材原檔逐位元組複製到
//! 旁邊的 `<專案名>_assets` 資料夾，原始檔案之後搬走或刪掉，專案仍然開得起來。

use crate::{
    alignment::{Circle, Fill, Size},
    audio::{self, Analysis},
    beats,
    detect::{Found, Method},
    files,
    fx::{Effects, Transition, Trigger},
    overlay::{Style, Texts, Title},
    photo::{self, has_extension},
    video,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

pub const EXTENSION: &str = "mbproj";
const FORMAT: &str = "mirror-beat-edit";
const VERSION: u32 = 10;
/// 一個片段最多停幾拍。介面與讀檔用同一個上限，存下來的才不會在重新開啟時變少。
pub const MAX_HOLD: u32 = 9999;
/// 音量最多放大到幾倍，介面與讀檔共用。
pub const MAX_VOLUME: f64 = 4.0;
/// 讀檔時軌道的編號最多到多少。
const MAX_TRACK: u32 = 99;
/// 正常的專案檔不到 1 MB。
pub(crate) const MAX_FILE: u64 = 64 << 20;

const FILLS: [(&str, Fill); 3] = [("blur", Fill::Blur), ("black", Fill::Black), ("edge", Fill::Edge)];
const TRIGGERS: [(&str, Trigger); 2] = [("beat", Trigger::Beat), ("cut", Trigger::Cut)];
const TRANSITIONS: [(&str, Transition); 3] =
    [("none", Transition::None), ("fade", Transition::Fade), ("slide", Transition::Slide)];

/// 軌道上的片段以外的全部設定。
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// 成品中的主體：圓心佔寬高的比例、半徑佔短邊的比例。
    pub target: Circle,
    pub canvas: Size,
    pub fill: Fill,
    pub fps: u32,
    pub crf: u32,
    /// 固定節奏（每張等長）；否則切點落在拍點上。
    pub uniform: bool,
    /// 只跟著第幾條音樂軌的節拍；None 是全部的音樂，依時間先後各段用各自的。
    pub beat_track: Option<u32>,
    pub beats_per_photo: u32,
    pub offset: u32,
    pub fit: bool,
    pub fill_audio: bool,
    pub step: f64,
    pub effects: Effects,
    pub fade_on: bool,
    pub fade: (f64, f64),
    pub texts: Texts,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            target: Circle {
                x: 0.5,
                y: 0.5,
                radius: 0.4,
            },
            canvas: Size {
                width: 1080,
                height: 1920,
            },
            fill: Fill::Blur,
            fps: 30,
            crf: 18,
            uniform: false,
            beat_track: None,
            beats_per_photo: 2,
            offset: 0,
            fit: true,
            fill_audio: false,
            step: 0.5,
            effects: Effects::default(),
            fade_on: false,
            fade: (0.5, 1.5),
            texts: Texts::default(),
        }
    }
}

/// 影片才有的設定。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footage {
    /// 從影片的第幾秒開始用。
    pub start: f64,
    /// 整支影片的秒數。
    pub length: f64,
    /// 原聲的音量倍率。
    pub volume: f64,
    /// 不播放原聲，音量留著。
    pub mute: bool,
}

impl Footage {
    /// 整支影片。原聲多半是雜音，預設關著。
    pub fn new(length: f64) -> Self {
        Self { start: 0.0, length, volume: 1.0, mute: true }
    }

    /// 聽得到的音量倍率；靜音就是 0。
    pub fn loudness(&self) -> f64 {
        if self.mute { 0.0 } else { self.volume }
    }

    /// 從起點算起還有幾秒可以用。
    pub fn rest(&self) -> f64 {
        (self.length - self.start).max(0.0)
    }
}

/// 主畫面上的一張照片或一段影片。一個接著一個，中間沒有空隙。
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    /// 顯示用的原始檔名；打包後的檔案前面多了序號。
    pub name: String,
    /// None 是還沒有主體圓，開啟後要重新偵測。
    pub found: Option<Found>,
    /// 停留拍數；0 是跟著「每張幾拍」，影片則是播完為止。
    pub hold: u32,
    /// 直接指定的秒數，不對拍；有指定就不看拍數。
    pub seconds: Option<f64>,
    /// 不對齊主體，把整張放進畫面。
    pub whole: bool,
    pub skip: bool,
    pub footage: Option<Footage>,
}

impl Shot {
    pub fn new(path: PathBuf) -> Self {
        Self {
            name: file_name(&path),
            path,
            found: None,
            hold: 0,
            seconds: None,
            whole: false,
            skip: false,
            footage: None,
        }
    }
}

/// 子畫面原本在主畫面上的樣子，放回去時照著還原。裁切在子畫面上還會再改，以 [`Layer::footage`] 為準。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Origin {
    pub found: Option<Found>,
    pub whole: bool,
    pub hold: u32,
    pub seconds: Option<f64>,
    /// 疊上來時放幾秒；和子畫面現在的長度不同，就是之後又裁過。
    pub length: f64,
}

/// 疊在主畫面上面的照片或影片，可以放在任何時間。
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub path: PathBuf,
    pub name: String,
    pub footage: Option<Footage>,
    /// 0 是緊接在主畫面上面那一軌，數字大的疊在上面。
    pub track: u32,
    /// 從影片的第幾秒開始。
    pub at: f64,
    pub length: f64,
    /// 中心的位置與寬度，都是佔畫面寬高的比例；高度依原圖的長寬比。
    pub x: f64,
    pub y: f64,
    pub width: f64,
    /// 從主畫面疊上來的才有。
    pub origin: Option<Origin>,
}

/// 一首歌的拍點。
#[derive(Clone, Debug, PartialEq)]
pub struct Pulse {
    pub bpm: f64,
    /// 在原始音源中的秒數。
    pub beats: Arc<Vec<f64>>,
    /// 分析過的範圍；外面有沒有拍點還不知道。
    pub covers: (f64, f64),
    /// 用哪一版的方法分析的，見 [`beats::VERSION`]。
    pub version: u32,
}

impl Pulse {
    /// 是不是用現在的方法分析的。不是的話先照用，並且在背景重新分析。
    pub fn is_current(&self) -> bool {
        self.version == beats::VERSION
    }

    /// 這一段是不是都看過了，不管用的是哪一版的方法。各種格式算出來的長度會差一點點，不能計較。
    pub fn has(&self, (start, end): (f64, f64)) -> bool {
        self.covers.0 <= start + 0.1 && end <= self.covers.1 + 0.1
    }

    /// 這一段是不是都用現在的方法分析過了。
    pub fn is_known(&self, range: (f64, f64)) -> bool {
        self.is_current() && self.has(range)
    }

    pub(crate) fn read(value: &Value) -> Option<Self> {
        Some(Self {
            bpm: number(&value["bpm"], 1.0, 1000.0)?,
            beats: Arc::new(beat_times(&value["beats"])?),
            covers: range(&value["covers"])?,
            // 以前沒有記，當時是第 1 版。
            version: whole(&value["beats_version"], 0, u32::MAX).unwrap_or(1),
        })
    }

    /// 寫進 value；還沒分析就留空。
    pub(crate) fn describe(pulse: Option<&Self>, value: &mut Value) {
        value["bpm"] = json!(pulse.map(|pulse| pulse.bpm));
        value["beats"] = json!(pulse.map_or(&[][..], |pulse| &pulse.beats));
        value["covers"] = json!(pulse.map(|pulse| [pulse.covers.0, pulse.covers.1]));
        value["beats_version"] = json!(pulse.map(|pulse| pulse.version));
    }
}

/// 音樂軌上的一段。用的是完整的原始音源，之後要拉長或換一段都可以。
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub title: String,
    pub path: PathBuf,
    /// 使用的段落，在原始音源中的起訖秒數。起訖相同代表還不知道多長（舊專案），要讀過檔案才能使用。
    pub range: (f64, f64),
    /// 整首的秒數；None 是還沒讀過。
    pub length: Option<f64>,
    /// 從影片的第幾秒開始。
    pub at: f64,
    pub track: u32,
    /// 音量倍率。
    pub volume: f64,
    /// 暫時不出聲，音量留著。照片仍然可以跟著它的拍子換。
    pub mute: bool,
    /// 要不要淡入淡出；關閉時秒數留著。真正用到的秒數看 [`Self::fading`]。
    pub fade_on: bool,
    /// 淡入與淡出的秒數。
    pub fade: (f64, f64),
    /// 照片要不要跟著它的拍子換。
    pub leads: bool,
    /// 指定的 BPM；0 是自動。
    pub bpm_hint: f64,
    /// None 是還沒分析。
    pub pulse: Option<Pulse>,
}

impl Sound {
    /// 放在影片開頭的一段。
    pub fn new(title: String, path: PathBuf, range: (f64, f64)) -> Self {
        Self {
            title,
            path,
            range,
            length: None,
            at: 0.0,
            track: 0,
            volume: 1.0,
            mute: false,
            fade_on: false,
            fade: (0.0, 0.0),
            leads: true,
            bpm_hint: 0.0,
            pulse: None,
        }
    }

    /// 長度，也就是在軌道上佔的秒數。
    pub fn seconds(&self) -> f64 {
        self.range.1 - self.range.0
    }

    /// 在影片中結束的時刻。
    pub fn end(&self) -> f64 {
        self.at + self.seconds()
    }

    /// 實際的淡入與淡出秒數；關閉時都是 0。
    pub fn fading(&self) -> (f64, f64) {
        if self.fade_on { self.fade } else { (0.0, 0.0) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub setup: Setup,
    pub shots: Vec<Shot>,
    pub layers: Vec<Layer>,
    pub sounds: Vec<Sound>,
}

impl Project {
    /// 用到的檔案；同一個檔案用了好幾次就會出現好幾次。
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        let shots = self.shots.iter().map(|shot| &shot.path);
        let layers = self.layers.iter().map(|layer| &layer.path);
        shots.chain(layers).chain(self.sounds.iter().map(|sound| &sound.path))
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        let shots = self.shots.iter_mut().map(|shot| &mut shot.path);
        let layers = self.layers.iter_mut().map(|layer| &mut layer.path);
        shots.chain(layers).chain(self.sounds.iter_mut().map(|sound| &mut sound.path))
    }
}

/// 開啟的結果。
#[derive(Debug)]
pub struct Opened {
    pub project: Project,
    /// 找不到而略過的素材。
    pub missing: Vec<String>,
    /// 放在素材資料夾外面的檔案數；原始檔案一搬走就會找不到。
    pub outside: usize,
}

/// 素材資料夾：`foo.mbproj` 旁邊的 `foo_assets`。
pub fn assets_folder(path: &Path) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push("_assets");
    path.with_file_name(name)
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- 檢查內容

/// 夾在合理範圍內的數字；不是數字就是 None。
pub(crate) fn number(value: &Value, low: f64, high: f64) -> Option<f64> {
    value.as_f64().map(|number| number.clamp(low, high))
}

pub(crate) fn whole(value: &Value, low: u32, high: u32) -> Option<u32> {
    number(value, low.into(), high.into()).map(|number| number as u32)
}

pub(crate) fn text(value: &Value, limit: usize) -> Option<String> {
    value.as_str().map(|text| text.chars().take(limit).collect())
}

fn flag(value: &Value, standard: bool) -> bool {
    value.as_bool().unwrap_or(standard)
}

/// 歌曲裡的時間，以秒計。
pub(crate) fn second(value: &Value) -> Option<f64> {
    number(value, 0.0, 86400.0)
}

/// 起訖秒數；順序不對就是 None。
fn range(value: &Value) -> Option<(f64, f64)> {
    match value.as_array().map(Vec::as_slice) {
        Some([start, end]) => second(start).zip(second(end)).filter(|(start, end)| start < end),
        _ => None,
    }
}

/// 音量倍率。
fn volume(value: &Value, standard: f64) -> f64 {
    number(value, 0.0, MAX_VOLUME).unwrap_or(standard)
}

fn named(value: &Value, path: &Path) -> String {
    text(value, 255).filter(|name| !name.is_empty()).unwrap_or_else(|| file_name(path))
}

/// 遞增的拍點；空的或順序不對就是 None。
fn beat_times(value: &Value) -> Option<Vec<f64>> {
    let beats: Vec<f64> = value.as_array()?.iter().take(200_000).map(second).collect::<Option<_>>()?;
    (!beats.is_empty() && beats.is_sorted()).then_some(beats)
}

/// 指定的 BPM；0 是自動。
pub(crate) fn bpm_hint(value: &Value) -> f64 {
    number(&value["bpm_hint"], 0.0, 400.0).unwrap_or(0.0)
}

/// 存下來的拍點。缺了任何一項或順序不對就不採用，之後重新分析。
pub(crate) fn analysis(value: &Value) -> Option<Analysis> {
    Some(Analysis {
        beats: beat_times(&value["beats"])?,
        duration: second(&value["duration"]).filter(|&duration| duration > 0.0)?,
        bpm: number(&value["bpm"], 1.0, 1000.0)?,
    })
}

fn pick<T: Copy>(value: &Value, options: &[(&str, T)], standard: T) -> T {
    options.iter().find(|(name, _)| value == name).map_or(standard, |&(_, option)| option)
}

fn name_of<T: PartialEq>(value: T, options: &[(&'static str, T)]) -> &'static str {
    options.iter().find(|(_, option)| *option == value).map_or("", |(name, _)| name)
}

fn color(value: &Value) -> Option<[u8; 3]> {
    let digits = value.as_str()?.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let [_, red, green, blue] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([red, green, blue])
}

fn style(value: &Value, standard: Style) -> Style {
    Style {
        on: flag(&value["on"], standard.on),
        font: text(&value["font"], 100).unwrap_or_default(),
        size: number(&value["size"], 1.0, 40.0).unwrap_or(standard.size),
        color: color(&value["color"]).unwrap_or(standard.color),
        bold: flag(&value["bold"], standard.bold),
        x: number(&value["x"], 0.0, 1.0).unwrap_or(standard.x),
        y: number(&value["y"], 0.0, 1.0).unwrap_or(standard.y),
    }
}

/// 第 4 版以前只有一個標題，固定從頭開始顯示；沒有打字就當作沒有。
fn titles(value: &Value) -> Vec<Title> {
    let read = |value: &Value, on| {
        let standard = Title::default();
        Title {
            style: style(value, Style { on, ..standard.style }),
            text: text(&value["text"], 500).unwrap_or_default(),
            at: second(&value["at"]).unwrap_or(0.0),
            seconds: number(&value["secs"], 0.0, 86400.0).unwrap_or(standard.seconds),
        }
    };
    match value["titles"].as_array() {
        Some(titles) => titles.iter().filter(|title| title.is_object()).map(|title| read(title, true)).collect(),
        None => Some(read(&value["title"], false)).filter(|title| !title.text.trim().is_empty()).into_iter().collect(),
    }
}

impl Setup {
    fn read(output: &Value, plan: &Value) -> Self {
        let standard = Self::default();
        let target = match output["target_frac"].as_array().map(Vec::as_slice) {
            Some([x, y, radius]) => {
                let part = |value| number(value, -10.0, 10.0);
                match (part(x), part(y), part(radius)) {
                    (Some(x), Some(y), Some(radius)) if radius > 0.001 => Circle { x, y, radius },
                    _ => standard.target,
                }
            }
            _ => standard.target,
        };
        // 編碼器只接受偶數的寬高。
        let side = |value: &Value, standard| whole(value, 64, 7680).map_or(standard, |side| side & !1);
        let date = &output["texts"]["date"];
        let (effects, fade) = (&plan["fx"], &plan["fade"]);
        let transition = pick(&effects["trans"], &TRANSITIONS, standard.effects.transition);
        Self {
            target,
            canvas: Size {
                width: side(&output["w"], standard.canvas.width),
                height: side(&output["h"], standard.canvas.height),
            },
            fill: pick(&output["fill"], &FILLS, standard.fill),
            fps: whole(&output["fps"], 10, 60).unwrap_or(standard.fps),
            crf: whole(&output["crf"], 0, 51).unwrap_or(standard.crf),
            uniform: plan["mode"].as_f64() == Some(1.0),
            beat_track: whole(&plan["beat_track"], 0, MAX_TRACK),
            beats_per_photo: whole(&plan["beats_per_image"], 1, 32).unwrap_or(standard.beats_per_photo),
            offset: whole(&plan["offset"], 0, 512).unwrap_or(standard.offset),
            fit: flag(&plan["fit"], standard.fit),
            fill_audio: flag(&plan["fill_audio"], standard.fill_audio),
            step: number(&plan["step"], 0.05, 10.0).unwrap_or(standard.step),
            effects: Effects {
                on: flag(&effects["on"], false),
                zoom: number(&effects["zoom"], 0.0, 30.0).unwrap_or(standard.effects.zoom),
                flash: number(&effects["flash"], 0.0, 80.0).unwrap_or(standard.effects.flash),
                trigger: pick(&effects["when"], &TRIGGERS, standard.effects.trigger),
                transition_on: flag(
                    &effects["trans_on"],
                    flag(&effects["on"], false) && transition != Transition::None,
                ),
                transition,
                transition_seconds: number(&effects["trans_len"], 0.03, 2.0)
                    .unwrap_or(standard.effects.transition_seconds),
            },
            fade_on: flag(&fade["on"], false),
            fade: (
                number(&fade["in"], 0.0, 20.0).unwrap_or(standard.fade.0),
                number(&fade["out"], 0.0, 20.0).unwrap_or(standard.fade.1),
            ),
            texts: Texts {
                titles: titles(&output["texts"]),
                date: style(date, standard.texts.date),
                date_format: text(&date["format"], 100).unwrap_or(standard.texts.date_format),
            },
        }
    }

    fn output(&self) -> Value {
        let style = |style: &Style| {
            let [red, green, blue] = style.color;
            json!({
                "on": style.on,
                "font": style.font,
                "size": style.size,
                "color": format!("#{red:02x}{green:02x}{blue:02x}"),
                "bold": style.bold,
                "x": style.x,
                "y": style.y,
            })
        };
        let title = |title: &Title| {
            let mut value = style(&title.style);
            value["text"] = json!(title.text);
            value["at"] = json!(title.at);
            value["secs"] = json!(title.seconds);
            value
        };
        let titles: Vec<_> = self.texts.titles.iter().map(title).collect();
        let mut date = style(&self.texts.date);
        date["format"] = json!(self.texts.date_format);
        json!({
            "w": self.canvas.width,
            "h": self.canvas.height,
            "fill": name_of(self.fill, &FILLS),
            "fps": self.fps,
            "crf": self.crf,
            "target_frac": [self.target.x, self.target.y, self.target.radius],
            "texts": { "titles": titles, "date": date },
        })
    }

    fn plan(&self) -> Value {
        json!({
            "mode": u8::from(self.uniform),
            "beat_track": self.beat_track,
            "beats_per_image": self.beats_per_photo,
            "offset": self.offset,
            "step": self.step,
            "fit": self.fit,
            "fill_audio": self.fill_audio,
            "fx": {
                "on": self.effects.on,
                "zoom": self.effects.zoom,
                "flash": self.effects.flash,
                "when": name_of(self.effects.trigger, &TRIGGERS),
                "trans_on": self.effects.transition_on,
                "trans": name_of(self.effects.transition, &TRANSITIONS),
                "trans_len": self.effects.transition_seconds,
            },
            "fade": { "on": self.fade_on, "in": self.fade.0, "out": self.fade.1 },
        })
    }
}

impl Footage {
    fn read(value: &Value) -> Self {
        let length = second(&value["length"]).unwrap_or(0.0);
        let volume = volume(&value["volume"], 0.0);
        // 第 5 版以前沒有靜音，關掉就是把音量設成 0。
        let old = value["mute"].as_bool().is_none() && volume <= 0.0;
        Self {
            start: second(&value["start"]).unwrap_or(0.0).min(length),
            length,
            volume: if old { 1.0 } else { volume },
            mute: old || flag(&value["mute"], false),
        }
    }

    fn describe(&self) -> Value {
        json!({ "start": self.start, "length": self.length, "volume": self.volume, "mute": self.mute })
    }
}

/// 主體圓；不合理就當作沒偵測過。
fn found(value: &Value) -> Option<Found> {
    let part = |key: &str| number(&value[key], -1e6, 1e6);
    let circle = Circle { x: part("cx")?, y: part("cy")?, radius: part("r").filter(|&radius| radius >= 1.0)? };
    let methods = [Method::Clicked, Method::Manual];
    Some(Found {
        circle,
        method: methods.into_iter().find(|method| value["method"] == method.name()).unwrap_or(Method::Scored),
        confidence: number(&value["conf"], 0.0, 1.0).unwrap_or(0.0),
    })
}

/// 片段在主畫面上停幾拍；0 是沒有指定。
fn hold(value: &Value) -> u32 {
    whole(&value["beats"], 0, MAX_HOLD).unwrap_or(0)
}

/// 片段在主畫面上直接指定的秒數。
fn seconds(value: &Value) -> Option<f64> {
    number(&value["secs"], 0.05, 86400.0)
}

/// 主體圓、停留多久與要不要整張放進畫面，主畫面的片段和子畫面記著的都這樣寫。
fn describe_stay(found: Option<Found>, hold: u32, seconds: Option<f64>, whole: bool) -> Value {
    let circle = found.map(|found| found.circle);
    json!({
        "cx": circle.map(|circle| circle.x),
        "cy": circle.map(|circle| circle.y),
        "r": circle.map(|circle| circle.radius),
        "method": found.map_or("", |found| found.method.name()),
        "conf": found.map_or(0.0, |found| found.confidence),
        "beats": (hold > 0).then_some(hold),
        "secs": seconds,
        "whole": whole,
    })
}

impl Shot {
    fn read(value: &Value, path: PathBuf) -> Self {
        Self {
            name: named(&value["name"], &path),
            footage: video::is_video(&path).then(|| Footage::read(&value["video"])),
            path,
            found: found(value),
            hold: hold(value),
            seconds: seconds(value),
            whole: flag(&value["whole"], false),
            skip: flag(&value["skip"], false),
        }
    }

    fn describe(&self) -> Value {
        let mut value = describe_stay(self.found, self.hold, self.seconds, self.whole);
        value["path"] = json!(self.path.to_string_lossy());
        value["name"] = json!(self.name);
        value["skip"] = json!(self.skip);
        value["video"] = json!(self.footage.as_ref().map(Footage::describe));
        value
    }
}

impl Origin {
    /// length 是子畫面現在的長度；沒有記下疊上來時放多久，就當作沒有再裁過。
    fn read(value: &Value, length: f64) -> Option<Self> {
        value.is_object().then(|| Self {
            found: found(value),
            whole: flag(&value["whole"], false),
            hold: hold(value),
            seconds: seconds(value),
            length: number(&value["length"], 0.05, 86400.0).unwrap_or(length),
        })
    }

    fn describe(&self) -> Value {
        let mut value = describe_stay(self.found, self.hold, self.seconds, self.whole);
        value["length"] = json!(self.length);
        value
    }
}

impl Layer {
    fn read(value: &Value, path: PathBuf) -> Self {
        let place = |key: &str| number(&value[key], -2.0, 3.0).unwrap_or(0.5);
        let length = number(&value["length"], 0.05, 86400.0).unwrap_or(2.0);
        Self {
            name: named(&value["name"], &path),
            footage: video::is_video(&path).then(|| Footage::read(&value["video"])),
            path,
            track: whole(&value["track"], 0, MAX_TRACK).unwrap_or(0),
            at: second(&value["at"]).unwrap_or(0.0),
            length,
            x: place("x"),
            y: place("y"),
            width: number(&value["w"], 0.01, 10.0).unwrap_or(0.6),
            origin: Origin::read(&value["main"], length),
        }
    }

    fn describe(&self) -> Value {
        json!({
            "path": self.path.to_string_lossy(),
            "name": self.name,
            "video": self.footage.as_ref().map(Footage::describe),
            "track": self.track,
            "at": self.at,
            "length": self.length,
            "x": self.x,
            "y": self.y,
            "w": self.width,
            "main": self.origin.as_ref().map(Origin::describe),
        })
    }
}

impl Sound {
    fn read(value: &Value, path: PathBuf) -> Self {
        let title = text(&value["title"], 500).filter(|title| !title.is_empty()).unwrap_or_else(|| file_name(&path));
        let fade = |index: usize| number(&value["fade"][index], 0.0, 60.0).unwrap_or(0.0);
        let fade = (fade(0), fade(1));
        Self {
            length: second(&value["length"]).filter(|&length| length > 0.0),
            at: second(&value["at"]).unwrap_or(0.0),
            track: whole(&value["track"], 0, MAX_TRACK).unwrap_or(0),
            volume: volume(&value["volume"], 1.0),
            mute: flag(&value["mute"], false),
            // 第 5 版沒有開關，有秒數就是有淡化。
            fade_on: flag(&value["fade_on"], fade != (0.0, 0.0)),
            fade,
            leads: flag(&value["leads"], true),
            bpm_hint: bpm_hint(value),
            pulse: Pulse::read(value),
            ..Self::new(title, path, range(&value["sel"]).unwrap_or_default())
        }
    }

    /// 第 4 版以前唯一的音樂：剪好的片段 clip 與它的完整音源 source，拍點以片段計時。
    /// 有完整的音源就改用它；兩個都找不到是 None。
    fn read_clip(value: &Value, clip: Option<PathBuf>, source: Option<PathBuf>) -> Option<Self> {
        let analysis = analysis(value);
        let (path, range, length) = match source.zip(range(&value["sel"])) {
            Some((source, range)) => (source, range, None),
            None => {
                let length = analysis.as_ref().map(|analysis| analysis.duration);
                (clip?, (0.0, length.unwrap_or(0.0)), length)
            }
        };
        let label = text(&value["label"], 500).unwrap_or_default();
        // 名稱後面可能接著「  [起點 → 終點]」。
        let title = label.rsplit_once("  [").map_or(label.as_str(), |(title, _)| title).trim();
        let title = if title.is_empty() {
            path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
        } else {
            title.to_owned()
        };
        Some(Self {
            length,
            bpm_hint: bpm_hint(value),
            pulse: analysis.map(|analysis| Pulse {
                bpm: analysis.bpm,
                beats: Arc::new(analysis.beats.iter().map(|beat| beat + range.0).collect()),
                covers: range,
                version: 1,
            }),
            ..Self::new(title, path, range)
        })
    }

    fn describe(&self) -> Value {
        let mut value = json!({
            "path": self.path.to_string_lossy(),
            "title": self.title,
            "sel": [self.range.0, self.range.1],
            "length": self.length,
            "at": self.at,
            "track": self.track,
            "volume": self.volume,
            "mute": self.mute,
            "fade_on": self.fade_on,
            "fade": [self.fade.0, self.fade.1],
            "leads": self.leads,
            "bpm_hint": self.bpm_hint,
        });
        Pulse::describe(self.pulse.as_ref(), &mut value);
        value
    }
}

impl Project {
    /// 專案檔的內容，但不含素材在專案旁邊的位置。
    pub fn describe(&self) -> Value {
        json!({
            "output": self.setup.output(),
            "plan": self.setup.plan(),
            "photos": self.shots.iter().map(Shot::describe).collect::<Vec<_>>(),
            "layers": self.layers.iter().map(Layer::describe).collect::<Vec<_>>(),
            "music": self.sounds.iter().map(Sound::describe).collect::<Vec<_>>(),
        })
    }
}

// ---------------------------------------------------------------- 開啟

fn read(path: &Path) -> Result<Value, String> {
    let describe = |error: std::io::Error| format!("無法開啟專案檔：{error}");
    let file = File::open(path).map_err(describe)?;
    if file.metadata().map_err(describe)?.len() > MAX_FILE {
        return Err("專案檔大得不合理，可能已經損壞".into());
    }
    let mut data = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut data).map_err(describe)?;
    let project: Value = serde_json::from_slice(&data).map_err(|_| "專案檔損壞，讀不出內容")?;
    if project["format"] != FORMAT {
        return Err("這不是 MirrorBeat 的專案檔".into());
    }
    if project["version"].as_f64().is_some_and(|version| version.trunc() > f64::from(VERSION)) {
        return Err("這個專案檔由較新的版本存成，請先更新程式".into());
    }
    Ok(project)
}

/// 專案資料夾裡的相對路徑。任何平台都用同一套規則檢查，兩種斜線都認得；跳得出資料夾的一律不要。
fn inside(base: &Path, relative: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = relative.split(['/', '\\']).collect();
    let safe = |part: &&str| !part.trim_matches(['.', ' ']).is_empty() && !part.contains(':');
    parts.iter().all(safe).then(|| base.join(parts.iter().collect::<PathBuf>()))
}

/// 專案檔裡的絕對路徑能不能碰。
///
/// 光是檢查 `\\主機\分享` 存不存在，Windows 就會向對方送出登入憑證，
/// 所以只有專案本身就放在同一台主機上時才接受網路路徑。
fn is_trusted(path: &str, base: &Path) -> bool {
    let host = |path: &str| {
        let path = path.replace('/', "\\");
        path.strip_prefix(r"\\").map(|rest| rest.split('\\').next().unwrap_or_default().to_lowercase())
    };
    match host(path) {
        None => true,
        Some(name) => !matches!(name.as_str(), "" | "?" | ".") && host(&base.to_string_lossy()) == Some(name),
    }
}

/// 專案檔所在的資料夾。
struct Base<'a> {
    folder: &'a Path,
    /// 是本程式自己寫的，不是別人給的。
    own: bool,
}

/// 打包的副本優先，沒有才用存檔當下的位置。只接受指定的副檔名，
/// 專案檔才不能把別的私人檔案夾帶進之後的存檔。
fn resolve(relative: &Value, original: &Value, base: &Base, allowed: &[&str]) -> Option<PathBuf> {
    let packed = relative.as_str().and_then(|relative| inside(base.folder, relative));
    let trusted = |path: &&str| base.own || is_trusted(path, base.folder);
    let original = original.as_str().filter(trusted).map(PathBuf::from);
    packed
        .into_iter()
        .chain(original.filter(|path| path.is_absolute()))
        .find(|path| has_extension(path, allowed) && path.is_file())
}

/// 讀出專案。數值都已夾在程式接受的範圍內，路徑都是實際存在的檔案。
pub fn load(path: &Path) -> Result<Opened, String> {
    open(path, false)
}

/// 讀出自動備份。備份只會由本程式寫在使用者自己的資料夾裡；照片放在網路磁碟機上時也要找得回來。
pub(crate) fn load_backup(path: &Path) -> Result<Opened, String> {
    open(path, true)
}

fn open(path: &Path, own: bool) -> Result<Opened, String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    let folder = path.parent().ok_or("專案檔的位置不正確")?;
    let base = &Base { folder, own };
    let data = read(&path)?;
    let mut missing = Vec::new();
    // 找出一種素材；不見的記下來，其他照常開啟。
    let mut entries = |key: &str, allowed: &[&str]| -> Vec<(&Value, PathBuf)> {
        let entries = data[key].as_array().into_iter().flatten().filter(|entry| entry.is_object());
        entries
            .filter_map(|entry| {
                let found = resolve(&entry["rel"], &entry["path"], base, allowed);
                if found.is_none() {
                    missing.push(described(entry));
                }
                Some((entry, found?))
            })
            .collect()
    };
    let pictures = [&photo::EXTENSIONS[..], &video::EXTENSIONS].concat();
    let shots = entries("photos", &pictures).into_iter().map(|(entry, path)| Shot::read(entry, path)).collect();
    let layers = entries("layers", &pictures).into_iter().map(|(entry, path)| Layer::read(entry, path)).collect();
    let sounds = entries("music", &audio::EXTENSIONS).into_iter().map(|(entry, path)| Sound::read(entry, path));
    let mut sounds: Vec<Sound> = sounds.collect();
    let clip = &data["audio"];
    if clip.is_object() && data["music"].is_null() {
        let find = |relative, path| resolve(&clip[relative], &clip[path], base, &audio::EXTENSIONS);
        match Sound::read_clip(clip, find("rel", "path"), find("source_rel", "source")) {
            Some(sound) => sounds.push(sound),
            None => missing.push(described(clip)),
        }
    }
    let mut setup = Setup::read(&data["output"], &data["plan"]);
    // 指定的那一軌沒有音樂（例如檔案不見了），就用其他的，不能讓照片突然都不對拍。
    setup.beat_track = setup.beat_track.filter(|&track| sounds.iter().any(|sound| sound.track == track));
    let project = Project {
        setup,
        shots,
        layers,
        sounds,
    };
    let folder = assets_folder(&path);
    let outside: HashSet<_> = project.files().filter(|path| !path.starts_with(&folder)).collect();
    Ok(Opened {
        outside: outside.len(),
        project,
        missing,
    })
}

/// 找不到素材時給使用者看的位置。
fn described(entry: &Value) -> String {
    let name = text(&entry["path"], 500).or_else(|| text(&entry["rel"], 500));
    name.filter(|name| !name.is_empty()).unwrap_or_else(|| "?".into())
}

// ---------------------------------------------------------------- 存檔

/// 存檔的方式。
pub struct Saving<'a> {
    /// 要不要把這個素材複製到專案旁邊。
    pub copy: &'a dyn Fn(&Path) -> bool,
    /// 復原紀錄還用得到的檔案，這次先不清掉。
    pub keep: &'a HashSet<PathBuf>,
    /// 上次存檔時，各個素材複製到哪裡。
    pub known: &'a HashMap<PathBuf, PathBuf>,
    pub cancel: &'a AtomicBool,
    /// 已處理的素材數、總數與檔名。
    pub report: &'a dyn Fn(usize, usize, &str),
}

#[derive(Debug)]
pub struct Saved {
    /// 各個素材在專案旁邊的副本，下次存檔時交回來就不必重新比對。
    pub copies: HashMap<PathBuf, PathBuf>,
    /// 這次複製的位元組數。
    pub copied: u64,
    /// 已經找不到、只留下路徑的素材。
    pub missing: Vec<String>,
}

/// 去掉打包時加上的四位數序號。
fn unnumbered(name: &str) -> Option<&str> {
    let (number, rest) = name.split_at_checked(5)?;
    let digits = number.strip_suffix('_')?;
    (digits.bytes().all(|digit| digit.is_ascii_digit()) && !rest.is_empty()).then_some(rest)
}

/// 是不是打包時由本程式命名的檔案。資料夾剛好同名時，裡面可能有使用者自己的東西。
fn is_ours(name: &str) -> bool {
    let word = |text: &str| !text.is_empty() && text.chars().all(|letter| letter.is_alphanumeric() || letter == '_');
    unnumbered(name).is_some()
        || matches!(name.split_once('.'), Some(("audio" | "source", extension)) if word(extension))
}

struct Existing {
    name: String,
    size: u64,
    modified: Option<SystemTime>,
}

struct Packer<'a> {
    base: PathBuf,
    folder: PathBuf,
    options: &'a Saving<'a>,
    /// 存檔前就在素材資料夾裡、由本程式命名的檔案。
    existing: Vec<Existing>,
    /// 這次用到的檔名，一律小寫。
    used: HashSet<String>,
    /// 這次放好的素材。同一個檔案可以在軌道上出現好幾次，只存一份。
    placed: HashMap<PathBuf, Value>,
    made: Vec<PathBuf>,
    total: usize,
    done: usize,
    saved: Saved,
}

impl<'a> Packer<'a> {
    fn new(path: &Path, total: usize, options: &'a Saving<'a>) -> Self {
        let folder = assets_folder(path);
        let existing = fs::read_dir(&folder).into_iter().flatten().flatten().filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            // 不跟著連結走，所以只看項目本身的資料。
            let metadata = entry.metadata().ok().filter(|metadata| metadata.is_file() && is_ours(&name))?;
            Some(Existing {
                name,
                size: metadata.len(),
                modified: metadata.modified().ok(),
            })
        });
        Self {
            base: path.parent().unwrap_or(path).to_owned(),
            existing: existing.collect(),
            folder,
            options,
            used: HashSet::new(),
            placed: HashMap::new(),
            made: Vec::new(),
            total,
            done: 0,
            saved: Saved {
                copies: HashMap::new(),
                copied: 0,
                missing: Vec::new(),
            },
        }
    }

    /// 放好一個素材，回傳要寫進專案檔的相對路徑。index 是新檔名的序號，stem 是序號後面的名稱。
    fn place(&mut self, source: &Path, index: usize, stem: &str) -> Result<Value, String> {
        if let Some(place) = self.placed.get(source) {
            return Ok(place.clone());
        }
        let place = self.copy(source, index, stem)?;
        self.placed.insert(source.to_owned(), place.clone());
        Ok(place)
    }

    fn copy(&mut self, source: &Path, index: usize, stem: &str) -> Result<Value, String> {
        if self.options.cancel.load(Ordering::Relaxed) {
            return Err(crate::CANCELLED.into());
        }
        (self.options.report)(self.done, self.total, &file_name(source));
        self.done += 1;
        let Some(metadata) = fs::metadata(source).ok().filter(fs::Metadata::is_file) else {
            self.saved.missing.push(source.display().to_string());
            return Ok(self.relative(source));
        };
        // 已經在素材資料夾裡的檔案沿用原本的檔名。若依新的順序改名，會蓋掉另一張同名的照片。
        if self.owns(source) {
            return Ok(self.claim(&file_name(source)));
        }
        if !(self.options.copy)(source) {
            return Ok(self.relative(source));
        }
        let extension = source.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let plain = format!("{}.{extension}", plain_stem(stem));
        let name = match self.find_copy(source, &plain, &metadata) {
            Some(name) => name,
            None => self.add(source, &plain, index)?,
        };
        let relative = self.claim(&name);
        self.saved.copies.insert(source.to_owned(), self.folder.join(name));
        Ok(relative)
    }

    /// 這個檔案是不是就在素材資料夾裡。
    fn owns(&self, path: &Path) -> bool {
        let same = |folder: &Path| {
            folder.canonicalize().is_ok_and(|folder| self.folder.canonicalize().is_ok_and(|own| own == folder))
        };
        path.parent().is_some_and(|folder| folder == self.folder || same(folder))
    }

    fn claim(&mut self, name: &str) -> Value {
        self.used.insert(name.to_lowercase());
        json!(format!("{}/{name}", file_name(&self.folder)))
    }

    /// 沒有複製的素材，放在專案資料夾裡面時仍然記下相對位置。
    fn relative(&self, source: &Path) -> Value {
        let parts = source.strip_prefix(&self.base).ok();
        let parts = parts.map(|path| path.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>());
        parts.map_or(Value::Null, |parts| json!(parts.join("/")))
    }

    /// 之前存檔時複製好的那一份。
    fn find_copy(&self, source: &Path, plain: &str, metadata: &fs::Metadata) -> Option<String> {
        let modified = metadata.modified().ok();
        // FAT 的時間只準到兩秒。
        let close = |other: Option<SystemTime>| match (modified, other) {
            (Some(first), Some(second)) => {
                let apart = first.duration_since(second).unwrap_or_else(|error| error.duration());
                apart <= Duration::from_secs(2)
            }
            _ => false,
        };
        let known = self.options.known.get(source).filter(|copy| self.owns(copy)).map(|copy| file_name(copy));
        let same = |file: &&Existing| match &known {
            Some(name) => *name == file.name,
            // 不同資料夾可能有檔名、大小和時間都一樣的照片，沒有紀錄可查時就比對內容。
            None => {
                unnumbered(&file.name).unwrap_or(&file.name).eq_ignore_ascii_case(plain)
                    && files::same_content(source, &self.folder.join(&file.name), self.options.cancel)
            }
        };
        self.existing
            .iter()
            .filter(|file| file.size == metadata.len() && close(file.modified))
            .filter(|file| !self.used.contains(&file.name.to_lowercase()))
            .find(same)
            .map(|file| file.name.clone())
    }

    fn add(&mut self, source: &Path, plain: &str, index: usize) -> Result<String, String> {
        fs::create_dir_all(&self.folder).map_err(|error| format!("無法建立素材資料夾：{error}"))?;
        let start = index.min(9999);
        let name = (start..10_000)
            .chain(1..start)
            .map(|number| format!("{number:04}_{plain}"))
            .find(|name| {
                !self.used.contains(&name.to_lowercase()) && fs::symlink_metadata(self.folder.join(name)).is_err()
            })
            .ok_or("素材資料夾裡的檔案太多")?;
        let target = self.folder.join(&name);
        self.saved.copied += files::copy(source, &target, self.options.cancel)?;
        self.made.push(target);
        Ok(name)
    }

    fn pack(&mut self, project: &Project) -> Result<Value, String> {
        let mut data = project.describe();
        data["format"] = json!(FORMAT);
        data["version"] = json!(VERSION);
        data["saved"] = json!(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string());
        let stem = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let shots = project.shots.iter().map(|shot| (&shot.path, stem(&shot.path)));
        let layers = project.layers.iter().map(|layer| (&layer.path, stem(&layer.path)));
        let sounds = project.sounds.iter().map(|sound| (&sound.path, sound.title.clone()));
        let mut number = 1;
        for (key, files) in [
            ("photos", shots.collect::<Vec<_>>()),
            ("layers", layers.collect()),
            ("music", sounds.collect()),
        ] {
            for (index, (path, stem)) in files.into_iter().enumerate() {
                data[key][index]["rel"] = self.place(path, number, &stem)?;
                number += 1;
            }
        }
        data["bundled"] = json!(self.saved.missing.is_empty() && self.used.len() >= self.total);
        Ok(data)
    }

    /// 清掉以前打包、現在用不到的素材，資料夾才不會一直變大。
    fn sweep(&self) {
        let kept = self.options.keep.iter().filter(|path| self.owns(path)).map(|path| file_name(path).to_lowercase());
        let needed: HashSet<String> = kept.chain(self.used.iter().cloned()).collect();
        for file in &self.existing {
            if !needed.contains(&file.name.to_lowercase()) {
                let _ = fs::remove_file(self.folder.join(&file.name));
            }
        }
    }

    /// 沒有存成，把這次複製的收回去。
    fn undo(&self) {
        for path in &self.made {
            let _ = fs::remove_file(path);
        }
        if !self.made.is_empty() {
            let _ = fs::remove_dir(&self.folder); // 空的才刪得掉。
        }
    }
}

/// 可以當檔名的部分。曲名可能很長，也可能有檔名不能用的符號。
fn plain_stem(name: &str) -> String {
    let allowed = |letter: &char| !letter.is_control() && !r#"<>:"/\|?*"#.contains(*letter);
    let stem: String = name.chars().filter(allowed).take(100).collect();
    let stem = unnumbered(&stem).unwrap_or(&stem).trim();
    if stem.is_empty() { "file".into() } else { stem.into() }
}

/// 存檔並把素材複製到旁邊。失敗或取消時，原本的專案檔和素材都維持原樣。
pub fn save(project: &Project, path: &Path, options: &Saving) -> Result<Saved, String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    let files: HashSet<_> = project.files().collect();
    // 位置上原本就是專案檔，旁邊的資料夾才確定是它的；否則可能只是剛好同名。
    let replacing = read(&path).is_ok();
    let mut packer = Packer::new(&path, files.len(), options);
    let result = packer.pack(project).and_then(|data| {
        files::replace(&path, format!("{data:#}").as_bytes()).map_err(|error| format!("無法寫入專案檔：{error}"))
    });
    match result {
        Ok(()) => {
            // 新的專案檔已經寫好才刪舊素材；反過來的話，中途當機會讓舊專案缺檔。
            if replacing {
                packer.sweep();
            }
            Ok(packer.saved)
        }
        Err(error) => {
            packer.undo();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("mirrorbeat_project_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn assets(&self) -> Vec<String> {
            let mut names: Vec<_> =
                fs::read_dir(self.0.join("x_assets")).unwrap().map(|entry| file_name(&entry.unwrap().path())).collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct Session {
        keep: HashSet<PathBuf>,
        known: HashMap<PathBuf, PathBuf>,
        stop: AtomicBool,
    }

    impl Session {
        fn save(&self, project: &Project, path: &Path) -> Result<Saved, String> {
            let options = Saving {
                copy: &|_| true,
                keep: &self.keep,
                known: &self.known,
                cancel: &self.stop,
                report: &|_, _, _| {},
            };
            save(project, path, &options)
        }
    }

    fn project(photos: &[&PathBuf]) -> Project {
        Project {
            shots: photos.iter().map(|path| Shot::new(path.to_path_buf())).collect(),
            ..Default::default()
        }
    }

    fn contents(path: &Path) -> Vec<String> {
        let opened = load(path).unwrap();
        assert!(opened.missing.is_empty(), "{:?}", opened.missing);
        opened.project.shots.iter().map(|shot| fs::read_to_string(&shot.path).unwrap()).collect()
    }

    #[test]
    fn reordering_same_named_photos_keeps_every_photo() {
        let folder = Folder::new("order");
        let (first, second) = (folder.file("甲/同名.jpg", "aaa"), folder.file("乙/同名.jpg", "bbb"));
        let path = folder.0.join("x.mbproj");
        let session = Session::default();
        session.save(&project(&[&first, &second]), &path).unwrap();
        assert_eq!(folder.assets(), ["0001_同名.jpg", "0002_同名.jpg"]);

        // 重新開啟後，素材資料夾裡的檔案就是唯一的來源。
        fs::remove_file(first).unwrap();
        fs::remove_file(second).unwrap();
        let mut opened = load(&path).unwrap().project;
        opened.shots.reverse();
        let saved = session.save(&opened, &path).unwrap();
        assert_eq!((contents(&path), saved.copied), (vec!["bbb".into(), "aaa".into()], 0));
    }

    #[test]
    fn saving_again_in_another_order_never_swaps_lookalikes() {
        // 檔名、大小與時間都一樣，只有內容不同。
        let folder = Folder::new("lookalike");
        let (first, second) = (folder.file("甲/同名.bmp", "aaa"), folder.file("乙/同名.bmp", "bbb"));
        let path = folder.0.join("x.mbproj");
        let mut session = Session::default();
        session.known = session.save(&project(&[&first, &second]), &path).unwrap().copies;
        for known in [session.known.clone(), HashMap::new()] {
            session.known = known;
            for (order, expected) in [([&second, &first], ["bbb", "aaa"]), ([&first, &second], ["aaa", "bbb"])] {
                let saved = session.save(&project(&order), &path).unwrap();
                assert_eq!((contents(&path), saved.copied), (expected.map(String::from).to_vec(), 0));
            }
        }
    }

    #[test]
    fn unused_media_is_removed_unless_undo_still_needs_it() {
        let folder = Folder::new("sweep");
        let photos = ["1.jpg", "2.jpg", "3.jpg"].map(|name| folder.file(name, name));
        let path = folder.0.join("x.mbproj");
        let mut session = Session::default();
        session.save(&project(&photos.each_ref()), &path).unwrap();
        folder.file("x_assets/我的筆記.txt", "x");
        folder.file("x_assets/audio.old.wav", "x");

        let mut opened = load(&path).unwrap().project;
        session.keep.insert(opened.shots[1].path.clone());
        opened.shots.truncate(1);
        session.save(&opened, &path).unwrap();
        assert_eq!(folder.assets(), ["0001_1.jpg", "0002_2.jpg", "audio.old.wav", "我的筆記.txt"]);
        session.keep.clear();
        session.save(&opened, &path).unwrap();
        assert_eq!(folder.assets(), ["0001_1.jpg", "audio.old.wav", "我的筆記.txt"]);
    }

    #[test]
    fn a_folder_with_the_same_name_is_left_alone() {
        let folder = Folder::new("foreign");
        let photo = folder.file("a.jpg", "new");
        folder.file("x_assets/0001_a.jpg", "使用者自己的檔案");
        let path = folder.0.join("x.mbproj");
        Session::default().save(&project(&[&photo]), &path).unwrap();
        assert_eq!(folder.assets(), ["0001_a.jpg", "0002_a.jpg"]);
        assert_eq!(contents(&path), ["new"]);
    }

    #[test]
    fn every_track_is_saved_and_each_file_only_once() {
        let folder = Folder::new("tracks");
        let [photo, video, song] = ["a.jpg", "旅行.mp4", "source.mp3"].map(|name| folder.file(name, name));
        let footage = |start| Some(Footage { start, volume: 0.25, mute: start > 0.0, ..Footage::new(9.5) });
        let shot = |path: &PathBuf| Shot::new(path.clone());
        let sound = |at, range| Sound {
            at,
            length: Some(200.0),
            pulse: Some(Pulse { bpm: 121.5, beats: Arc::new(vec![0.1, 0.6, 1.1]), covers: (0.0, 200.0), version: 1 }),
            ..Sound::new("歌：1/2".into(), song.clone(), range)
        };
        let circle = Circle { x: 40.5, y: 30.25, radius: 12.5 };
        let origin = Origin {
            found: Some(Found { circle, method: Method::Manual, confidence: 1.0 }),
            whole: true,
            hold: 3,
            seconds: Some(1.75),
            length: 2.5,
        };
        let mut project = Project {
            shots: vec![
                Shot { hold: 3, whole: true, ..shot(&photo) },
                Shot { footage: footage(0.0), seconds: Some(1.25), ..shot(&video) },
                Shot { footage: footage(4.0), skip: true, ..shot(&video) },
            ],
            layers: vec![Layer {
                path: photo.clone(),
                name: "a.jpg".into(),
                footage: None,
                track: 2,
                at: 1.5,
                length: 2.0,
                x: 0.25,
                y: 0.75,
                width: 0.4,
                origin: Some(origin),
            }],
            sounds: vec![
                Sound { volume: 0.5, fade_on: true, fade: (1.0, 2.0), ..sound(0.0, (0.0, 30.0)) },
                Sound {
                    track: 1,
                    mute: true,
                    fade: (0.5, 0.0),
                    leads: false,
                    bpm_hint: 60.0,
                    pulse: None,
                    ..sound(28.5, (60.0, 65.0))
                },
            ],
            ..Default::default()
        };
        project.setup.texts.titles = vec![
            Title { text: "片頭".into(), ..Title::default() },
            Title { text: "片尾".into(), at: 12.5, seconds: 0.0, ..Title::default() },
        ];
        let path = folder.0.join("x.mbproj");
        let saved = Session::default().save(&project, &path).unwrap();
        assert_eq!(folder.assets(), ["0001_a.jpg", "0002_旅行.mp4", "0005_歌：12.mp3"]);
        assert_eq!((saved.copies.len(), read(&path).unwrap()["bundled"].as_bool()), (3, Some(true)));

        // 除了檔案換到素材資料夾，其他都一樣。
        let opened = load(&path).unwrap();
        assert!(opened.missing.is_empty() && opened.outside == 0);
        project.files_mut().for_each(|file| *file = saved.copies[file].clone());
        assert_eq!(opened.project, project);
        for lost in [&saved.copies[&video], &video] {
            fs::remove_file(lost).unwrap();
        }
        let broken = load(&path).unwrap();
        assert_eq!((broken.project.shots.len(), broken.missing.len()), (1, 2));
    }

    #[test]
    fn fades_saved_before_they_had_a_switch_stay_on() {
        let folder = Folder::new("fades");
        let song = folder.file("歌.mp3", "歌");
        let path = folder.0.join("x.mbproj");
        let open = |version: u32, entry: Value| {
            let mut music = json!({ "path": song, "sel": [0.0, 9.0] });
            music.as_object_mut().unwrap().extend(entry.as_object().unwrap().clone());
            fs::write(&path, json!({ "format": FORMAT, "version": version, "music": [music] }).to_string()).unwrap();
            let sound = load(&path).unwrap().project.sounds.remove(0);
            (sound.fade_on, sound.fade, sound.fading())
        };
        assert_eq!(open(5, json!({ "fade": [1.0, 2.0] })), (true, (1.0, 2.0), (1.0, 2.0)));
        assert_eq!(open(5, json!({ "fade": [0.0, 0.0] })), (false, (0.0, 0.0), (0.0, 0.0)));
        assert_eq!(open(6, json!({ "fade": [1.0, 2.0], "fade_on": false })), (false, (1.0, 2.0), (0.0, 0.0)));
    }

    #[test]
    fn the_music_and_title_of_an_old_project_become_clips() {
        let folder = Folder::new("old");
        let [clip, song] = ["片段.wav", "整首.mp3"].map(|name| folder.file(name, name));
        let path = folder.0.join("x.mbproj");
        let open = |audio: Value, title: Value| {
            let data = json!({ "format": FORMAT, "version": 4, "audio": audio, "output": { "texts": { "title": title } } });
            fs::write(&path, data.to_string()).unwrap();
            load(&path).unwrap()
        };
        let mut audio = json!({
            "path": clip, "source": song, "label": "歌  [10.00s → 14.00s]", "sel": [10.0, 14.0],
            "bpm": 120.0, "duration": 4.0, "beats": [0.25, 0.75], "bpm_hint": 60.0,
        });
        let project = open(audio.clone(), json!({ "text": "旅行", "secs": 2.5, "x": 0.25 })).project;
        let expected = Sound {
            bpm_hint: 60.0,
            pulse: Some(Pulse { bpm: 120.0, beats: Arc::new(vec![10.25, 10.75]), covers: (10.0, 14.0), version: 1 }),
            ..Sound::new("歌".into(), song.clone(), (10.0, 14.0))
        };
        assert_eq!(project.sounds, [expected]);
        let [title] = &project.setup.texts.titles[..] else { panic!("{:?}", project.setup.texts) };
        assert_eq!((&title.text[..], title.at, title.seconds, title.style.x), ("旅行", 0.0, 2.5, 0.25));
        assert!(!title.style.on, "原本沒有打開就先不顯示");

        // 片段檔不見了，但完整的音源還在。
        audio["path"] = json!(folder.0.join("不見了.wav"));
        let opened = open(audio.clone(), Value::Null);
        assert_eq!((&opened.project.sounds[0].path, opened.missing.len(), opened.outside), (&song, 0, 1));
        assert!(opened.project.setup.texts.titles.is_empty());
        // 沒有完整的音源就用片段；沒有拍點時還不知道多長。
        audio["path"] = json!(clip);
        audio["source"] = Value::Null;
        let sound = open(audio.clone(), Value::Null).project.sounds.remove(0);
        assert_eq!((&sound.path, sound.range, sound.length), (&clip, (0.0, 4.0), Some(4.0)));
        assert_eq!(*sound.pulse.unwrap().beats, [0.25, 0.75]);
        audio["beats"] = json!([]);
        let sound = open(audio.clone(), Value::Null).project.sounds.remove(0);
        assert_eq!((sound.range, sound.length, sound.pulse), ((0.0, 0.0), None, None));
        audio["path"] = json!("不見了.wav");
        assert_eq!(open(audio, Value::Null).missing, ["不見了.wav"]);
    }

    #[test]
    fn the_track_of_the_beats_is_stored() {
        let folder = Folder::new("beat_track");
        let [first, second] = ["一.mp3", "二.mp3"].map(|name| folder.file(name, name));
        let path = folder.0.join("x.mbproj");
        let open = |version: u32, plan: Value| {
            let music = [(&first, 0), (&second, 1)].map(|(song, track)| json!({ "path": song, "sel": [0.0, 9.0], "track": track }));
            fs::write(&path, json!({ "format": FORMAT, "version": version, "plan": plan, "music": music }).to_string()).unwrap();
            load(&path).unwrap().project
        };
        assert_eq!(open(9, json!({})).setup.beat_track, None, "舊專案用全部的音樂");
        for (wrong, expected) in [(json!("x"), None), (json!(7), None), (Value::Null, None), (json!(1), Some(1))] {
            assert_eq!(open(VERSION, json!({ "beat_track": wrong })).setup.beat_track, expected, "{wrong}");
        }
        let project = open(VERSION, json!({ "beat_track": 1 }));
        Session::default().save(&project, &path).unwrap();
        assert_eq!(load(&path).unwrap().project.setup.beat_track, Some(1));
        // 那一軌的檔案不見了，就改用其他的音樂。
        open(VERSION, json!({ "beat_track": 1 }));
        fs::remove_file(&second).unwrap();
        assert_eq!(load(&path).unwrap().project.setup.beat_track, None);
    }

    #[test]
    fn beats_found_by_an_older_method_are_kept_but_outdated() {
        let folder = Folder::new("beats_version");
        let song = folder.file("歌.mp3", "歌");
        let path = folder.0.join("x.mbproj");
        let open = |version: u32, beats_version: Value| {
            let music = json!({
                "path": song, "sel": [0.0, 9.0], "bpm": 120.0, "beats": [0.5, 1.0], "covers": [0.0, 9.0],
                "bpm_hint": 60.0, "beats_version": beats_version,
            });
            fs::write(&path, json!({ "format": FORMAT, "version": version, "music": [music] }).to_string()).unwrap();
            load(&path).unwrap().project
        };
        for project in [open(8, Value::Null), open(9, json!(1)), open(9, json!("x"))] {
            let pulse = project.sounds[0].pulse.as_ref().unwrap();
            assert!(pulse.has((0.0, 9.0)) && !pulse.is_current() && !pulse.is_known((0.0, 9.0)));
            assert_eq!((pulse.beats.len(), project.sounds[0].bpm_hint), (2, 60.0));
        }
        let project = open(9, json!(beats::VERSION));
        assert!(project.sounds[0].pulse.as_ref().unwrap().is_known((0.0, 9.0)));
        // 存檔不能把舊的拍點變成新的。
        let old = open(8, Value::Null);
        Session::default().save(&old, &path).unwrap();
        assert_eq!(load(&path).unwrap().project.sounds[0].pulse, old.sounds[0].pulse);
    }

    #[test]
    fn transitions_of_older_projects_follow_the_shared_switch() {
        let folder = Folder::new("transitions");
        let path = folder.0.join("x.mbproj");
        let open = |version: u32, effects: Value| {
            let data = json!({ "format": FORMAT, "version": version, "plan": { "fx": effects } });
            fs::write(&path, data.to_string()).unwrap();
            load(&path).unwrap().project.setup.effects
        };
        for version in [3, 4, 5, 6] {
            for (on, kind, expected) in [(true, "slide", true), (false, "slide", false), (true, "none", false)] {
                let effects = open(version, json!({ "on": on, "trans": kind }));
                assert_eq!((effects.on, effects.transition_on), (on, expected), "第 {version} 版 {kind}");
            }
        }
        assert_eq!(open(5, json!({ "trans": "slide" })).transition, Transition::Slide, "關著的也記得種類");

        // 新的開關各自存下來。
        let mut project = Project::default();
        let effects = &mut project.setup.effects;
        (effects.transition_on, effects.transition) = (true, Transition::Fade);
        Session::default().save(&project, &path).unwrap();
        assert_eq!(load(&path).unwrap().project, project);
        assert_eq!(read(&path).unwrap()["version"], VERSION);
    }

    #[test]
    fn covers_remember_their_place_on_the_main_track_since_version_8() {
        let folder = Folder::new("origin");
        folder.file("a.mp4", "x");
        let path = folder.0.join("x.mbproj");
        let open = |version: u32, main: Option<Value>| {
            let mut layer = json!({ "rel": "a.mp4", "length": 1.5, "video": { "start": 0.5, "length": 4.0 } });
            if let Some(main) = main {
                layer["main"] = main;
            }
            let data = json!({ "format": FORMAT, "version": version, "layers": [layer] });
            fs::write(&path, data.to_string()).unwrap();
            let layer = load(&path).unwrap().project.layers.remove(0);
            assert_eq!((layer.length, layer.footage.unwrap().start), (1.5, 0.5));
            layer.origin
        };
        // 更早的版本沒有記，一開始就是子畫面的也沒有。
        for version in 1..=7 {
            assert_eq!(open(version, None), None, "第 {version} 版");
        }
        for main in [Value::Null, json!(3), json!("x"), json!([1])] {
            assert_eq!(open(8, Some(main)), None);
        }

        let plain = Origin { found: None, whole: false, hold: 0, seconds: None, length: 1.5 };
        assert_eq!(open(8, Some(json!({}))), Some(plain));
        let wrong = json!({
            "cx": "x", "cy": 1.0, "r": 5.0, "beats": [], "secs": "x", "whole": 1, "length": null,
        });
        assert_eq!(open(8, Some(wrong)), Some(plain));
        assert_eq!(open(8, Some(json!({ "cx": 1.0, "cy": 1.0, "r": 0.5 }))), Some(plain), "圓不合理");

        // 不合理的數值夾在和主畫面片段相同的範圍內。
        let huge = json!({
            "cx": 1e30, "cy": -1e30, "r": 1e30, "conf": 9.0, "method": "manual",
            "beats": 1e30, "secs": -5.0, "whole": true, "length": 1e30,
        });
        let circle = Circle { x: 1e6, y: -1e6, radius: 1e6 };
        let limits = Origin {
            found: Some(Found { circle, method: Method::Manual, confidence: 1.0 }),
            whole: true,
            hold: MAX_HOLD,
            seconds: Some(0.05),
            length: 86400.0,
        };
        assert_eq!(open(8, Some(huge)), Some(limits));

        let data = json!({ "format": FORMAT, "version": VERSION + 1 });
        fs::write(&path, data.to_string()).unwrap();
        assert!(load(&path).unwrap_err().contains("較新的版本"));
    }

    #[test]
    fn silent_videos_of_older_projects_are_muted_at_the_normal_volume() {
        let folder = Folder::new("mute");
        folder.file("a.mp4", "x");
        let path = folder.0.join("x.mbproj");
        let open = |video: Value| {
            let entry = json!({ "rel": "a.mp4", "video": video });
            let data = json!({ "format": FORMAT, "version": 5, "photos": [entry], "layers": [entry] });
            fs::write(&path, data.to_string()).unwrap();
            let project = load(&path).unwrap().project;
            assert_eq!(project.shots[0].footage, project.layers[0].footage);
            project.shots[0].footage.unwrap()
        };
        let read = |footage: Footage| (footage.volume, footage.mute, footage.loudness());
        assert_eq!(read(open(json!({ "length": 4.0, "volume": 0.0 }))), (1.0, true, 0.0));
        assert_eq!(read(open(json!({ "length": 4.0, "volume": 0.5 }))), (0.5, false, 0.5));
        assert_eq!(read(open(json!({ "length": 4.0, "volume": 0.5, "mute": true }))), (0.5, true, 0.0));
        assert_eq!(read(open(json!({ "length": 4.0, "volume": 0.0, "mute": false }))), (0.0, false, 0.0));
        assert!(open(Value::Null).mute);
    }

    #[test]
    fn everything_the_window_allows_survives_saving() {
        let folder = Folder::new("limits");
        let [photo, video, song] = ["a.jpg", "a.mp4", "a.mp3"].map(|name| folder.file(name, name));
        let mut project = project(&[&photo, &video]);
        project.shots[0].hold = MAX_HOLD;
        project.shots[1].footage = Some(Footage { volume: MAX_VOLUME, mute: false, ..Footage::new(3.0) });
        project.sounds = vec![Sound { volume: MAX_VOLUME, ..Sound::new("歌".into(), song, (0.0, 3.0)) }];
        let path = folder.0.join("x.mbproj");
        Session::default().save(&project, &path).unwrap();
        let read = |path: &Path| {
            let Project { shots, sounds, .. } = load(path).unwrap().project;
            (shots[0].hold, shots[1].footage.unwrap().volume, sounds[0].volume)
        };
        assert_eq!(read(&path), (MAX_HOLD, MAX_VOLUME, MAX_VOLUME));

        // 舊版本存的也一樣；不合理的數值仍然夾住。
        let mut data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        data["version"] = json!(5);
        data["photos"][0]["beats"] = json!(200);
        data["music"][0]["volume"] = json!(3.0);
        fs::write(&path, data.to_string()).unwrap();
        assert_eq!(read(&path), (200, MAX_VOLUME, 3.0));
        data["photos"][0]["beats"] = json!(1e30);
        data["photos"][1]["video"]["volume"] = json!(1e30);
        data["music"][0]["volume"] = json!(-1.0);
        fs::write(&path, data.to_string()).unwrap();
        assert_eq!(read(&path), (MAX_HOLD, MAX_VOLUME, 0.0));
    }

    #[test]
    fn a_failed_or_cancelled_save_leaves_the_project_as_it_was() {
        let folder = Folder::new("failure");
        let photos = ["1.jpg", "2.jpg"].map(|name| folder.file(name, name));
        let path = folder.0.join("x.mbproj");
        let session = Session::default();
        session.save(&project(&[&photos[0]]), &path).unwrap();
        let before = fs::read(&path).unwrap();

        session.stop.store(true, Ordering::Relaxed);
        assert_eq!(session.save(&project(&photos.each_ref()), &path).unwrap_err(), crate::CANCELLED);
        session.stop.store(false, Ordering::Relaxed);
        // 暫存檔的位置被資料夾佔住，寫入一定會失敗。
        fs::create_dir(folder.0.join("x.mbproj.tmp")).unwrap();
        assert!(session.save(&project(&[&photos[1]]), &path).is_err());
        assert_eq!((fs::read(&path).unwrap(), folder.assets()), (before, vec!["0001_1.jpg".into()]));

        let other = folder.0.join("y.mbproj");
        fs::create_dir(folder.0.join("y.mbproj.tmp")).unwrap();
        assert!(session.save(&project(&photos.each_ref()), &other).is_err());
        assert!(!other.exists() && !folder.0.join("y_assets").exists());
    }

    #[test]
    fn media_that_disappeared_is_reported() {
        let folder = Folder::new("missing");
        let photos = ["1.jpg", "2.jpg"].map(|name| folder.file(name, name));
        fs::remove_file(&photos[1]).unwrap();
        let path = folder.0.join("x.mbproj");
        let saved = Session::default().save(&project(&photos.each_ref()), &path).unwrap();
        let opened = load(&path).unwrap();
        assert_eq!(saved.missing, [photos[1].display().to_string()]);
        assert_eq!((opened.project.shots.len(), opened.missing), (1, saved.missing));
    }

    #[test]
    fn network_and_device_paths_are_never_touched() {
        let local = Path::new(r"D:\作品");
        for path in [
            r"\\attacker.invalid\share\a.jpg",
            "//attacker.invalid/share/a.jpg",
            r"\/attacker.invalid\share\a.jpg",
            r"\\?\UNC\attacker.invalid\share\a.jpg",
            r"\\?\D:\a.jpg",
            r"\\.\PhysicalDrive0",
            r"\\",
        ] {
            assert!(!is_trusted(path, local), "{path}");
        }
        assert!(is_trusted(r"D:\照片\a.jpg", local));
        let shared = Path::new(r"\\NAS\作品");
        assert!(is_trusted(r"\\nas\照片\a.jpg", shared));
        assert!(!is_trusted(r"\\other\照片\a.jpg", shared) && !is_trusted(r"\\?\D:\a.jpg", shared));
    }

    #[test]
    fn packed_paths_cannot_leave_the_project_folder() {
        let base = Path::new("作品");
        for path in ["", "/a.jpg", r"\a.jpg", "../a.jpg", r"x\..\..\a.jpg", "x/./a.jpg", "C:a.jpg", "x/a.jpg:b.jpg", "x//a.jpg", ".. /a.jpg"] {
            assert_eq!(inside(base, path), None, "{path}");
        }
        for path in ["x_assets/a.jpg", r"x_assets\a.jpg"] {
            assert_eq!(inside(base, path), Some(base.join("x_assets").join("a.jpg")), "{path}");
        }
    }
}
