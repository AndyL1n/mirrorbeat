//! 圓形偵測用到的影像運算。數值與 OpenCV 的同名函式一致，偵測結果才能與既有版本相同。

use rayon::prelude::*;

pub struct Plane<T> {
    pub width: usize,
    pub height: usize,
    pub data: Vec<T>,
}

impl<T: Copy + Default + Send + Sync> Plane<T> {
    fn build(width: usize, height: usize, row: impl Fn(usize, &mut [T]) + Sync) -> Self {
        let mut data = vec![T::default(); width * height];
        data.par_chunks_exact_mut(width.max(1))
            .enumerate()
            .for_each(|(y, output)| row(y, output));
        Self {
            width,
            height,
            data,
        }
    }

    pub fn at(&self, x: usize, y: usize) -> T {
        self.data[y * self.width + x]
    }

    fn row(&self, y: usize) -> &[T] {
        &self.data[y * self.width..][..self.width]
    }
}

/// 邊界以鏡射補齊，最外側的像素不重複。
fn mirror(index: isize, count: usize) -> usize {
    if count == 1 {
        return 0;
    }
    let edge = count as isize - 1;
    let wrapped = index.rem_euclid(2 * edge);
    wrapped.min(2 * edge - wrapped) as usize
}

fn repeat(index: isize, count: usize) -> usize {
    index.clamp(0, count as isize - 1) as usize
}

pub fn gray(bgr: &[u8], width: usize, height: usize) -> Plane<u8> {
    Plane::build(width, height, |y, output| {
        let row = &bgr[y * width * 3..][..width * 3];
        for (value, pixel) in output.iter_mut().zip(row.as_chunks::<3>().0) {
            let [b, g, r] = pixel.map(u32::from);
            *value = ((b * 3735 + g * 19_235 + r * 9798 + (1 << 14)) >> 15) as u8;
        }
    })
}

/// 膚色遮罩。手持主體時圓周外圍會有手指，是很強的線索。
pub fn skin(bgr: &[u8], width: usize, height: usize) -> Plane<u8> {
    let mask = Plane::build(width, height, |y, output| {
        let row = &bgr[y * width * 3..][..width * 3];
        for (value, pixel) in output.iter_mut().zip(row.as_chunks::<3>().0) {
            let [b, g, r] = pixel.map(i32::from);
            let luma = (b * 1868 + g * 9617 + r * 4899 + (1 << 13)) >> 14;
            let chroma = |difference: i32, scale: i32| {
                ((difference * scale + (128 << 14) + (1 << 13)) >> 14).clamp(0, 255)
            };
            let (red, blue) = (chroma(r - luma, 11_682), chroma(b - luma, 9241));
            let matches = (133..=175).contains(&red) && (77..=128).contains(&blue);
            *value = if matches { 255 } else { 0 };
        }
    });
    let opened = extreme(&extreme(&mask, 2, u8::min), 2, u8::max);
    extreme(&extreme(&opened, 5, u8::max), 5, u8::min)
}

/// 方形範圍內的最大或最小值，超出影像的部分不計。
fn extreme(input: &Plane<u8>, radius: usize, pick: fn(u8, u8) -> u8) -> Plane<u8> {
    let (width, height) = (input.width, input.height);
    let rows = Plane::build(width, height, |y, output| {
        let row = input.row(y);
        for (x, value) in output.iter_mut().enumerate() {
            let window = &row[x.saturating_sub(radius)..(x + radius + 1).min(width)];
            *value = window.iter().copied().reduce(pick).unwrap_or(0);
        }
    });
    Plane::build(width, height, |y, output| {
        let from = y.saturating_sub(radius);
        output.copy_from_slice(rows.row(from));
        for line in from + 1..(y + radius + 1).min(height) {
            for (value, other) in output.iter_mut().zip(rows.row(line)) {
                *value = pick(*value, *other);
            }
        }
    })
}

