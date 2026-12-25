#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fill {
    Blur,
    Black,
    Edge,
}

/// 將來源畫格依放置設定縮放一次，再以整數像素定位。只計算畫面裡看得到的部分。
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
    let mut output = match fill {
        Fill::Blur => blurred(source, source_size, canvas)?,
        Fill::Black | Fill::Edge => blank(canvas)?,
    };
    let patch = patch(source, source_size, canvas, placement)?;
    draw(&mut output, &patch.pixels, canvas, &patch.placement, fill);
    Ok(output)
}

/// 縮放好的一塊畫面，與它在成品裡的位置。
#[derive(Debug, PartialEq)]
pub struct Patch {
    pixels: Vec<u8>,
    placement: Placement,
}

impl Patch {
    /// 蓋到畫格上，超出畫面的部分不畫。
    pub fn draw(&self, frame: &mut [u8], canvas: Size) {
        draw(frame, &self.pixels, canvas, &self.placement, Fill::Black);
    }
}

/// 依放置設定縮放來源畫格，只計算畫面裡看得到的部分。
pub fn patch(
    source: &[u8],
    source_size: Size,
    canvas: Size,
    placement: &Placement,
) -> Result<Patch, &'static str> {
    if row_bytes(source_size)?.checked_mul(source_size.height as usize) != Some(source.len()) {
        return Err("來源畫格長度與尺寸不符");
    }
    let visible = |offset: i64, scaled: u32, length: u32| {
        let last = i64::from(scaled) - 1;
        let first = 0_i64.saturating_sub(offset).clamp(0, last);
        let end = (i64::from(length) - 1).saturating_sub(offset).clamp(0, last) + 1;
        first as usize..end as usize
    };
    row_bytes(placement.size)?;
    let columns = visible(placement.x, placement.size.width, canvas.width);
    let rows = visible(placement.y, placement.size.height, canvas.height);
    let part = Placement {
        size: Size {
            width: columns.len() as u32,
            height: rows.len() as u32,
        },
        x: placement.x.saturating_add(columns.start as i64),
        y: placement.y.saturating_add(rows.start as i64),
        sampling: Sampling::Original,
    };
    let pixels = if source_size == placement.size {
        let mut pixels = Vec::with_capacity(columns.len() * rows.len() * 3);
        for row in source.chunks_exact(source_size.width as usize * 3).skip(rows.start).take(rows.len()) {
            pixels.extend_from_slice(&row[columns.start * 3..columns.end * 3]);
        }
        pixels
    } else {
        crate::resample::resize_region(source, source_size, placement.size, &placement.sampling, columns, rows)?
    };
    Ok(Patch { pixels, placement: part })
}

/// 用放大到蓋滿畫面並模糊、壓暗的原圖當底，主體不會被重新取樣。
fn blurred(source: &[u8], from: Size, canvas: Size) -> Result<Vec<u8>, &'static str> {
    let cover = 1.1
        * (f64::from(canvas.width) / f64::from(from.width))
            .max(f64::from(canvas.height) / f64::from(from.height));
    let offset = |from: u32, to: u32| {
        ((f64::from(from) * cover).round_ties_even() as usize).saturating_sub(to as usize) / 2
    };
    let offset = (
        offset(from.width, canvas.width),
        offset(from.height, canvas.height),
    );
    let background = crate::resample::linear_region(source, from, (cover, cover), offset, canvas)?;
    // 在縮小後的尺度上模糊再放大，比直接模糊整個畫面快一個量級。
    let small = Size {
        width: (canvas.width / 8).max(2),
        height: (canvas.height / 8).max(2),
    };
    let reduced = crate::resample::resize(&background, canvas, small, &Sampling::Area)?;
    let sigma = f64::from(canvas.width.max(canvas.height)) / 400.0;
    let soft = crate::resample::gaussian(&reduced, small, sigma)?;
    let scale = (
        f64::from(canvas.width) / f64::from(small.width),
        f64::from(canvas.height) / f64::from(small.height),
    );
    let mut output = crate::resample::linear_region(&soft, small, scale, (0, 0), canvas)?;
    for value in &mut output {
        *value = (f32::from(*value) * 0.6) as u8;
    }
    Ok(output)
}

/// 將已縮放的 BGR24 畫格放進黑底或延展邊緣的成品，不重新取樣。
pub fn compose(
    source: &[u8],
    canvas: Size,
    placement: &Placement,
    fill: Fill,
) -> Result<Vec<u8>, &'static str> {
    let source_bytes = row_bytes(placement.size)?.checked_mul(placement.size.height as usize);
    if source_bytes != Some(source.len()) {
        return Err("來源畫格長度與尺寸不符");
    }
    let mut output = blank(canvas)?;
    draw(&mut output, source, canvas, placement, fill);
    Ok(output)
}

fn blank(canvas: Size) -> Result<Vec<u8>, &'static str> {
    row_bytes(canvas)?;
    crate::resample::buffer(canvas.width as usize, canvas.height as usize, 0_u8)
}

fn draw(output: &mut [u8], source: &[u8], canvas: Size, placement: &Placement, fill: Fill) {
    let width = i64::from(canvas.width);
    let stride = placement.size.width as usize * 3;
    let source_width = i64::from(placement.size.width);
    let source_height = i64::from(placement.size.height);
    for (y, row) in output.chunks_exact_mut(canvas.width as usize * 3).enumerate() {
        let sy = (y as i64).saturating_sub(placement.y);
        if fill != Fill::Edge && !(0..source_height).contains(&sy) {
            continue;
        }
        let start = sy.clamp(0, source_height - 1) as usize * stride;
        let line = &source[start..start + stride];
        let left = placement.x.clamp(0, width);
        let right = placement.x.saturating_add(source_width).clamp(0, width);
        let (before, rest) = row.split_at_mut(left as usize * 3);
        let (middle, after) = rest.split_at_mut((right.max(left) - left) as usize * 3);
        if !middle.is_empty() {
            let from = (left - placement.x) as usize * 3;
            middle.copy_from_slice(&line[from..from + middle.len()]);
        }
        if fill == Fill::Edge {
            for pixel in before.as_chunks_mut::<3>().0 {
                pixel.copy_from_slice(&line[..3]);
            }
            for pixel in after.as_chunks_mut::<3>().0 {
                pixel.copy_from_slice(&line[stride - 3..]);
            }
        }
    }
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

/// 整張放進畫面：等比縮放到剛好碰到邊，置中。
pub fn whole(source: Size, canvas: Size) -> Result<Placement, &'static str> {
    let circle = |size: Size, radius: f64| Circle {
        x: f64::from(size.width) / 2.0,
        y: f64::from(size.height) / 2.0,
        radius,
    };
    let scale = (f64::from(canvas.width) / f64::from(source.width.max(1)))
        .min(f64::from(canvas.height) / f64::from(source.height.max(1)));
    placement(source, canvas, circle(source, 1.0), Some(circle(canvas, scale)))
}

/// 疊在畫面上的一塊：(x, y) 是中心、width 是寬度，都是佔畫面的比例；高度依來源的長寬比。
pub fn overlaid(source: Size, canvas: Size, (x, y): (f64, f64), width: f64) -> Result<Placement, &'static str> {
    let subject = Circle {
        x: f64::from(source.width) / 2.0,
        y: f64::from(source.height) / 2.0,
        radius: 1.0,
    };
    let target = Circle {
        x: x * f64::from(canvas.width),
        y: y * f64::from(canvas.height),
        radius: width * f64::from(canvas.width) / f64::from(source.width.max(1)),
    };
    placement(source, canvas, subject, Some(target))
}
