//! 找出照片裡的圓形主體。

#[cfg(feature = "desktop")]
use crate::photo::Photo;
use crate::{
    alignment::{Circle, Size},
    resample, vision,
};
use std::{borrow::Cow, f64::consts::TAU};

/// 偵測一律在這個長邊尺度上做，和原圖解析度脫鉤。
const WORK: f64 = 900.0;
const RING: usize = 180;
/// 純像素介面的單邊尺寸上限（與照片解碼器一致）。
pub const MAX_SIDE: u32 = 65_535;
/// 純像素介面的總像素上限（與照片解碼器一致）。
pub const MAX_PIXELS: u64 = 178_956_970;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// 由候選圓評分選出。
    Scored,
    /// 在使用者點選的位置附近找到。
    Clicked,
    /// 附近找不到圓，採用點選的位置與整組共識半徑。
    Manual,
}

impl Method {
    /// 專案檔與命令列輸出使用的名稱。
    pub fn name(self) -> &'static str {
        match self {
            Self::Scored => "scored",
            Self::Clicked => "clicked",
            Self::Manual => "manual",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub circle: Circle,
    pub method: Method,
    pub confidence: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub circle: Circle,
    /// 半徑佔短邊的比例，不同尺寸的照片才能互相比較。
    pub relative: f64,
    pub coverage: f64,
    pub skin: f64,
    pub range: f64,
}

impl Candidate {
    /// 邊緣支持度 × 膚色加成 × 動態範圍，再乘上整組半徑先驗。
    fn score(&self, prior: Option<f64>, sigma: f64) -> f64 {
        let base = self.coverage * (1.0 + 1.6 * self.skin) * (0.35 + 0.8 * self.range);
        prior.map_or(base, |prior| {
            base * (-0.5 * ((self.relative / prior).ln() / sigma).powi(2)).exp()
        })
    }
}

fn validate_dimensions(size: Size) -> Result<usize, &'static str> {
    if size.width == 0 || size.height == 0 {
        return Err("影像尺寸必須大於零");
    }
    if size.width > MAX_SIDE || size.height > MAX_SIDE {
        return Err("影像尺寸超出上限");
    }
    let total = u64::from(size.width) * u64::from(size.height);
    if total > MAX_PIXELS {
        return Err("影像尺寸超出上限");
    }
    usize::try_from(total).map_err(|_| "影像尺寸超出上限")
}

fn bgr_byte_len(size: Size) -> Option<usize> {
    if size.width == 0 || size.height == 0 {
        return None;
    }
    (size.width as usize)
        .checked_mul(size.height as usize)
        .and_then(|pixels| pixels.checked_mul(3))
}

fn rgba_to_bgr(rgba: &[u8], size: Size) -> Result<Vec<u8>, &'static str> {
    let pixels = validate_dimensions(size)?;
    let expected_rgba = pixels
        .checked_mul(4)
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or("影像尺寸超出上限")?;
    if rgba.len() != expected_rgba {
        return Err("像素緩衝區長度與尺寸不符");
    }
    let bgr_len = pixels.checked_mul(3).ok_or("影像尺寸超出上限")?;
    let mut bgr = Vec::new();
    bgr.try_reserve_exact(bgr_len)
        .map_err(|_| "無法配置影像緩衝區")?;
    for pixel in rgba.as_chunks::<4>().0 {
        bgr.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    Ok(bgr)
}