/// 保留邊緣、抹平紋理的濾波。
pub fn bilateral(input: &Plane<u8>, radius: isize, sigma: f64) -> Plane<u8> {
    let falloff = -0.5 / (sigma * sigma);
    let color: Vec<f32> = (0..256)
        .map(|difference| (f64::from(difference * difference) * falloff).exp() as f32)
        .collect();
    let mut taps = Vec::new();
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let distance = (dx * dx + dy * dy) as f64;
            if distance.sqrt() <= radius as f64 {
                taps.push((dx, dy, (distance * falloff).exp() as f32));
            }
        }
    }
    let (width, height) = (input.width, input.height);
    Plane::build(width, height, |y, output| {
        let mut sums = vec![0.0_f32; width];
        let mut totals = vec![0.0_f32; width];
        let center = input.row(y);
        for (dx, dy, space) in &taps {
            let row = input.row(mirror(y as isize + dy, height));
            for x in 0..width {
                let position = x as isize + dx;
                let value = if (0..width as isize).contains(&position) {
                    row[position as usize]
                } else {
                    row[mirror(position, width)]
                };
                let weight = space * color[usize::from(value.abs_diff(center[x]))];
                sums[x] += f32::from(value) * weight;
                totals[x] += weight;
            }
        }
        for ((value, sum), total) in output.iter_mut().zip(&sums).zip(&totals) {
            *value = (sum / total).round_ties_even() as u8;
        }
    })
}

/// 5×5 中位數。
pub fn median(input: &Plane<u8>) -> Plane<u8> {
    let (width, height) = (input.width, input.height);
    Plane::build(width, height, |y, output| {
        let rows: [&[u8]; 5] =
            std::array::from_fn(|index| input.row(repeat(y as isize + index as isize - 2, height)));
        for (x, value) in output.iter_mut().enumerate() {
            let mut window = [0; 25];
            for (index, cell) in window.iter_mut().enumerate() {
                let column = repeat(x as isize + (index % 5) as isize - 2, width);
                *cell = rows[index / 5][column];
            }
            *value = *window.select_nth_unstable(12).1;
        }
    })
}

/// 3×3 Sobel 的水平與垂直梯度。
pub fn sobel(input: &Plane<u8>, reflect: bool) -> (Plane<i32>, Plane<i32>) {
    let (width, height) = (input.width, input.height);
    let border = if reflect { mirror } else { repeat };
    let gradient = |horizontal: bool| {
        Plane::build(width, height, |y, output| {
            let rows: [&[u8]; 3] = std::array::from_fn(|index| {
                input.row(border(y as isize + index as isize - 1, height))
            });
            for (x, value) in output.iter_mut().enumerate() {
                let (left, right) = if x == 0 || x + 1 == width {
                    (border(x as isize - 1, width), border(x as isize + 1, width))
                } else {
                    (x - 1, x + 1)
                };
                let at = |row: usize, column: usize| i32::from(rows[row][column]);
                *value = if horizontal {
                    let side = |column| at(0, column) + 2 * at(1, column) + at(2, column);
                    side(right) - side(left)
                } else {
                    let line = |row| at(row, left) + 2 * at(row, x) + at(row, right);
                    line(2) - line(0)
                };
            }
        })
    };
    (gradient(true), gradient(false))
}

/// Canny 邊緣：沿梯度方向取極大值，再由強邊緣連到弱邊緣。
fn canny(dx: &Plane<i32>, dy: &Plane<i32>, low: i32, high: i32) -> Vec<bool> {
    let (width, height) = (dx.width, dx.height);
    let strength = Plane::build(width, height, |y, output| {
        for ((value, a), b) in output.iter_mut().zip(dx.row(y)).zip(dy.row(y)) {
            *value = a.abs() + b.abs();
        }
    });
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            0
        } else {
            strength.at(x as usize, y as usize)
        }
    };
    // 0 = 不是邊緣、1 = 弱、2 = 強
    let mut class = Plane::build(width, height, |y, output: &mut [u8]| {
        let line = y as isize;
        for (x, value) in output.iter_mut().enumerate() {
            let m = strength.at(x, y);
            if m <= low {
                continue;
            }
            let (gx, gy, column) = (dx.at(x, y), dy.at(x, y), x as isize);
            let slope = i64::from(gx.abs()) * 13_573;
            let rise = i64::from(gy.abs()) << 15;
            let peak = if rise < slope {
                m > at(column - 1, line) && m >= at(column + 1, line)
            } else if rise > slope + (i64::from(gx.abs()) << 16) {
                m > at(column, line - 1) && m >= at(column, line + 1)
            } else {
                let side = if (gx ^ gy) < 0 { -1 } else { 1 };
                m > at(column - side, line - 1) && m > at(column + side, line + 1)
            };
            if peak {
                *value = if m > high { 2 } else { 1 };
            }
        }
    });
    let mut pending: Vec<usize> = (0..class.data.len()).filter(|index| class.data[*index] == 2).collect();
    while let Some(index) = pending.pop() {
        let (x, y) = (index % width, index / width);
        for ny in y.saturating_sub(1)..(y + 2).min(height) {
            for nx in x.saturating_sub(1)..(x + 2).min(width) {
                let next = ny * width + nx;
                if class.data[next] == 1 {
                    class.data[next] = 2;
                    pending.push(next);
                }
            }
        }
    }
    class.data.iter().map(|value| *value == 2).collect()
}

