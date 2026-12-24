use crate::alignment::Size;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use lcms2::{Flags, InfoType, Intent, Locale, PixelFormat, Profile, Transform};
use std::{fs::File, io::BufReader, path::Path};

pub struct Photo {
    pub size: Size,
    pub bgr: Vec<u8>,
}

pub fn open_photo(path: &Path) -> Result<Photo, String> {
    let file = File::open(path).map_err(|error| format!("無法開啟照片：{error}"))?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("照片必須是一般檔案".into());
    }
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    if !matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)) {
        return Err("目前 Rust 匯入支援 JPEG 和 PNG".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 64_000_000 {
        return Err("照片像素數超出可解碼範圍".into());
    }
    let orientation = decoder.orientation().map_err(decode_error)?;
    let profile = decoder.icc_profile().map_err(decode_error)?;
    let mut photo = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    photo.apply_orientation(orientation);
    let size = Size {
        width: photo.width(),
        height: photo.height(),
    };
    let mut rgb = profile
        .and_then(|profile| to_srgb(&photo, &profile))
        .unwrap_or_else(|| photo.into_rgb8().into_raw());
    for pixel in rgb.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    Ok(Photo { size, bgr: rgb })
}

/// 依內嵌的 ICC 描述檔轉成 sRGB。描述檔本來就是 sRGB 時回傳 None，讓像素原封不動；
/// 壞掉或與影像不符時也回傳 None：顏色略偏總比整張讀不進來好。
fn to_srgb(photo: &DynamicImage, profile: &[u8]) -> Option<Vec<u8>> {
    let input = Profile::new_icc(profile).ok()?;
    let name = input.info(InfoType::Description, Locale::none())?;
    if name.to_lowercase().contains("srgb") {
        return None;
    }
    let gray = !photo.color().has_color();
    let (format, pixels) = if gray {
        (PixelFormat::GRAY_8, photo.to_luma8().into_raw())
    } else {
        (PixelFormat::RGB_8, photo.to_rgb8().into_raw())
    };
    let transform = Transform::<u8, u8>::new_flags(
        &input,
        format,
        &Profile::new_srgb(),
        PixelFormat::RGB_8,
        Intent::RelativeColorimetric,
        Flags::BLACKPOINT_COMPENSATION,
    )
    .ok()?;
    let mut rgb = vec![0; pixels.len() * if gray { 3 } else { 1 }];
    transform.transform_pixels(&pixels, &mut rgb);
    Some(rgb)
}

fn decode_error(error: image::ImageError) -> String {
    format!("無法解碼照片：{error}")
}