/// 從原始 BGR24 像素產生候選圓並評分，座標已換算回原圖。
pub fn candidates_bgr(
    bgr: &[u8],
    size: Size,
    smallest: f64,
    largest: f64,
    limit: usize,
) -> Vec<Candidate> {
    if bgr_byte_len(size) != Some(bgr.len()) {
        return Vec::new();
    }
    let scale = (WORK / f64::from(size.width.max(size.height))).min(1.0);
    let (bgr, size) = if scale < 1.0 {
        match resample::reduce(bgr, size, scale) {
            Ok((reduced, size)) => (Cow::Owned(reduced), size),
            Err(_) => return Vec::new(),
        }
    } else {
        (Cow::Borrowed(bgr), size)
    };
    let (width, height) = (size.width as usize, size.height as usize);
    let gray = vision::gray(&bgr, width, height);
    let smooth = vision::bilateral(&gray, 4, 75.0);
    let ((blurred, skin), (gx, gy)) = rayon::join(
        || rayon::join(|| vision::median(&gray), || vision::skin(&bgr, width, height)),
        || vision::sobel(&smooth, true),
    );
    let strength: Vec<f32> = gx
        .data
        .iter()
        .zip(&gy.data)
        .map(|(x, y)| ((x * x + y * y) as f32).sqrt())
        .collect();
    let threshold = vision::percentile(&mut strength.clone(), 75.0);

    let short = width.min(height) as f64;
    let lower = ((smallest * short) as i32).max(8);
    let upper = ((largest * short) as i32).max(lower + 10);
    let found = vision::hough_circles(
        &smooth,
        &vision::HoughSettings {
            scale: 1.2,
            distance: (short * 0.08) as f32,
            edge: 130,
            votes: 24,
            smallest: lower,
            largest: upper,
        },
    );
    let directions: Vec<(f64, f64)> = (0..RING)
        .map(|index| {
            let (sine, cosine) = (TAU * index as f64 / RING as f64).sin_cos();
            (cosine, sine)
        })
        .collect();

    let mut seen = std::collections::HashSet::new();
    let mut output = Vec::new();
    for circle in found.into_iter().take(limit * 2) {
        if !seen.insert(circle.map(|value| (value / 6.0) as i32)) {
            continue;
        }
        let [cx, cy, r] = circle.map(f64::from);
        // 圓周上的梯度有多少是指向圓心的（真正的圓邊緣才會）。
        let (mut inside, mut supported) = (0, 0);
        for (cosine, sine) in &directions {
            let (x, y) = (cx + r * cosine, cy + r * sine);
            if x < 1.0 || x >= width as f64 - 1.0 || y < 1.0 || y >= height as f64 - 1.0 {
                continue;
            }
            inside += 1;
            let index = y as usize * width + x as usize;
            let radial = (f64::from(gx.data[index]) * cosine + f64::from(gy.data[index]) * sine).abs();
            if radial > threshold && radial / (f64::from(strength[index]) + 1e-6) > 0.5 {
                supported += 1;
            }
        }
        if (inside as f64) < RING as f64 * 0.6 {
            continue;
        }
        // 圓外環帶的膚色比例。
        let (mut around, mut hands) = (0, 0);
        for (cosine, sine) in &directions {
            let (x, y) = (cx + r * 1.22 * cosine, cy + r * 1.22 * sine);
            if x >= 0.0 && x < width as f64 && y >= 0.0 && y < height as f64 {
                around += 1;
                hands += usize::from(skin.at(x as usize, y as usize) > 0);
            }
        }
        output.push(Candidate {
            circle: Circle {
                x: cx / scale,
                y: cy / scale,
                radius: r / scale,
            },
            relative: r / short,
            coverage: f64::from(supported) / f64::from(inside),
            skin: if around > 20 {
                hands as f64 / f64::from(around)
            } else {
                0.0
            },
            range: dynamic_range(&blurred, cx, cy, r * 0.85),
        });
        if output.len() >= limit {
            break;
        }
    }
    output
}

/// 內部動態範圍：鏡面會同時有高光與暗部。
fn dynamic_range(image: &vision::Plane<u8>, cx: f64, cy: f64, radius: f64) -> f64 {
    let bounds = |center: f64, limit: usize| {
        let first = ((center - radius) as i64).max(0) as usize;
        let last = (((center + radius) as i64 + 1).max(0) as usize).min(limit);
        first..last.max(first)
    };
    let mut values = Vec::new();
    for y in bounds(cy, image.height) {
        for x in bounds(cx, image.width) {
            if (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2) <= radius * radius {
                values.push(image.at(x, y));
            }
        }
    }
    if values.len() <= 50 {
        return 0.0;
    }
    (vision::percentile(&mut values, 97.0) - vision::percentile(&mut values, 3.0)) / 255.0
}

fn best(candidates: &[Candidate], prior: Option<f64>) -> Option<(&Candidate, f64)> {
    let mut chosen: Option<(&Candidate, f64)> = None;
    for candidate in candidates {
        let score = candidate.score(prior, 0.22);
        if chosen.is_none_or(|(_, highest)| score > highest) {
            chosen = Some((candidate, score));
        }
    }
    chosen
}

/// 同一次拍攝的主體半徑應該相近：先各自取候選，再以整組的半徑中位數為先驗重新挑選。
/// 傳回每張的結果（找不到是 None）與整組共識的相對半徑。
pub fn agree(photos: &[Vec<Candidate>]) -> (Vec<Option<Found>>, Option<f64>) {
    let mut prior: Option<f64> = None;
    for _ in 0..4 {
        let mut picks: Vec<f64> = photos
            .iter()
            .filter_map(|candidates| Some(best(candidates, prior)?.0.relative))
            .collect();
        if picks.is_empty() {
            break;
        }
        let median = vision::percentile(&mut picks, 50.0);
        if prior.is_some_and(|prior| (median - prior).abs() < 1e-4) {
            break;
        }
        prior = Some(median);
    }
    let found = photos
        .iter()
        .map(|candidates| {
            best(candidates, prior).map(|(candidate, score)| Found {
                circle: candidate.circle,
                method: Method::Scored,
                confidence: score.min(1.0),
            })
        })
        .collect();
    (found, prior)
}

