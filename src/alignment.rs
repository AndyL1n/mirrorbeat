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
