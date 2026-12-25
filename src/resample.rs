use crate::alignment::{Sampling, Size};
use rayon::prelude::*;
use std::f64::consts::PI;
use std::ops::Range;

struct Weights {
    first: usize,
    values: Vec<f32>,
}

/// 輸出範圍 pixels 內每個像素要取哪些來源像素、各佔多少。
fn weights(
    from: usize,
    ratio: f64,
    pixels: Range<usize>,
    sampling: &Sampling,
) -> Result<Vec<Weights>, &'static str> {
    if !ratio.is_finite() || ratio <= 0.0 {
        return Err("縮放尺寸必須大於零");
    }
    let mut rows = Vec::new();
    rows.try_reserve_exact(pixels.len())
        .map_err(|_| "無法配置縮放權重")?;
    for pixel in pixels {
        let start = pixel as f64 * ratio;
        let end = ((pixel + 1) as f64 * ratio).min(from as f64);
        let center = (pixel as f64 + 0.5) * ratio - 0.5;
        let (left, right) = match sampling {
            Sampling::Area => (start.floor(), end.ceil()),
            Sampling::Lanczos4 => ((center - 4.0).ceil(), (center + 4.0).floor() + 1.0),
            Sampling::Original => return Err("原始取樣需使用相同的來源和輸出尺寸"),
        };
        // 超出邊界的 Lanczos4 權重併入最外側像素，對應邊緣延展。
        let first = (left as usize).min(from - 1);
        let last = (right as usize).min(from).max(first + 1);
        let mut values = vec![0.0_f64; last - first];
        for source in left as i64..right as i64 {
            let position = source as f64;
            let value = match sampling {
                Sampling::Area => end.min(position + 1.0) - start.max(position),
                Sampling::Lanczos4 => {
                    let offset = center - position;
                    sinc(offset) * sinc(offset / 4.0)
                }
                Sampling::Original => unreachable!(),
            };
            let index = (source.max(0) as usize).min(from - 1) - first;
            values[index] += value;
        }
        let total: f64 = values.iter().sum();
        rows.push(Weights {
            first,
            values: values.iter().map(|value| (value / total) as f32).collect(),
        });
    }
    Ok(rows)
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

pub(crate) fn buffer<T: Copy>(
    width: usize,
    height: usize,
    zero: T,
) -> Result<Vec<T>, &'static str> {
    let length = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or("縮放後的畫格尺寸過大")?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(length)
        .map_err(|_| "無法配置縮放畫格")?;
    values.resize(length, zero);
    Ok(values)
}

pub(crate) fn resize(
    source: &[u8],
    from: Size,
    to: Size,
    sampling: &Sampling,
) -> Result<Vec<u8>, &'static str> {
    resize_region(source, from, to, sampling, 0..to.width as usize, 0..to.height as usize)
}

/// 縮小到 scale 倍。尺寸取整，但取樣位置維持確切的倍率，座標換算回原圖才不會有誤差。
#[cfg(feature = "desktop")]
pub(crate) fn reduce(
    source: &[u8],
    from: Size,
    scale: f64,
) -> Result<(Vec<u8>, Size), &'static str> {
    let round = |side: u32| ((f64::from(side) * scale).round_ties_even() as u32).max(1);
    let to = Size {
        width: round(from.width),
        height: round(from.height),
    };
    let ratio = (1.0 / scale, 1.0 / scale);
    let all = (0..to.width as usize, 0..to.height as usize);
    let output = resample(source, from, ratio, &Sampling::Area, all.0, all.1)?;
    Ok((output, to))
}

/// 縮放成 to 的大小，但只計算 columns × rows 這一塊；結果與整張算完再裁切相同。
pub(crate) fn resize_region(
    source: &[u8],
    from: Size,
    to: Size,
    sampling: &Sampling,
    columns: Range<usize>,
    rows: Range<usize>,
) -> Result<Vec<u8>, &'static str> {
    let ratio = (
        f64::from(from.width) / f64::from(to.width),
        f64::from(from.height) / f64::from(to.height),
    );
    resample(source, from, ratio, sampling, columns, rows)
}

