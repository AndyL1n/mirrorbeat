#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy)]
pub struct Circle {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sampling {
    Original,
    Area,
    Lanczos4,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Placement {
    pub size: Size,
    pub x: i64,
    pub y: i64,
    pub sampling: Sampling,
}

#[derive(Clone, Copy)]
pub enum Fill {
    Black,
    Edge,
}

/// 將來源畫格依放置設定縮放一次，再以整數像素定位。
pub fn render(
    source: &[u8],
    source_size: Size,
    canvas: Size,
    placement: &Placement,
    fill: Fill,
) -> Result<Vec<u8>, &'static str> {
    let length = row_bytes(source_size)?.checked_mul(source_size.height as usize);
    if length != Some(source.len()) {
        return Err("來源畫格長度與尺寸不符");
    }
    if source_size == placement.size {
        return compose(source, canvas, placement, fill);
    }
    let resized =
        crate::resample::resize(source, source_size, placement.size, &placement.sampling)?;
    compose(&resized, canvas, placement, fill)
}

/// 將已縮放的 BGR24 畫格放進成品，不重新取樣。
pub fn compose(
    source: &[u8],
    canvas: Size,
    placement: &Placement,
    fill: Fill,
) -> Result<Vec<u8>, &'static str> {
    let (width, height) = (canvas.width as usize, canvas.height as usize);
    let stride = row_bytes(placement.size)?;
    let output_stride = row_bytes(canvas)?;
    let source_bytes = stride.checked_mul(placement.size.height as usize);
    if source_bytes != Some(source.len()) {
        return Err("來源畫格長度與尺寸不符");
    }
    let length = output_stride
        .checked_mul(height)
        .ok_or("輸出畫格尺寸過大")?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(length)
        .map_err(|_| "無法配置輸出畫格")?;
    output.resize(length, 0);
    let source_width = i64::from(placement.size.width);
    let source_height = i64::from(placement.size.height);
    for (y, row) in output.chunks_exact_mut(output_stride).enumerate() {
        let sy = (y as i64).saturating_sub(placement.y);
        match fill {
            Fill::Black if (0..source_height).contains(&sy) => {
                let left = placement.x.clamp(0, width as i64);
                let right = placement
                    .x
                    .saturating_add(source_width)
                    .clamp(0, width as i64);
                if left < right {
                    let start = sy as usize * stride + (left - placement.x) as usize * 3;
                    let bytes = (right - left) as usize * 3;
                    row[left as usize * 3..right as usize * 3]
                        .copy_from_slice(&source[start..start + bytes]);
                }
            }
            Fill::Black => {}
            Fill::Edge => {
                let start = sy.clamp(0, source_height - 1) as usize * stride;
                for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let sx = (x as i64)
                        .saturating_sub(placement.x)
                        .clamp(0, source_width - 1);
                    let offset = start + sx as usize * 3;
                    pixel.copy_from_slice(&source[offset..offset + 3]);
                }
            }
        }
    }
    Ok(output)
}

fn row_bytes(size: Size) -> Result<usize, &'static str> {
    if size.width == 0 || size.height == 0 {
        return Err("畫面尺寸必須大於零");
    }
    (size.width as usize).checked_mul(3).ok_or("畫面尺寸過大")
}

pub fn placement(
    source: Size,
    canvas: Size,
    subject: Circle,
    target: Option<Circle>,
) -> Result<Placement, &'static str> {
    if source.width == 0 || source.height == 0 || canvas.width == 0 || canvas.height == 0 {
        return Err("畫面尺寸必須大於零");
    }
    let target = target.unwrap_or_else(|| Circle {
        x: f64::from(canvas.width) / 2.0,
        y: f64::from(canvas.height) / 2.0,
        radius: 0.8 * f64::from(canvas.width.min(canvas.height)) / 2.0,
    });
    if [subject, target].iter().any(|circle| {
        !circle.x.is_finite()
            || !circle.y.is_finite()
            || !circle.radius.is_finite()
            || circle.radius <= 0.0
    }) {
        return Err("圓心與半徑必須為有限數值，半徑須大於零");
    }
    let scale = target.radius / subject.radius;
    let (size, sampling) = if (scale - 1.0).abs() < 1e-3 {
        (source, Sampling::Original)
    } else {
        let resize = |dimension: u32| {
            let pixels = (f64::from(dimension) * scale).round_ties_even().max(1.0);
            if pixels > f64::from(u32::MAX) {
                Err("縮放後的畫面尺寸過大")
            } else {
                Ok(pixels as u32)
            }
        };
        (
            Size {
                width: resize(source.width)?,
                height: resize(source.height)?,
            },
            if scale < 1.0 {
                Sampling::Area
            } else {
                Sampling::Lanczos4
            },
        )
    };
    // 縮放後的整數尺寸會使實際比例略有差異，以實際尺寸計算圓心位置。
    let position = |target: f64, subject: f64, from: u32, to: u32| {
        let offset = (target - subject * (f64::from(to) / f64::from(from))).round_ties_even();
        if offset < i64::MIN as f64 || offset >= i64::MAX as f64 {
            Err("畫面放置座標超出可用範圍")
        } else {
            Ok(offset as i64)
        }
    };
    Ok(Placement {
        size,
        sampling,
        x: position(target.x, subject.x, source.width, size.width)?,
        y: position(target.y, subject.y, source.height, size.height)?,
    })
}