/// 使用者點一下主體的位置後，就近從原始 BGR24 像素找出圓。
///
/// 只在點擊處裁一小塊再找：全圖搜尋時背景的大圓票數會壓過主體，裁切後那些圓根本不存在。
pub fn near_bgr(bgr: &[u8], size: Size, x: f64, y: f64, hint: Option<f64>) -> Found {
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let expected = hint
        .filter(|radius| radius.is_finite() && *radius > 0.0)
        .unwrap_or(width.min(height) * 0.18);
    let manual = Found {
        circle: Circle {
            x,
            y,
            radius: expected,
        },
        method: Method::Manual,
        confidence: 0.6,
    };
    if bgr_byte_len(size) != Some(bgr.len()) {
        return manual;
    }
    // 取 2.2 倍先驗半徑，容得下 1.6 倍大小的圓。
    let pad = expected * 2.2;
    let left = (x - pad).max(0.0) as usize;
    let top = (y - pad).max(0.0) as usize;
    let right = ((x + pad).min(width)).max(0.0) as usize;
    let bottom = ((y + pad).min(height)).max(0.0) as usize;
    if right.saturating_sub(left).min(bottom.saturating_sub(top)) <= 40 {
        return manual;
    }
    let stride = size.width as usize * 3;
    let crop_size = Size {
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    };
    let crop_bgr: Vec<u8> = (top..bottom)
        .flat_map(|row| &bgr[row * stride + left * 3..row * stride + right * 3])
        .copied()
        .collect();
    let short = (right - left).min(bottom - top) as f64;
    let prior = expected / short;
    let (cx, cy) = (x - left as f64, y - top as f64);
    let mut chosen: Option<(Candidate, f64)> = None;
    for candidate in candidates_bgr(
        &crop_bgr,
        crop_size,
        (0.55 * prior).max(0.05),
        (1.7 * prior).min(0.49),
        80,
    ) {
        let circle = candidate.circle;
        let distance = (circle.x - cx).hypot(circle.y - cy);
        if distance > circle.radius * 0.9 {
            continue;
        }
        let score = candidate.score(Some(prior), 0.18)
            * (-0.5 * (distance / (circle.radius * 0.5)).powi(2)).exp();
        if chosen.is_none_or(|(_, highest)| score > highest) {
            chosen = Some((candidate, score));
        }
    }
    match chosen {
        // 半徑和整組共識差太多就不採用。
        Some((candidate, _))
            if (0.6 * expected..=1.7 * expected).contains(&candidate.circle.radius) =>
        {
            Found {
                circle: Circle {
                    x: candidate.circle.x + left as f64,
                    y: candidate.circle.y + top as f64,
                    radius: candidate.circle.radius,
                },
                method: Method::Clicked,
                confidence: candidate.score(Some(prior), 0.22).clamp(0.6, 1.0),
            }
        }
        _ => manual,
    }
}

/// 整張照片使用的預設搜尋範圍（半徑佔短邊的比例）與候選數（原始 BGR24 像素）。
pub fn whole_bgr(bgr: &[u8], size: Size) -> Vec<Candidate> {
    candidates_bgr(bgr, size, 0.08, 0.45, 60)
}

/// 從原始 BGR24 像素自動偵測單張照片的圓形主體。
pub fn detect_bgr(bgr: &[u8], size: Size) -> Result<Option<Found>, &'static str> {
    let pixels = validate_dimensions(size)?;
    let expected = pixels
        .checked_mul(3)
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or("影像尺寸超出上限")?;
    if bgr.len() != expected {
        return Err("像素緩衝區長度與尺寸不符");
    }
    let candidates = whole_bgr(bgr, size);
    Ok(agree(&[candidates]).0.into_iter().next().flatten())
}

/// 從緊密排列的 RGBA8888 原始像素自動偵測單張照片的圓形主體。
pub fn detect_rgba(rgba: &[u8], size: Size) -> Result<Option<Found>, &'static str> {
    let bgr = rgba_to_bgr(rgba, size)?;
    let candidates = whole_bgr(&bgr, size);
    Ok(agree(&[candidates]).0.into_iter().next().flatten())
}

/// 產生候選圓並評分，座標已換算回原圖。
#[cfg(feature = "desktop")]
pub fn candidates(photo: &Photo, smallest: f64, largest: f64, limit: usize) -> Vec<Candidate> {
    candidates_bgr(&photo.bgr, photo.size, smallest, largest, limit)
}

/// 使用者點一下主體的位置後，就近找出圓。
#[cfg(feature = "desktop")]
pub fn near(photo: &Photo, x: f64, y: f64, hint: Option<f64>) -> Found {
    near_bgr(&photo.bgr, photo.size, x, y, hint)
}

