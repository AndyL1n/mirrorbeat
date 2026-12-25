//! 把解碼器交來的像素轉成 sRGB 的 BGR24。
//!
//! 不交給 FFmpeg 的濾鏡，原因有三個：HDR 需要的 zscale 不是每個版本都有；沒有標記的影片它一律當成 BT.601，
//! 高畫質影片的顏色就會偏；而且它換算 10 位元的 4K 只用一條執行緒，一格要 150 ms。

use crate::alignment::Size;
use rayon::prelude::*;

/// YUV 的定義。[`Matrix::Rgb`] 是本來就存成 RGB 的影片。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    #[default]
    Bt709,
    Smpte240,
    Bt2020,
    Rgb,
}

/// 色域。BT.601 的原色和 BT.709 相差很小，一般播放器也不轉換，所以併在一起。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gamut {
    #[default]
    Bt709,
    DisplayP3,
    DciP3,
    Bt2020,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Curve {
    #[default]
    Sdr,
    Hlg,
    Pq,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colors {
    pub matrix: Matrix,
    /// 使用全部的數值範圍，不保留頭尾。
    pub full: bool,
    pub gamut: Gamut,
    pub curve: Curve,
}

impl Colors {
    /// 由 FFmpeg 的名稱判斷。沒有標記的依慣例：HDR 是 BT.2020，高畫質是 BT.709，其餘是 BT.601。
    pub(super) fn from_names([range, matrix, gamut, curve]: [&str; 4], rgb: bool, size: Size) -> Self {
        let curve = match curve {
            "arib-std-b67" => Curve::Hlg,
            "smpte2084" => Curve::Pq,
            _ => Curve::Sdr,
        };
        let detailed = size.width.max(size.height) >= 1280 || size.width.min(size.height) > 576;
        let matrix = match matrix {
            _ if rgb => Matrix::Rgb,
            "gbr" => Matrix::Rgb,
            "bt709" => Matrix::Bt709,
            "bt470bg" | "smpte170m" | "fcc" => Matrix::Bt601,
            "smpte240m" => Matrix::Smpte240,
            "bt2020nc" | "bt2020c" | "bt2020ncl" => Matrix::Bt2020,
            _ if curve != Curve::Sdr => Matrix::Bt2020,
            _ if detailed => Matrix::Bt709,
            _ => Matrix::Bt601,
        };
        let gamut = match gamut {
            "bt2020" => Gamut::Bt2020,
            "smpte432" => Gamut::DisplayP3,
            "smpte431" => Gamut::DciP3,
            "unknown" | "unspecified" | "reserved" if curve != Curve::Sdr => Gamut::Bt2020,
            _ => Gamut::Bt709,
        };
        Self { matrix, full: rgb || range == "pc", gamut, curve }
    }
}

/// 收到的像素怎麼排列：三個平面接在一起，中間沒有空隙；超過 8 位元的每個值佔兩個位元組，低位在前。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// 向 FFmpeg 要求的像素格式。
    pub(super) name: &'static str,
    bits: u32,
    /// 色度在水平與垂直方向是不是只有一半。
    half: (bool, bool),
}

const HALF: (bool, bool) = (true, true);
const WIDE: (bool, bool) = (true, false);
const EACH: (bool, bool) = (false, false);

/// 可以原樣收下的格式。
const LAYOUTS: [Layout; 15] = [
    Layout { name: "yuv420p", bits: 8, half: HALF },
    Layout { name: "yuvj420p", bits: 8, half: HALF },
    Layout { name: "yuv420p10le", bits: 10, half: HALF },
    Layout { name: "yuv420p12le", bits: 12, half: HALF },
    Layout { name: "yuv422p", bits: 8, half: WIDE },
    Layout { name: "yuvj422p", bits: 8, half: WIDE },
    Layout { name: "yuv422p10le", bits: 10, half: WIDE },
    Layout { name: "yuv422p12le", bits: 12, half: WIDE },
    Layout { name: "yuv444p", bits: 8, half: EACH },
    Layout { name: "yuvj444p", bits: 8, half: EACH },
    Layout { name: "yuv444p10le", bits: 10, half: EACH },
    Layout { name: "yuv444p12le", bits: 12, half: EACH },
    Layout { name: "gbrp", bits: 8, half: EACH },
    Layout { name: "gbrp10le", bits: 10, half: EACH },
    Layout { name: "gbrp12le", bits: 12, half: EACH },
];

