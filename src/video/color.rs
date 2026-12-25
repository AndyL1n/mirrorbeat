//! 把解碼器交來的像素轉成 sRGB 的 BGR24。
//!
//! 不交給 FFmpeg 的濾鏡，原因有三個：HDR 需要的 zscale 不是每個版本都有；沒有標記的影片它一律當成 BT.601，
//! 高畫質影片的顏色就會偏；而且它換算 10 位元的 4K 只用一條執行緒，一格要 150 ms。

use crate::alignment::Size;
use rayon::prelude::*;
use std::f32::consts::{LN_2, LOG2_E};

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
const WHITE: f32 = 203.0;
/// HLG 的標稱峰值，手機與多數內容的 PQ 也是以它為準。
const PEAK: f32 = 1000.0;
/// 參考白的一半以下完全照原本的亮度，膚色與中間調才不會變暗；以上逐漸收進 SDR 的範圍。
const KNEE: f32 = 0.5;

// 以下每個函式一格 4K 都要算上千萬次，所以沒有查表也沒有真正的分支：編譯器才能一次算好幾個像素，
// 比逐一查表快好幾倍。max 與 min 也因此直接寫成比較，除以常數寫成乘上倒數。

#[inline(always)]
fn at_least(value: f32, least: f32) -> f32 {
    if value > least { value } else { least }
}

/// 以 2 為底的對數，value 要大於零。
#[inline(always)]
fn log2(value: f32) -> f32 {
    /// 二分之根號二的位元。
    const LOW: u32 = 0x3f35_04f3;
    // 拆成 2 的整數次方，與 0.71 到 1.41 之間的尾數。
    let bits = value.to_bits().wrapping_sub(LOW);
    let whole = (bits.cast_signed() >> 23) as f32;
    let part = f32::from_bits((bits & 0x007f_ffff) + LOW);
    // 尾數的部分用 atanh 的級數，誤差小於百萬分之二。
    let ratio = (part - 1.0) / (part + 1.0);
    let square = ratio * ratio;
    whole + ratio * (2.885_39 + square * (0.961_796_7 + square * 0.577_078))
}

/// 2 的次方；太小的一律當成 2⁻¹²⁶。
#[inline(always)]
fn exp2(value: f32) -> f32 {
    /// 加上它之後小數會被捨入，整數則留在最低的幾個位元。
    const ROUND: f32 = 12_582_912.0;
    let value = at_least(value, -126.0);
    let shifted = value + ROUND;
    let rest = value - (shifted - ROUND);
    let whole = f32::from_bits((shifted.to_bits() << 23).wrapping_add(0x3f80_0000));
    let series = 0.240_226_5 + rest * (0.055_504_1 + rest * (0.009_618_13 + rest * 0.001_333_36));
    whole * (1.0 + rest * (LN_2 + rest * series))
}

#[inline(always)]
fn power(value: f32, exponent: f32) -> f32 {
    exp2(log2(value) * exponent)
}

#[inline(always)]
fn srgb_to_linear(value: f32) -> f32 {
    let bright = power((value + 0.055) * (1.0 / 1.055), 2.4);
    if value <= 0.04045 { value * (1.0 / 12.92) } else { bright }
}

#[inline(always)]
fn linear_to_srgb(value: f32) -> f32 {
    let bright = 1.055 * power(value, 1.0 / 2.4) - 0.055;
    if value <= 0.003_130_8 { value * 12.92 } else { bright }
}

/// HLG 訊號還原成場景的光，0 到 1（ITU-R BT.2100）。
#[inline(always)]
fn hlg_to_scene(value: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 0.284_668_92;
    const C: f32 = 0.559_910_7;
    let value = at_least(value, 0.0);
    let bright = (exp2((value - C) * (LOG2_E / A)) + B) * (1.0 / 12.0);
    if value <= 0.5 { value * value * (1.0 / 3.0) } else { bright }
}

/// PQ 訊號對應的亮度，單位是參考白（SMPTE ST 2084）。
#[inline(always)]
fn pq_to_light(value: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    let root = power(at_least(value, 0.0), 1.0 / M2);
    10_000.0 / WHITE * power(at_least(root - C1, 0.0) / (C2 - C3 * root), 1.0 / M1)
}

/// 把相對於參考白的亮度收進 0 到 1 要乘上的倍率，越亮收得越多，到峰值剛好是 1。
#[inline(always)]
fn shoulder(light: f32) -> f32 {
    const ROOM: f32 = 1.0 - KNEE;
    const END: f32 = (PEAK / WHITE - KNEE) / ROOM;
    let over = (light - KNEE) * (1.0 / ROOM);
    let mapped = KNEE + ROOM * over * (1.0 + over * (1.0 / (END * END))) / (1.0 + over);
    let mapped = if mapped < 1.0 { mapped } else { 1.0 };
    if light <= KNEE { 1.0 } else { mapped / light }
}

/// 轉成 BT.709 的線性矩陣，由原色與白點依 SMPTE RP 177 算出。
fn to_709(gamut: Gamut) -> [[f32; 3]; 3] {
    match gamut {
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
    }
}