fn resample(
    source: &[u8],
    from: Size,
    ratio: (f64, f64),
    sampling: &Sampling,
    columns: Range<usize>,
    rows: Range<usize>,
) -> Result<Vec<u8>, &'static str> {
    let source_stride = from.width as usize * 3;
    let (width, height) = (columns.len(), rows.len());
    let stride = width * 3;
    let horizontal = weights(from.width as usize, ratio.0, columns, sampling)?;
    let vertical = weights(from.height as usize, ratio.1, rows, sampling)?;
    let mut output = buffer(width, height, 0_u8)?;
    if output.is_empty() {
        return Ok(output);
    }
    let needed = vertical[0].first
        ..vertical
            .iter()
            .map(|weights| weights.first + weights.values.len())
            .max()
            .unwrap_or(0);

    // 保留水平運算的小數結果，只在兩個方向都完成時量化像素。
    let mut partial = buffer(width, needed.len(), 0_f32)?;
    partial
        .par_chunks_exact_mut(stride)
        .zip(source.par_chunks_exact(source_stride).skip(needed.start))
        .for_each(|(partial_row, input_row)| {
            for (pixel, weights) in partial_row.as_chunks_mut::<3>().0.iter_mut().zip(&horizontal) {
                let input = &input_row[weights.first * 3..][..weights.values.len() * 3];
                let mut sum = [0.0_f32; 3];
                for (color, weight) in input.as_chunks::<3>().0.iter().zip(&weights.values) {
                    for channel in 0..3 {
                        sum[channel] += f32::from(color[channel]) * weight;
                    }
                }
                *pixel = sum;
            }
        });
    output
        .par_chunks_exact_mut(stride)
        .zip(&vertical)
        .for_each_init(
            || vec![0.0_f32; stride],
            |sums, (row, weights)| {
                sums.fill(0.0);
                for (index, weight) in weights.values.iter().enumerate() {
                    let start = (weights.first - needed.start + index) * stride;
                    for (sum, value) in sums.iter_mut().zip(&partial[start..start + stride]) {
                        *sum += value * weight;
                    }
                }
                for (value, sum) in row.iter_mut().zip(sums.iter()) {
                    *value = sum.round_ties_even() as u8;
                }
            },
        );
    Ok(output)
}

/// 雙線性取樣：從放大 scale 倍的影像裡，取出 left、top 起算的 size 大小。
pub(crate) fn linear_region(
    source: &[u8],
    from: Size,
    scale: (f64, f64),
    offset: (usize, usize),
    size: Size,
) -> Result<Vec<u8>, &'static str> {
    let axis = |count: u32, offset: usize, scale: f64, limit: u32| -> Vec<(usize, usize, f32)> {
        (0..count as usize)
            .map(|pixel| {
                let position = ((pixel + offset) as f64 + 0.5) / scale - 0.5;
                let first = position.floor();
                let last = f64::from(limit) - 1.0;
                (
                    first.clamp(0.0, last) as usize,
                    (first + 1.0).clamp(0.0, last) as usize,
                    (position - first) as f32,
                )
            })
            .collect()
    };
    let columns = axis(size.width, offset.0, scale.0, from.width);
    let rows = axis(size.height, offset.1, scale.1, from.height);
    let stride = from.width as usize * 3;
    let mut output = buffer(size.width as usize, size.height as usize, 0_u8)?;
    output
        .par_chunks_exact_mut(size.width as usize * 3)
        .zip(&rows)
        .for_each(|(row, (top, bottom, down))| {
            let (upper, lower) = (&source[top * stride..][..stride], &source[bottom * stride..][..stride]);
            for (pixel, (left, right, across)) in row.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
                for (channel, value) in pixel.iter_mut().enumerate() {
                    let mix = |line: &[u8]| {
                        let start = f32::from(line[left * 3 + channel]);
                        start + (f32::from(line[right * 3 + channel]) - start) * across
                    };
                    let start = mix(upper);
                    *value = (start + (mix(lower) - start) * down).round() as u8;
                }
            }
        });
    Ok(output)
}

/// 高斯模糊，邊界以鏡射補齊。
pub(crate) fn gaussian(
    source: &[u8],
    size: Size,
    sigma: f64,
) -> Result<Vec<u8>, &'static str> {
    let radius = ((sigma * 6.0 + 1.0).round() as usize | 1) / 2;
    let raw: Vec<f64> = (0..=2 * radius)
        .map(|index| (-(index as f64 - radius as f64).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f64 = raw.iter().sum();
    let kernel: Vec<f32> = raw.iter().map(|value| (value / total) as f32).collect();
    let mirror = |index: isize, count: usize| -> usize {
        if count == 1 {
            return 0;
        }
        let edge = count as isize - 1;
        let wrapped = index.rem_euclid(2 * edge);
        wrapped.min(2 * edge - wrapped) as usize
    };
    let (width, height) = (size.width as usize, size.height as usize);
    let stride = width * 3;
    let mut partial = buffer(width, height, 0_f32)?;
    partial
        .par_chunks_exact_mut(stride)
        .zip(source.par_chunks_exact(stride))
        .for_each(|(output, input)| {
            for (x, pixel) in output.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                for (index, weight) in kernel.iter().enumerate() {
                    let from = mirror((x + index) as isize - radius as isize, width) * 3;
                    for channel in 0..3 {
                        pixel[channel] += f32::from(input[from + channel]) * weight;
                    }
                }
            }
        });
    let mut output = buffer(width, height, 0_u8)?;
    output.par_chunks_exact_mut(stride).enumerate().for_each(|(y, row)| {
        let mut sums = vec![0.0_f32; stride];
        for (index, weight) in kernel.iter().enumerate() {
            let from = mirror((y + index) as isize - radius as isize, height) * stride;
            for (sum, value) in sums.iter_mut().zip(&partial[from..from + stride]) {
                *sum += value * weight;
            }
        }
        for (value, sum) in row.iter_mut().zip(&sums) {
            *value = sum.round() as u8;
        }
    });
    Ok(output)
}
