//! 找出照片裡的圓形主體。

use crate::{
    alignment::{Circle, Size},
    photo::Photo,
    resample, vision,
};
use std::{borrow::Cow, f64::consts::TAU};

/// 偵測一律在這個長邊尺度上做，和原圖解析度脫鉤。
const WORK: f64 = 900.0;
const RING: usize = 180;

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

/// 產生候選圓並評分，座標已換算回原圖。
pub fn candidates(photo: &Photo, smallest: f64, largest: f64, limit: usize) -> Vec<Candidate> {
    let scale = (WORK / f64::from(photo.size.width.max(photo.size.height))).min(1.0);
    let (bgr, size) = if scale < 1.0 {
        match resample::reduce(&photo.bgr, photo.size, scale) {
            Ok((reduced, size)) => (Cow::Owned(reduced), size),
            Err(_) => return Vec::new(),
        }
    } else {
        (Cow::Borrowed(&photo.bgr[..]), photo.size)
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

/// 使用者點一下主體的位置後，就近找出圓。
///
/// 只在點擊處裁一小塊再找：全圖搜尋時背景的大圓票數會壓過主體，裁切後那些圓根本不存在。
pub fn near(photo: &Photo, x: f64, y: f64, hint: Option<f64>) -> Found {
    let (width, height) = (f64::from(photo.size.width), f64::from(photo.size.height));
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
    // 取 2.2 倍先驗半徑，容得下 1.6 倍大小的圓。
    let pad = expected * 2.2;
    let left = (x - pad).max(0.0) as usize;
    let top = (y - pad).max(0.0) as usize;
    let right = ((x + pad).min(width)).max(0.0) as usize;
    let bottom = ((y + pad).min(height)).max(0.0) as usize;
    if right.saturating_sub(left).min(bottom.saturating_sub(top)) <= 40 {
        return manual;
    }
    let stride = photo.size.width as usize * 3;
    let crop = Photo {
        size: Size {
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        },
        bgr: (top..bottom)
            .flat_map(|row| &photo.bgr[row * stride + left * 3..row * stride + right * 3])
            .copied()
            .collect(),
    };
    let short = (right - left).min(bottom - top) as f64;
    let prior = expected / short;
    let (cx, cy) = (x - left as f64, y - top as f64);
    let mut chosen: Option<(Candidate, f64)> = None;
    for candidate in candidates(&crop, (0.55 * prior).max(0.05), (1.7 * prior).min(0.49), 80) {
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

/// 整張照片使用的預設搜尋範圍（半徑佔短邊的比例）與候選數。
pub fn whole_photo(photo: &Photo) -> Vec<Candidate> {
    candidates(photo, 0.08, 0.45, 60)
}