/// 半徑直方圖每個累積格再細分的格數。
const BINS_PER_STEP: i32 = 10;
const BATCH: usize = 64;

struct Rings {
    smallest: f32,
    nearest: f32,
    farthest: f32,
    scale: f32,
    last: f32,
}

impl Rings {
    /// 各點到 (x, y) 的距離落在直方圖的哪一格，範圍外的歸到最後多出來的一格。
    /// 這是偵測最花時間的一步；固定長度、不含分支的小迴圈才會被編譯器向量化。
    #[inline(never)]
    fn slots(&self, x: f32, y: f32, px: &[f32; BATCH], py: &[f32; BATCH]) -> [u32; BATCH] {
        let mut squared = [0.0_f32; BATCH];
        for index in 0..BATCH {
            let (dx, dy) = (x - px[index], y - py[index]);
            squared[index] = dx * dx + dy * dy;
        }
        let mut slots = [0; BATCH];
        for index in 0..BATCH {
            let distance = squared[index].sqrt();
            let position = (distance - self.smallest) / self.scale * BINS_PER_STEP as f32;
            let position = if position > 0.0 { position } else { 0.0 };
            let position = if position < self.last { position } else { self.last };
            // 加上 2^23 後尾數就是取整結果（正好一半時取偶數），比轉型容易向量化。
            slots[index] = (position + 8_388_608.0).to_bits() & 0x7f_ffff;
        }
        let outside = self.last as u32 + 1;
        for index in 0..BATCH {
            let value = squared[index];
            let inside = (value >= self.nearest) & (value <= self.farthest);
            slots[index] = if inside { slots[index] } else { outside };
        }
        slots
    }
}

pub struct HoughSettings {
    pub scale: f32,
    pub distance: f32,
    pub edge: i32,
    pub votes: i32,
    pub smallest: i32,
    pub largest: i32,
}

