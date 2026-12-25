//! 照片匯入。所有讀照片的地方都走這裡：依內容而不是副檔名選解碼器，並限制尺寸。

mod avif;
mod exif;

use crate::alignment::Size;
use chrono::{DateTime, Local, NaiveDateTime};
use image::{
    metadata::Orientation, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage,
};
use lcms2::{Flags, InfoType, Intent, Locale, PixelFormat, Profile, Transform};
use std::{fs::File, io::Cursor, io::Read, path::Path};
use zune_heic::zune_core::{
    bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions,
};

/// 可匯入的副檔名，檔案對話框、拖放與專案檔檢查共用。
pub const EXTENSIONS: [&str; 11] = [
    "jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff", "heic", "heif", "jfif", "avif",
];
const MAX_FILE: u64 = 1 << 30;
const MAX_PIXELS: u64 = 178_956_970;
const MAX_SIDE: u32 = 65_535;

#[derive(Clone, Debug)]
pub struct Photo {
    pub size: Size,
    pub bgr: Vec<u8>,
}

impl Photo {
    /// 縮到長邊不超過 side；本來就比較小時原樣傳回。
    pub fn shrink(self, side: u32) -> Result<Photo, String> {
        let longest = self.size.width.max(self.size.height);
        if longest <= side {
            return Ok(self);
        }
        let scale = f64::from(side) / f64::from(longest);
        let (bgr, size) = crate::resample::reduce(&self.bgr, self.size, scale)?;
        Ok(Photo { size, bgr })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeSource {
    Taken,
    Edited,
    File,
}

impl TimeSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Taken => "EXIF 拍攝時間",
            Self::Edited => "EXIF 修改時間",
            Self::File => "檔案時間",
        }
    }
}

struct Decoded {
    image: DynamicImage,
    orientation: Orientation,
    profile: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    Heif,
    Avif,
    Other,
}

/// 開啟照片並轉成 sRGB 的 BGR24，已套用 EXIF 方向。
pub fn open_photo(path: &Path) -> Result<Photo, String> {
    let data = read(path)?;
    let Decoded {
        mut image,
        orientation,
        profile,
    } = match container(&data) {
        Container::Heif => decode_heif(&data)?,
        Container::Avif => avif::decode(&data)?,
        Container::Other => decode_common(&data)?,
    };
    image.apply_orientation(orientation);
    let size = Size {
        width: image.width(),
        height: image.height(),
    };
    let mut bgr = profile
        .and_then(|profile| to_srgb(&image, &profile))
        .unwrap_or_else(|| image.into_rgb8().into_raw());
    for pixel in bgr.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    Ok(Photo { size, bgr })
}

/// 拍攝時間：EXIF 原始拍攝時間（含次秒，連拍才分得出先後）、EXIF 修改時間、檔案時間。
pub fn capture_time(path: &Path) -> Result<(NaiveDateTime, TimeSource), String> {
    if let Ok(data) = read(path) {
        let found = exif_block(&data).and_then(|block| exif::Exif::parse(&block)?.time());
        if let Some(found) = found {
            return Ok(found);
        }
    }
    file_time(path)
}

/// 檔案最後修改的時間。
pub fn file_time(path: &Path) -> Result<(NaiveDateTime, TimeSource), String> {
    let modified = std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("無法讀取檔案時間：{error}"))?;
    Ok((
        DateTime::<Local>::from(modified).naive_local(),
        TimeSource::File,
    ))
}

/// 資料夾裡的照片，依檔名排序且不分大小寫。
pub fn list_photos(folder: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    list_files(folder, is_photo)
}

/// 資料夾裡符合條件的檔案，依檔名排序且不分大小寫。
pub fn list_files(folder: &Path, wanted: impl Fn(&Path) -> bool) -> Result<Vec<std::path::PathBuf>, String> {
    let entries = std::fs::read_dir(folder).map_err(|error| format!("無法讀取資料夾：{error}"))?;
    let mut found: Vec<_> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| wanted(path) && path.is_file())
        .collect();
    found.sort_by_key(|path| path.file_name().map(|name| name.to_string_lossy().to_lowercase()));
    Ok(found)
}

pub fn is_photo(path: &Path) -> bool {
    has_extension(path, &EXTENSIONS)
}

pub fn has_extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| allowed.contains(&extension.to_lowercase().as_str()))
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|error| format!("無法開啟照片：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("照片必須是一般檔案".into());
    }
    if metadata.len() > MAX_FILE {
        return Err("照片檔案過大".into());
    }
    let mut data = Vec::new();
    file.take(MAX_FILE)
        .read_to_end(&mut data)
        .map_err(|error| format!("無法讀取照片：{error}"))?;
    Ok(data)
}

