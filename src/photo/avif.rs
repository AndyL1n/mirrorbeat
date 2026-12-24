use super::{check_size, Decoded};
use image::{metadata::Orientation, DynamicImage, RgbImage};
use re_rav1d::dav1d::{
    pixel::{MatrixCoefficients, YUVRange},
    Decoder, Error, Picture, PixelLayout, PlanarImageComponent as Component, Settings,
};

/// 主影像在容器裡的描述：色彩描述檔、旋轉與鏡射。
#[derive(Default)]
struct Properties {
    profile: Option<Vec<u8>>,
    quarter_turns: u8,
    mirror: Option<u8>,
}

pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    let file = avif_parse::read_avif(&mut &data[..])
        .map_err(|error| format!("無法解析 AVIF：{error}"))?;
    let header = file
        .primary_item_metadata()
        .map_err(|error| format!("無法解析 AVIF：{error}"))?;
    let size = [header.max_frame_width, header.max_frame_height].map(|side| side.get() as usize);
    check_size(size[0], size[1])?;
    let picture = decode_picture(file.primary_item.to_vec())
        .map_err(|error| format!("無法解碼 AVIF：{error}"))?;
    let properties = properties(data).unwrap_or_default();
    let mut image = to_rgb(&picture)?;
    // 規格的順序：先逆時針旋轉，再鏡射。
    image = match properties.quarter_turns {
        1 => image.rotate270(),
        2 => image.rotate180(),
        3 => image.rotate90(),
        _ => image,
    };
    image = match properties.mirror {
        Some(0) => image.flipv(),
        Some(_) => image.fliph(),
        None => image,
    };
    Ok(Decoded {
        image,
        orientation: Orientation::NoTransforms,
        profile: properties.profile,
    })
}

/// AVIF 的 EXIF 是獨立項目，用 TIFF 標頭定位即可；日期欄位會再驗證。
pub fn exif(data: &[u8]) -> Option<Vec<u8>> {
    let start = data
        .windows(8)
        .position(|bytes| bytes == b"II*\0\x08\0\0\0" || bytes == b"MM\0*\0\0\0\x08")?;
    Some(data[start..data.len().min(start + (1 << 16))].to_vec())
}

fn decode_picture(data: Vec<u8>) -> Result<Picture, Error> {
    let mut settings = Settings::new();
    settings.set_max_frame_delay(1);
    settings.set_frame_size_limit(super::MAX_PIXELS as u32);
    let mut decoder = Decoder::with_settings(&settings)?;
    match decoder.send_data(data, None, None, None) {
        Err(Error::Again) | Ok(()) => {}
        Err(error) => return Err(error),
    }
    loop {
        match decoder.get_picture() {
            Err(Error::Again) => match decoder.send_pending_data() {
                Err(Error::Again) | Ok(()) => return decoder.get_picture(),
                Err(error) => return Err(error),
            },
            result => return result,
        }
    }
}