/// 這種像素格式存的是不是 RGB。
pub(super) fn is_rgb(format: &str) -> bool {
    ["rgb", "bgr", "gbr", "pal8", "mono"].iter().any(|kind| format.contains(kind))
}

impl Layout {
    fn named(name: &str) -> Self {
        *LAYOUTS.iter().find(|layout| layout.name == name).expect("只用上面列出的格式")
    }

    /// 尺寸不變時盡量原樣收下，連像素格式都不換。
    pub(super) fn native(format: &str) -> Self {
        LAYOUTS.iter().find(|layout| layout.name == format).copied().unwrap_or_else(|| Self::scaled(format))
    }

    /// 縮放後色度和亮度一樣多，縮小的畫面才不會掉色。
    pub(super) fn scaled(format: &str) -> Self {
        // 名稱裡的數字包含取樣比例（420）、封裝大小（rgb48）與位元數（p10le）；大於 8 的位元數只有這幾種。
        let deep = ["9", "10", "12", "14", "16", "48", "64", "f32"]
            .iter()
            .any(|bits| format.ends_with(&format!("{bits}le")) || format.ends_with(&format!("{bits}be")));
        Self::named(match (is_rgb(format), deep) {
            (false, false) => "yuv444p",
            (false, true) => "yuv444p12le",
            (true, false) => "gbrp",
            (true, true) => "gbrp12le",
        })
    }

    fn planes(&self, size: Size) -> [usize; 3] {
        let side = |length: u32, half: bool| if half { length.div_ceil(2) } else { length } as usize;
        let bytes = if self.bits > 8 { 2 } else { 1 };
        let color = side(size.width, self.half.0) * side(size.height, self.half.1) * bytes;
        [size.width as usize * size.height as usize * bytes, color, color]
    }

    fn frame_bytes(&self, size: Size) -> usize {
        self.planes(size).iter().sum()
    }
}

/// 參考白的亮度。HLG 75%、PQ 58% 的白紙應該和 SDR 的白紙差不多亮（ITU-R BT.2408）。
const WHITE: f64 = 203.0;
/// HLG 的標稱峰值，手機與多數內容的 PQ 也是以它為準。
const PEAK: f64 = 1000.0;
/// 參考白的一半以下完全照原本的亮度，膚色與中間調才不會變暗；以上逐漸收進 SDR 的範圍。
const KNEE: f64 = 0.5;

/// 把相對於參考白的亮度收進 0 到 1，越亮收得越多，到峰值剛好是 1。
fn shoulder(light: f64) -> f64 {
    if light <= KNEE {
        return light;
    }
    let room = 1.0 - KNEE;
    let (over, end) = ((light - KNEE) / room, (PEAK / WHITE - KNEE) / room);
    (KNEE + room * over * (1.0 + over / (end * end)) / (1.0 + over)).min(1.0)
}

fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// HLG 訊號還原成場景的光，0 到 1（ITU-R BT.2100）。
fn hlg_to_scene(value: f64) -> f64 {
    const A: f64 = 0.178_832_77;
    const B: f64 = 0.284_668_92;
    const C: f64 = 0.559_910_73;
    if value <= 0.5 {
        value * value / 3.0
    } else {
        (((value - C) / A).exp() + B) / 12.0
    }
}

/// PQ 訊號對應的亮度，單位是 nit（SMPTE ST 2084）。
fn pq_to_nits(value: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 32.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 128.0;
    const C3: f64 = 2392.0 / 128.0;
    let root = value.max(0.0).powf(1.0 / M2);
    10_000.0 * ((root - C1).max(0.0) / (C2 - C3 * root)).powf(1.0 / M1)
}