/// 廣色域或 HDR 的一列：還原成光，換色域、收亮度，再存回 sRGB 的數值。
///
/// decode 把訊號變成光；system 是 HLG 依整個像素的亮度另外乘上的倍率；tone 是收亮度的倍率。
#[inline(always)]
fn relight(
    [red, green, blue]: [&mut [f32]; 3],
    gamut: &[[f32; 3]; 3],
    decode: impl Fn(f32) -> f32,
    system: impl Fn(f32) -> f32,
    tone: impl Fn(f32) -> f32,
) {
    for ((red, green), blue) in red.iter_mut().zip(green).zip(blue) {
        let (r, g, b) = (decode(*red), decode(*green), decode(*blue));
        let mix = |row: &[f32; 3]| row[0] * r + row[1] * g + row[2] * b;
        let color = [mix(&gamut[0]), mix(&gamut[1]), mix(&gamut[2])];
        let gain = system(0.2627 * r + 0.678 * g + 0.0593 * b);
        // 三個顏色用同一個倍率，色相才不會變；以最亮的為準，才不會有顏色被切掉。
        let brightest = at_least(at_least(color[0], color[1]), color[2]);
        let gain = gain * tone(brightest * gain);
        let shown = |light: f32| linear_to_srgb(at_least(light * gain, 0.0));
        (*red, *green, *blue) = (shown(color[0]), shown(color[1]), shown(color[2]));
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
    curve: Curve,
    /// 換成 BT.709 的矩陣。一般的影片和播放器一樣直接當成 sRGB，不必再動。
    gamut: Option<[[f32; 3]; 3]>,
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
            curve: colors.curve,
            gamut: (colors.curve != Curve::Sdr || colors.gamut != Gamut::Bt709).then(|| to_709(colors.gamut)),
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
        let planes = [first, second, third];
        // 一次交給一條執行緒的列數；太少會把時間花在分配工作。
        let rows = (32_768 / width).clamp(1, 64) * 2;
        output.par_chunks_mut(width * 3 * rows).enumerate().for_each_init(
            || Lines::new(width),
            |lines, (band, output)| {
                #[cfg(target_arch = "x86_64")]
                if is_x86_feature_detected!("avx2") {
                    // SAFETY: 剛剛確認過處理器支援。
                    return unsafe { self.rows_with_avx2(planes, band * rows, lines, output) };
                }
                self.rows(planes, band * rows, lines, output);
            },
        );
    }

    /// 內容和 [`Self::rows`] 相同，只是讓編譯器一次算八個像素而不是四個。
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn rows_with_avx2<S: Sample>(&self, planes: [&[S]; 3], first: usize, lines: &mut Lines, output: &mut [u8]) {
        self.rows(planes, first, lines, output);
    }

    #[inline(always)]
    fn rows<S: Sample>(&self, planes: [&[S]; 3], first: usize, lines: &mut Lines, output: &mut [u8]) {
        let width = self.size.width as usize;
        for (row, output) in (first..).zip(output.chunks_exact_mut(width * 3)) {
            scale(&planes[0][row * width..][..width], self.luma, &mut lines.first);
            self.spread(planes[1], row, &mut lines.narrow, &mut lines.second);
            self.spread(planes[2], row, &mut lines.narrow, &mut lines.third);
            self.finish(lines, output);
        }
    }

    /// 取出一列色度，補成和亮度一樣多。
    ///
    /// H.264 與 HEVC 預設的取樣位置：水平對齊亮度的偶數欄，垂直在兩列亮度的正中間。
    /// 用三次內插，重新編碼成 4:2:0 時顏色的邊緣才不會越來越糊。
    #[inline(always)]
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

    #[inline(always)]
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
        if let Some(gamut) = &self.gamut {
            let colors = [&mut first[..], &mut second[..], &mut third[..]];
            match self.curve {
                Curve::Sdr => relight(colors, gamut, srgb_to_linear, |_| 1.0, |_| 1.0),
                Curve::Hlg => {
                    relight(colors, gamut, hlg_to_scene, |light| PEAK / WHITE * power(light, 0.2), shoulder);
                }
                Curve::Pq => relight(colors, gamut, pq_to_light, |_| 1.0, shoulder),
            }
        }
        let byte = |value: f32| (value * 255.0 + 0.5) as u8;
        let colors = first.iter().zip(second.iter()).zip(third.iter());
        for (pixel, ((&red, &green), &blue)) in output.as_chunks_mut::<3>().0.iter_mut().zip(colors) {
            *pixel = [byte(blue), byte(green), byte(red)];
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

#[inline(always)]
fn scale<S: Sample>(source: &[S], (start, by): (f32, f32), line: &mut [f32]) {
    for (value, sample) in line.iter_mut().zip(source) {
        *value = (sample.value() - start) * by;
    }
}

/// 每兩個值中間補一個；奇數位置是前後四個的三次內插。
#[inline(always)]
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

#[cfg(test)]
#[test]
fn quick_powers_are_as_good_as_the_exact_ones() {
    for value in (1..=5000).map(|step| step as f32 * 0.001) {
        for exponent in [1.0 / 78.84, 0.2, 1.0 / 2.4, 2.4, 6.277] {
            let exact = f64::from(value).powf(f64::from(exponent));
            let error = f64::from(power(value, exponent)) / exact - 1.0;
            assert!(error.abs() < 3e-5, "{value} 的 {exponent} 次方差了 {error}");
        }
    }
    assert!(power(0.0, 0.2) < 1e-7 && linear_to_srgb(0.0) == 0.0);
}