fn container(data: &[u8]) -> Container {
    if data.get(4..8) != Some(b"ftyp") {
        return Container::Other;
    }
    let length = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let brands = data.get(8..length.clamp(8, data.len())).unwrap_or(&[]);
    let mut heif = false;
    for (index, brand) in brands.as_chunks::<4>().0.iter().enumerate() {
        match brand {
            _ if index == 1 => {} // 次版本號
            b"avif" | b"avis" => return Container::Avif,
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1" => {
                heif = true;
            }
            _ => {}
        }
    }
    if heif {
        Container::Heif
    } else {
        Container::Other
    }
}

/// 只開放照片會用到的格式；其他內容即使改名成 .jpg 也不解碼。
fn common_decoder(data: &[u8]) -> Result<impl ImageDecoder + '_, String> {
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Jpeg
                | ImageFormat::Png
                | ImageFormat::WebP
                | ImageFormat::Bmp
                | ImageFormat::Tiff
        )
    ) {
        return Err("不支援這種照片格式".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    check_size(width as usize, height as usize)?;
    Ok(decoder)
}

fn decode_common(data: &[u8]) -> Result<Decoded, String> {
    if data.starts_with(&[0xff, 0xd8]) && !jpeg_is_complete(data) {
        return Err("照片不完整，可能還沒下載完".into());
    }
    let mut decoder = common_decoder(data)?;
    // 描述檔或方向讀不出來時照樣顯示照片。
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut profile = decoder.icc_profile().unwrap_or(None);
    if profile.is_none() && is_tiff(data) {
        // 有些軟體把描述檔存成「未定義」型別，tiff 套件不接受。
        profile = exif::Exif::parse(data).and_then(|tiff| tiff.profile());
    }
    Ok(Decoded {
        image: DynamicImage::from_decoder(decoder).map_err(decode_error)?,
        orientation,
        profile,
    })
}

/// 解碼器會把缺少的部分補成灰色，所以要自己確認影像資料有結尾標記。
fn jpeg_is_complete(data: &[u8]) -> bool {
    let mut position = 2;
    while let Some(&[0xff, marker, high, low]) = data.get(position..position + 4) {
        match marker {
            0xff => position += 1, // 填充位元組
            0xda => return data[position..].windows(2).any(|bytes| bytes == [0xff, 0xd9]),
            _ => position += 2 + usize::from(u16::from_be_bytes([high, low])),
        }
    }
    false
}

fn heif_decoder(data: &[u8]) -> zune_heic::HeifDecoder<ZCursor<&[u8]>> {
    let options = DecoderOptions::default()
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize);
    zune_heic::HeifDecoder::new_with_options(ZCursor::new(data), options)
}

/// HEIF 的旋轉寫在容器裡，解碼時已經套用；規格要求忽略 EXIF 的方向，否則會轉兩次。
fn decode_heif(data: &[u8]) -> Result<Decoded, String> {
    let error = |error| format!("無法解碼 HEIC：{error:?}");
    let mut decoder = heif_decoder(data);
    decoder.decode_headers().map_err(error)?;
    let (width, height) = decoder.width().zip(decoder.height()).ok_or("HEIC 缺少尺寸")?;
    check_size(width, height)?;
    let pixels = decoder.decode().map_err(error)?;
    let (width, height) = decoder.width().zip(decoder.height()).ok_or("HEIC 缺少尺寸")?;
    let (width, height) = (width as u32, height as u32);
    let image = match decoder.colorspace() {
        Some(ColorSpace::RGB) => {
            RgbImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgb8)
        }
        Some(ColorSpace::RGBA) => {
            image::RgbaImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgba8)
        }
        Some(ColorSpace::Luma) => {
            image::GrayImage::from_raw(width, height, pixels).map(DynamicImage::ImageLuma8)
        }
        Some(ColorSpace::LumaA) => {
            image::GrayAlphaImage::from_raw(width, height, pixels).map(DynamicImage::ImageLumaA8)
        }
        _ => None,
    };
    Ok(Decoded {
        image: image.ok_or("不支援這張 HEIC 的色彩格式")?,
        orientation: Orientation::NoTransforms,
        profile: decoder.icc_data().cloned(),
    })
}

fn exif_block(data: &[u8]) -> Option<Vec<u8>> {
    match container(data) {
        Container::Heif => {
            let mut decoder = heif_decoder(data);
            decoder.decode_headers().ok()?;
            decoder.exif_data().cloned()
        }
        Container::Avif => avif::exif(data),
        // TIFF 照片本身就是 EXIF 所用的結構。
        Container::Other if is_tiff(data) => Some(data.to_vec()),
        Container::Other => common_decoder(data).ok()?.exif_metadata().ok()?,
    }
}

fn is_tiff(data: &[u8]) -> bool {
    data.starts_with(b"II*\0") || data.starts_with(b"MM\0*")
}

fn check_size(width: usize, height: usize) -> Result<(), String> {
    if width == 0 || height == 0 || width as u64 * height as u64 > MAX_PIXELS {
        return Err("照片尺寸超出可解碼範圍".into());
    }
    Ok(())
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