/// 對照表的大小。以平方根或原本的訊號當索引，暗部才夠細。
const STEPS: usize = 4096;
const LAST: f32 = (STEPS - 1) as f32;
/// 色調對照表涵蓋的最大亮度，單位是參考白；更亮的都是 1。
const BRIGHTEST: f64 = 10.0;

type Table = Box<[f32; STEPS]>;

fn table(value: impl Fn(f64) -> f64) -> Table {
    Box::new(std::array::from_fn(|index| value(index as f64 / f64::from(LAST)) as f32))
}

fn at<T: Copy>(table: &[T; STEPS], place: f32) -> T {
    table[((place * LAST + 0.5) as usize).min(STEPS - 1)]
}

/// 廣色域或 HDR 要先還原成光，才能換色域與收亮度。
struct Light {
    linear: Table,
    gamut: [[f32; 3]; 3],
    /// HLG 在螢幕上的亮度要再乘上整個像素亮度的 0.2 次方。
    system: Option<Table>,
    /// 亮度的倍率；SDR 不需要。
    tone: Option<Table>,
    encoded: Box<[u8; STEPS]>,
}

impl Light {
    fn new(colors: Colors) -> Option<Self> {
        if colors.curve == Curve::Sdr && colors.gamut == Gamut::Bt709 {
            return None; // 和播放器一樣直接當成 sRGB，像素不必再動。
        }
        // 由原色與白點依 SMPTE RP 177 算出的線性轉換矩陣，目的地是 BT.709。
        let gamut = match colors.gamut {
            Gamut::Bt709 => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            Gamut::Bt2020 => [
                [1.660_491, -0.587_641, -0.072_850],
                [-0.124_550, 1.1329, -0.008_349],
                [-0.018_151, -0.100_579, 1.11873],
            ],
            Gamut::DisplayP3 => [
                [1.22494, -0.22494, 0.0],
                [-0.042_057, 1.042_057, 0.0],
                [-0.019_638, -0.078_636, 1.098_274],
            ],
            // 白點不同，以 Bradford 轉成 D65，白色才會維持白色。
            Gamut::DciP3 => [
                [1.157_516, -0.154_962, -0.002_554],
                [-0.041_500, 1.045_568, -0.004_068],
                [-0.018_050, -0.078_578, 1.096_628],
            ],
        };
        let hdr = colors.curve != Curve::Sdr;
        Some(Self {
            linear: table(|value| match colors.curve {
                Curve::Sdr => srgb_to_linear(value),
                Curve::Hlg => hlg_to_scene(value),
                Curve::Pq => pq_to_nits(value) / WHITE,
            }),
            gamut,
            system: (colors.curve == Curve::Hlg).then(|| table(|root| PEAK / WHITE * (root * root).powf(0.2))),
            tone: hdr.then(|| {
                table(|root| {
                    let light = root * root * BRIGHTEST;
                    if light > 0.0 { shoulder(light) / light } else { 1.0 }
                })
            }),
            encoded: Box::new(std::array::from_fn(|index| {
                let root = index as f64 / f64::from(LAST);
                (linear_to_srgb(root * root) * 255.0).round() as u8
            })),
        })
    }

    fn apply(&self, [red, green, blue]: [f32; 3]) -> [u8; 3] {
        let [red, green, blue] = [at(&self.linear, red), at(&self.linear, green), at(&self.linear, blue)];
        let mix = |row: &[f32; 3]| row[0] * red + row[1] * green + row[2] * blue;
        let color = [mix(&self.gamut[0]), mix(&self.gamut[1]), mix(&self.gamut[2])];
        let mut gain = 1.0;
        if let Some(system) = &self.system {
            gain = at(system, (0.2627 * red + 0.678 * green + 0.0593 * blue).sqrt());
        }
        if let Some(tone) = &self.tone {
            // 三個顏色用同一個倍率，色相才不會變；以最亮的為準，才不會有顏色被切掉。
            let brightest = color[0].max(color[1]).max(color[2]) * gain;
            gain *= at(tone, (brightest / BRIGHTEST as f32).max(0.0).sqrt());
        }
        color.map(|value| at(&self.encoded, (value * gain).max(0.0).sqrt()))
    }
}