/// 整張照片使用的預設搜尋範圍（半徑佔短邊的比例）與候選數。
#[cfg(feature = "desktop")]
pub fn whole_photo(photo: &Photo) -> Vec<Candidate> {
    whole_bgr(&photo.bgr, photo.size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_circle_buffers(size: Size, circle: Circle) -> (Vec<u8>, Vec<u8>) {
        let pixels = size.width as usize * size.height as usize;
        let mut rgba = Vec::with_capacity(pixels * 4);
        let mut bgr = Vec::with_capacity(pixels * 3);
        for y in 0..size.height {
            for x in 0..size.width {
                let distance =
                    (f64::from(x) - circle.x).hypot(f64::from(y) - circle.y) / circle.radius;
                let [r, g, b] = if (0.96..1.02).contains(&distance) {
                    [15, 15, 15]
                } else if distance < 1.0 {
                    let level = (150.0 + 90.0 * (1.0 - distance * distance).sqrt()) as u8;
                    [level, level, level]
                } else {
                    [65, (70.0 + 30.0 * (f64::from(x) / 120.0).sin()) as u8, 85]
                };
                rgba.extend_from_slice(&[r, g, b, 255]);
                bgr.extend_from_slice(&[b, g, r]);
            }
        }
        (rgba, bgr)
    }

    #[test]
    fn detects_synthetic_circle_from_raw_buffers() {
        let cases = [
            (
                Size {
                    width: 640,
                    height: 480,
                },
                Circle {
                    x: 360.0,
                    y: 220.0,
                    radius: 140.0,
                },
            ),
            (
                Size {
                    width: 1200,
                    height: 900,
                },
                Circle {
                    x: 675.0,
                    y: 405.0,
                    radius: 285.0,
                },
            ),
        ];

        for (size, expected) in cases {
            let (rgba, bgr) = synthetic_circle_buffers(size, expected);
            let from_bgr = detect_bgr(&bgr, size)
                .expect("valid BGR buffer should succeed")
                .expect("synthetic circle should be found in BGR");
            let from_rgba = detect_rgba(&rgba, size)
                .expect("valid RGBA buffer should succeed")
                .expect("synthetic circle should be found in RGBA");

            assert_eq!(from_rgba, from_bgr);
            assert_eq!(from_rgba.method, Method::Scored);
            assert!(from_rgba.confidence > 0.0 && from_rgba.confidence <= 1.0);
            let error = (from_rgba.circle.x - expected.x)
                .hypot(from_rgba.circle.y - expected.y)
                .max((from_rgba.circle.radius - expected.radius).abs());
            assert!(
                error <= expected.radius * 0.1,
                "unexpected circle {:?}, expected {:?}",
                from_rgba.circle,
                expected
            );
        }
    }

    #[test]
    fn handles_blank_image_and_rejects_invalid_raw_inputs() {
        let blank_size = Size {
            width: 160,
            height: 120,
        };
        let blank_rgba = vec![128_u8; blank_size.width as usize * blank_size.height as usize * 4];
        assert_eq!(detect_rgba(&blank_rgba, blank_size), Ok(None));

        assert!(detect_rgba(&[], Size { width: 0, height: 10 }).is_err());
        assert!(detect_rgba(&[], Size { width: 10, height: 0 }).is_err());
        assert!(detect_rgba(
            &[0_u8; 4],
            Size {
                width: MAX_SIDE + 1,
                height: 1,
            }
        )
        .is_err());
        assert!(detect_rgba(
            &[0_u8; 4],
            Size {
                width: 20_000,
                height: 20_000,
            }
        )
        .is_err());
        assert!(detect_rgba(
            &[0_u8; 12],
            Size {
                width: 2,
                height: 2,
            }
        )
        .is_err());
        assert!(detect_bgr(
            &[0_u8; 8],
            Size {
                width: 2,
                height: 2,
            }
        )
        .is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn photo_wrappers_match_raw_bgr_functions() {
        let size = Size {
            width: 640,
            height: 480,
        };
        let expected = Circle {
            x: 360.0,
            y: 220.0,
            radius: 140.0,
        };
        let (_, bgr) = synthetic_circle_buffers(size, expected);
        let photo = Photo {
            size,
            bgr: bgr.clone(),
        };

        let via_photo = agree(&[whole_photo(&photo)]);
        let via_bgr = agree(&[whole_bgr(&bgr, size)]);
        assert_eq!(via_photo, via_bgr);
        assert_eq!(
            near(&photo, expected.x + 8.0, expected.y - 6.0, Some(expected.radius)),
            near_bgr(&bgr, size, expected.x + 8.0, expected.y - 6.0, Some(expected.radius)),
        );
    }
}
