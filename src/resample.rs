use crate::alignment::{Sampling, Size};
use std::f64::consts::PI;

struct Weights {
    first: usize,
    values: Vec<f64>,
}

fn weights(from: usize, to: usize, sampling: &Sampling) -> Result<Vec<Weights>, &'static str> {
    if to == 0 {
        return Err("縮放尺寸必須大於零");
    }
    let ratio = from as f64 / to as f64;
    let mut rows = Vec::new();
    rows.try_reserve_exact(to).map_err(|_| "無法配置縮放權重")?;
    for pixel in 0..to {
        let start = pixel as f64 * ratio;
        let end = (pixel + 1) as f64 * ratio;
        let center = (start + end) * 0.5 - 0.5;
        let (left, right) = match sampling {
            Sampling::Area => (start.floor(), end.ceil()),
            Sampling::Lanczos4 => ((center - 4.0).ceil(), (center + 4.0).floor() + 1.0),
            Sampling::Original => return Err("原始取樣需使用相同的來源和輸出尺寸"),
        };
        // 超出邊界的 Lanczos4 權重併入最外側像素，對應邊緣延展。
        let first = (left as usize).min(from - 1);
        let last = (right as usize).min(from).max(first + 1);
        let mut values = Vec::new();
        values
            .try_reserve_exact(last - first)
            .map_err(|_| "無法配置縮放權重")?;
        values.resize(last - first, 0.0);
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
        for value in &mut values {
            *value /= total;
        }
        rows.push(Weights { first, values });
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

fn buffer<T: Copy>(width: usize, height: usize, zero: T) -> Result<Vec<T>, &'static str> {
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
    let from_width = from.width as usize;
    let from_height = from.height as usize;
    let width = to.width as usize;
    let height = to.height as usize;
    let horizontal = weights(from_width, width, sampling)?;
    let vertical = weights(from_height, height, sampling)?;
    let mut intermediate = buffer(width, from_height, 0_f64)?;
    let mut output = buffer(width, height, 0_u8)?;
    for (input_row, partial_row) in source
        .chunks_exact(from_width * 3)
        .zip(intermediate.chunks_exact_mut(width * 3))
    {
        for (pixel, weights) in partial_row
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(&horizontal)
        {
            for (index, weight) in weights.values.iter().enumerate() {
                let offset = (weights.first + index) * 3;
                for channel in 0..3 {
                    pixel[channel] += f64::from(input_row[offset + channel]) * weight;
                }
            }
        }
    }
    // 保留水平運算的小數結果，只在兩個方向都完成時量化像素。
    let stride = width * 3;
    for (row, weights) in output.chunks_exact_mut(stride).zip(vertical) {
        for (column, value) in row.iter_mut().enumerate() {
            let sum: f64 = weights
                .values
                .iter()
                .enumerate()
                .map(|(index, weight)| {
                    intermediate[(weights.first + index) * stride + column] * weight
                })
                .sum();
            *value = sum.round_ties_even() as u8;
        }
    }
    Ok(output)
}