fn to_rgb(picture: &Picture) -> Result<DynamicImage, String> {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    check_size(width, height)?;
    let wide = picture.bit_depth() > 8;
    let peak = ((1_u32 << picture.bit_depth()) - 1) as f32;
    let limited = picture.color_range() == YUVRange::Limited;
    let layout = picture.pixel_layout();
    let sample = |component: Component, plane: &[u8], x: usize, y: usize| -> f32 {
        let stride = picture.stride(component) as usize;
        if wide {
            let offset = y * stride + x * 2;
            f32::from(u16::from_le_bytes([plane[offset], plane[offset + 1]]))
        } else {
            f32::from(plane[y * stride + x])
        }
    };
    let luma = picture.plane(Component::Y);
    let scale = peak / 255.0;
    let (black, luma_range, chroma_range) = if limited {
        (16.0 * scale, 219.0 * scale, 224.0 * scale)
    } else {
        (0.0, peak, peak)
    };
    if layout == PixelLayout::I400 {
        let gray = (0..width * height)
            .map(|index| {
                let value = sample(Component::Y, &luma, index % width, index / width);
                to_byte((value - black) / luma_range)
            })
            .collect();
        return image::GrayImage::from_raw(width as u32, height as u32, gray)
            .map(DynamicImage::ImageLuma8)
            .ok_or_else(|| "AVIF 尺寸不符".into());
    }

    let (half_x, half_y) = match layout {
        PixelLayout::I420 => (true, true),
        PixelLayout::I422 => (true, false),
        _ => (false, false),
    };
    let planes = [picture.plane(Component::U), picture.plane(Component::V)];
    let chroma_width = if half_x { width.div_ceil(2) } else { width };
    let chroma_height = if half_y { height.div_ceil(2) } else { height };
    // 色度取樣點在兩個亮度像素中間，鄰近兩點以 3:1 內插。
    let neighbours = |position: usize, half: bool, count: usize| {
        if !half {
            return (position, position);
        }
        let near = position / 2;
        let far = if position % 2 == 0 {
            near.saturating_sub(1)
        } else {
            (near + 1).min(count - 1)
        };
        (near, far)
    };
    let matrix = picture.matrix_coefficients();
    let (kr, kb) = match matrix {
        MatrixCoefficients::BT709 => (0.2126, 0.0722),
        MatrixCoefficients::BT2020NonConstantLuminance
        | MatrixCoefficients::BT2020ConstantLuminance => (0.2627, 0.0593),
        _ => (0.299, 0.114),
    };
    let kg = 1.0 - kr - kb;
    let middle = (peak + 1.0) / 2.0;
    let mut rgb = vec![0; width * height * 3];
    for (y, row) in rgb.chunks_exact_mut(width * 3).enumerate() {
        let (near_y, far_y) = neighbours(y, half_y, chroma_height);
        for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (near_x, far_x) = neighbours(x, half_x, chroma_width);
            let light = sample(Component::Y, &luma, x, y);
            let [u, v] = [(Component::U, &planes[0]), (Component::V, &planes[1])].map(
                |(component, plane)| {
                    let line = |y| {
                        0.75 * sample(component, plane, near_x, y)
                            + 0.25 * sample(component, plane, far_x, y)
                    };
                    0.75 * line(near_y) + 0.25 * line(far_y)
                },
            );
            *pixel = if matrix == MatrixCoefficients::Identity {
                [v, light, u].map(|value| to_byte((value - black) / luma_range))
            } else {
                let light = (light - black) / luma_range;
                let blue = (u - middle) / chroma_range;
                let red = (v - middle) / chroma_range;
                [
                    light + 2.0 * (1.0 - kr) * red,
                    light - 2.0 * (kb * (1.0 - kb) * blue + kr * (1.0 - kr) * red) / kg,
                    light + 2.0 * (1.0 - kb) * blue,
                ]
                .map(to_byte)
            };
        }
    }
    RgbImage::from_raw(width as u32, height as u32, rgb)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| "AVIF 尺寸不符".into())
}

fn to_byte(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

fn number(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |value, byte| value << 8 | usize::from(*byte))
}

/// 依序列出一層的 box：類型與內容。長度不合理就停止。
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (header, long) = match number(data.get(..4)?) {
            1 => (16, number(data.get(8..16)?)),
            0 => (8, data.len()),
            size => (8, size),
        };
        let kind = data.get(4..8)?;
        let content = data.get(header..long)?;
        data = &data[long..];
        Some((kind, content))
    })
}

fn find<'a>(data: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    boxes(data).find(|(name, _)| *name == kind).map(|(_, content)| content)
}

fn properties(data: &[u8]) -> Option<Properties> {
    let meta = find(data, b"meta")?.get(4..)?;
    let primary = find(meta, b"pitm")?;
    let primary = number(if primary.first()? == &0 { primary.get(4..6)? } else { primary.get(4..8)? });
    let section = find(meta, b"iprp")?;
    let all: Vec<_> = boxes(find(section, b"ipco")?).collect();
    let links = find(section, b"ipma")?;
    let wide_items = *links.first()? > 0;
    let wide_links = links.get(3)? & 1 == 1;
    let count = number(links.get(4..8)?);
    let mut rest = links.get(8..)?;
    let mut take = |length: usize| -> Option<usize> {
        let value = number(rest.get(..length)?);
        rest = &rest[length..];
        Some(value)
    };
    let mut found = Properties::default();
    for _ in 0..count {
        let item = take(if wide_items { 4 } else { 2 })?;
        for _ in 0..take(1)? {
            let index = if wide_links { take(2)? & 0x7fff } else { take(1)? & 0x7f };
            let Some((kind, content)) = index.checked_sub(1).and_then(|index| all.get(index)) else {
                continue;
            };
            if item != primary {
                continue;
            }
            match *kind {
                b"irot" => found.quarter_turns = content.first()? & 3,
                b"imir" => found.mirror = Some(content.first()? & 1),
                b"colr" if matches!(content.get(..4)?, b"prof" | b"rICC") => {
                    found.profile = Some(content[4..].to_vec());
                }
                _ => {}
            }
        }
    }
    Some(found)
}
