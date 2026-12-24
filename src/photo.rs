use crate::alignment::Size;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use lcms2::{Flags, Intent, PixelFormat, Profile, Transform};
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
    let gray = matches!(
        photo.color(),
        image::ColorType::L8
            | image::ColorType::La8
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let mut rgb = if let Some(profile) = profile {
        let input =
            Profile::new_icc(&profile).map_err(|error| format!("無法開啟 ICC 描述檔：{error}"))?;
        let srgb = Profile::new_srgb();
        let format = if gray {
            PixelFormat::GRAY_8
        } else {
            PixelFormat::RGB_8
        };
        let transform = Transform::<u8, u8>::new_flags(
            &input,
            format,
            &srgb,
            PixelFormat::RGB_8,
            Intent::RelativeColorimetric,
            Flags::BLACKPOINT_COMPENSATION,
        )
        .map_err(|error| format!("無法將照片轉為 sRGB：{error}"))?;
        if gray {
            let luma = photo.into_luma8();
            let mut rgb = vec![0; luma.as_raw().len() * 3];
            transform.transform_pixels(luma.as_raw(), &mut rgb);
            rgb
        } else {
            let mut rgb = photo.into_rgb8().into_raw();
            transform.transform_in_place(&mut rgb);
            rgb
        }
    } else {
        photo.into_rgb8().into_raw()
    };
    for pixel in rgb.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    Ok(Photo { size, bgr: rgb })
}

fn decode_error(error: image::ImageError) -> String {
    format!("無法解碼照片：{error}")
}