/// 某個尺寸與色彩的轉換方式，建立一次就能一直用。
pub(super) struct Converter {
    layout: Layout,
    size: Size,
    rgb: bool,
    /// 亮度與色度的起點與倍率，換算成 0 到 1 與正負 0.5。
    luma: (f32, f32),
    chroma: (f32, f32),
    /// 紅色的 Cr、綠色的 Cb 與 Cr、藍色的 Cb。
    weights: [f32; 4],
    light: Option<Light>,
}

impl Converter {
    pub fn new(layout: Layout, size: Size, colors: Colors) -> Self {
        let step = f64::from(1_u32 << (layout.bits - 8));
        let top = f64::from((1_u32 << layout.bits) - 1);
        let rgb = colors.matrix == Matrix::Rgb;
        let (luma, chroma) = if colors.full {
            ((0.0, 1.0 / top), (128.0 * step, 1.0 / top))
        } else {
            ((16.0 * step, 1.0 / (219.0 * step)), (128.0 * step, 1.0 / (224.0 * step)))
        };
        let (red, blue) = match colors.matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 | Matrix::Rgb => (0.2126, 0.0722),
            Matrix::Smpte240 => (0.212, 0.087),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let green = 1.0 - red - blue;
        let weights = [
            2.0 * (1.0 - red),
            -2.0 * blue * (1.0 - blue) / green,
            -2.0 * red * (1.0 - red) / green,
            2.0 * (1.0 - blue),
        ];
        let single = |(start, scale): (f64, f64)| (start as f32, scale as f32);
        Self {
            layout,
            size,
            rgb,
            luma: single(luma),
            chroma: single(if rgb { luma } else { chroma }),
            weights: weights.map(|weight| weight as f32),
            light: Light::new(colors),
        }
    }

    pub fn frame_bytes(&self) -> usize {
        self.layout.frame_bytes(self.size)
    }

    /// raw 是一整格收到的像素，output 是同樣大小的 BGR24。
    pub fn run(&self, raw: &[u8], output: &mut [u8]) {
        if self.layout.bits > 8 {
            self.convert(raw.as_chunks::<2>().0, output);
        } else {
            self.convert(raw, output);
        }
    }

    fn convert<S: Sample>(&self, raw: &[S], output: &mut [u8]) {
        let width = self.size.width as usize;
        let planes = self.layout.planes(self.size).map(|bytes| bytes / size_of::<S>());
        let (first, rest) = raw.split_at(planes[0]);
        let (second, third) = rest.split_at(planes[1]);
        // 一次交給一條執行緒的列數；太少會把時間花在分配工作。
        let rows = (32_768 / width).clamp(1, 64) * 2;
        output.par_chunks_mut(width * 3 * rows).enumerate().for_each_init(
            || Lines::new(width),
            |lines, (band, output)| {
                for (index, output) in output.chunks_exact_mut(width * 3).enumerate() {
                    let row = band * rows + index;
                    scale(&first[row * width..][..width], self.luma, &mut lines.first);
                    self.spread(second, row, &mut lines.narrow, &mut lines.second);
                    self.spread(third, row, &mut lines.narrow, &mut lines.third);
                    self.finish(lines, output);
                }
            },
        );
    }