/// 梯度法霍夫圓，依票數由多到少排列，每個圓是 (x, y, r)。
pub fn hough_circles(input: &Plane<u8>, settings: &HoughSettings) -> Vec<[f32; 3]> {
    const SHIFT: i32 = 10;
    let one = (1 << SHIFT) as f32;
    let HoughSettings {
        scale,
        distance,
        edge,
        votes,
        smallest,
        largest,
    } = *settings;
    let (dx, dy) = sobel(input, false);
    let edges = canny(&dx, &dy, (edge / 2).max(1), edge);
    let inverse = 1.0 / scale;
    let rows = (input.height as f32 * inverse).ceil() as usize;
    let columns = (input.width as f32 * inverse).ceil() as usize;
    let stride = columns + 2;
    let mut accumulator = vec![0_i32; stride * (rows + 2)];
    let (mut points_x, mut points_y) = (Vec::new(), Vec::new());
    for (index, _) in edges.iter().enumerate().filter(|(_, edge)| **edge) {
        let (x, y) = (index % input.width, index / input.width);
        let (gx, gy) = (dx.data[index] as f32, dy.data[index] as f32);
        let length = (gx * gx + gy * gy).sqrt();
        if length < 1.0 {
            continue;
        }
        points_x.push(x as f32);
        points_y.push(y as f32);
        let step_x = ((gx * inverse) * one / length).round_ties_even() as i32;
        let step_y = ((gy * inverse) * one / length).round_ties_even() as i32;
        let start_x = ((x as f32 * inverse) * one).round_ties_even() as i32;
        let start_y = ((y as f32 * inverse) * one).round_ties_even() as i32;
        for side in [1, -1] {
            let (step_x, step_y) = (step_x * side, step_y * side);
            let (mut ax, mut ay) = (start_x + smallest * step_x, start_y + smallest * step_y);
            for _ in smallest..=largest {
                let (column, row) = (ax >> SHIFT, ay >> SHIFT);
                if column < 0 || row < 0 || column >= columns as i32 || row >= rows as i32 {
                    break;
                }
                accumulator[row as usize * stride + column as usize] += 1;
                ax += step_x;
                ay += step_y;
            }
        }
    }
    let mut centers = Vec::new();
    for y in 1..rows + 1 {
        for index in y * stride + 1..(y + 1) * stride - 1 {
            let value = accumulator[index];
            if value > votes
                && value > accumulator[index - 1]
                && value >= accumulator[index + 1]
                && value > accumulator[index - stride]
                && value >= accumulator[index + stride]
            {
                centers.push(index);
            }
        }
    }

    let bins = ((largest - smallest) as f32 / scale * BINS_PER_STEP as f32).round_ties_even().max(1.0) as i32;
    let rings = Rings {
        smallest: smallest as f32,
        nearest: (smallest * smallest) as f32,
        farthest: (largest * largest) as f32,
        scale,
        last: (bins - 1) as f32,
    };
    centers.sort_unstable_by_key(|index| (-accumulator[*index], *index));
    let mut circles: Vec<(i32, [f32; 3])> = centers
        .par_iter()
        .filter_map(|index| {
            let x = ((index % stride) as f32 + 0.5) * scale;
            let y = ((index / stride) as f32 + 0.5) * scale;
            // 最後一格收集範圍外的點，不參與計算。
            let mut counts = vec![0_i32; bins as usize + 1];
            // 邊緣點由上往下排列，先略過搆不到的列；其餘分批計算距離，編譯器才能向量化。
            let reach = largest as f32 + 1.0;
            let first = points_y.partition_point(|py| *py < y - reach);
            let last = points_y.partition_point(|py| *py <= y + reach);
            let mut tally = |batch_x: &[f32; BATCH], batch_y: &[f32; BATCH]| {
                for slot in rings.slots(x, y, batch_x, batch_y) {
                    counts[slot as usize] += 1;
                }
            };
            let (batches_x, rest_x) = points_x[first..last].as_chunks::<BATCH>();
            let (batches_y, rest_y) = points_y[first..last].as_chunks::<BATCH>();
            for (batch_x, batch_y) in batches_x.iter().zip(batches_y) {
                tally(batch_x, batch_y);
            }
            // 不足一批的部分用無限遠的點補滿，會落在最後一格。
            let (mut batch_x, mut batch_y) = ([f32::INFINITY; BATCH], [f32::INFINITY; BATCH]);
            batch_x[..rest_x.len()].copy_from_slice(rest_x);
            batch_y[..rest_y.len()].copy_from_slice(rest_y);
            tally(&batch_x, &batch_y);
            let (mut best, mut support) = (0.0_f32, 0);
            let mut j = bins - 1;
            while j > 0 {
                if counts[j as usize] > 0 {
                    let upper = j;
                    let mut count = 0;
                    while j > upper - BINS_PER_STEP && j >= 0 {
                        count += counts[j as usize];
                        j -= 1;
                    }
                    let radius = (upper + j) as f32 / 2.0 / BINS_PER_STEP as f32 * scale + smallest as f32;
                    if count as f32 * best >= support as f32 * radius
                        || (best < f32::EPSILON && count >= support)
                    {
                        best = radius;
                        support = count;
                    }
                }
                j -= 1;
            }
            (support > votes).then_some((support, [x, y, best]))
        })
        .collect();
    circles.sort_by(|(a, p), (b, q)| {
        b.cmp(a)
            .then(q[2].total_cmp(&p[2]))
            .then(p[0].total_cmp(&q[0]))
            .then(p[1].total_cmp(&q[1]))
    });
    let mut kept: Vec<[f32; 3]> = Vec::new();
    for (_, circle) in circles {
        let near = |other: &[f32; 3]| {
            let (dx, dy) = (circle[0] - other[0], circle[1] - other[1]);
            dx * dx + dy * dy < distance * distance
        };
        if !kept.iter().any(near) {
            kept.push(circle);
        }
    }
    kept
}

/// 線性內插的百分位數。
pub fn percentile<T: Copy + PartialOrd + Into<f64>>(values: &mut [T], percent: f64) -> f64 {
    let position = (values.len() - 1) as f64 * percent / 100.0;
    let index = position.floor() as usize;
    let order = |a: &T, b: &T| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    let (_, low, rest) = values.select_nth_unstable_by(index, order);
    let low: f64 = (*low).into();
    let high = rest.iter().copied().min_by(order).map_or(low, Into::into);
    low + (high - low) * (position - index as f64)
}