    /// 取出一列色度，補成和亮度一樣多。
    ///
    /// H.264 與 HEVC 預設的取樣位置：水平對齊亮度的偶數欄，垂直在兩列亮度的正中間。
    /// 用三次內插，重新編碼成 4:2:0 時顏色的邊緣才不會越來越糊。
    fn spread<S: Sample>(&self, plane: &[S], row: usize, narrow: &mut [f32], line: &mut [f32]) {
        let width = if self.layout.half.0 { line.len().div_ceil(2) } else { line.len() };
        let last = plane.len() / width - 1;
        let source = |row: usize| &plane[row.min(last) * width..][..width];
        let (start, scale_by) = self.chroma;
        let narrow = &mut narrow[..width];
        if self.layout.half.1 {
            // 離這一列最近的四列色度，由上而下。
            let place = row / 2;
            let above = place.saturating_sub(1);
            let (rows, [first, second, third, fourth]) = if row.is_multiple_of(2) {
                ([place.saturating_sub(2), above, place, place + 1], [NEAR[3], NEAR[2], NEAR[1], NEAR[0]])
            } else {
                ([above, place, place + 1, place + 2], NEAR)
            };
            let [a, b, c, d] = rows.map(source);
            for ((((value, a), b), c), d) in narrow.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                let sum = a.value() * first + b.value() * second + c.value() * third + d.value() * fourth;
                *value = (sum - start) * scale_by;
            }
        } else {
            scale(source(row), self.chroma, narrow);
        }
        if self.layout.half.0 {
            double(narrow, line);
        } else {
            line.copy_from_slice(narrow);
        }
    }

    fn finish(&self, lines: &mut Lines, output: &mut [u8]) {
        let Lines { first, second, third, .. } = lines;
        if self.rgb {
            // 平面的順序是綠、藍、紅。
            std::mem::swap(first, third);
            std::mem::swap(second, third);
        } else {
            let [red_v, green_u, green_v, blue_u] = self.weights;
            for ((y, u), v) in first.iter_mut().zip(second.iter_mut()).zip(third.iter_mut()) {
                let (luma, cb, cr) = (*y, *u, *v);
                *y = luma + red_v * cr;
                *u = luma + green_u * cb + green_v * cr;
                *v = luma + blue_u * cb;
            }
        }
        let pixels = output.as_chunks_mut::<3>().0.iter_mut();
        let colors = first.iter().zip(second.iter()).zip(third.iter());
        if let Some(light) = &self.light {
            for (pixel, ((&red, &green), &blue)) in pixels.zip(colors) {
                let [red, green, blue] = light.apply([red, green, blue]);
                *pixel = [blue, green, red];
            }
        } else {
            let byte = |value: f32| (value * 255.0 + 0.5) as u8;
            for (pixel, ((&red, &green), &blue)) in pixels.zip(colors) {
                *pixel = [byte(blue), byte(green), byte(red)];
            }
        }
    }
}

/// Catmull-Rom 內插在四分之一處的權重。
const NEAR: [f32; 4] = [-0.070_312_5, 0.867_187_5, 0.226_562_5, -0.023_437_5];

/// 一列畫面的暫存。
struct Lines {
    first: Vec<f32>,
    second: Vec<f32>,
    third: Vec<f32>,
    narrow: Vec<f32>,
}

impl Lines {
    fn new(width: usize) -> Self {
        let line = || vec![0.0; width];
        Self { first: line(), second: line(), third: line(), narrow: line() }
    }
}

trait Sample: Copy + Sync {
    fn value(self) -> f32;
}

impl Sample for u8 {
    fn value(self) -> f32 {
        f32::from(self)
    }
}

impl Sample for [u8; 2] {
    fn value(self) -> f32 {
        f32::from(u16::from_le_bytes(self))
    }
}

fn scale<S: Sample>(source: &[S], (start, by): (f32, f32), line: &mut [f32]) {
    for (value, sample) in line.iter_mut().zip(source) {
        *value = (sample.value() - start) * by;
    }
}

/// 每兩個值中間補一個；奇數位置是前後四個的三次內插。
fn double(narrow: &[f32], line: &mut [f32]) {
    let last = narrow.len() - 1;
    let between = |index: usize| {
        let near = narrow[index] + narrow[(index + 1).min(last)];
        let far = narrow[index.saturating_sub(1)] + narrow[(index + 2).min(last)];
        (near * 9.0 - far) / 16.0
    };
    if narrow.len() >= 4 {
        for (pair, near) in line[2..].as_chunks_mut::<2>().0.iter_mut().zip(narrow.windows(4)) {
            *pair = [near[1], ((near[1] + near[2]) * 9.0 - near[0] - near[3]) / 16.0];
        }
    }
    let edges = [0, 1, last.saturating_sub(1), last];
    for index in edges.into_iter().filter(|&index| index <= last) {
        line[index * 2] = narrow[index];
        if let Some(value) = line.get_mut(index * 2 + 1) {
            *value = between(index);
        }
    }
}
