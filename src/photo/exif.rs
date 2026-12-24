use super::TimeSource;
use chrono::{Duration, NaiveDateTime};

const DATE_TIME: u16 = 306;
const ICC_PROFILE: u16 = 34_675;
const EXIF_IFD: u16 = 34_665;
const DATE_TIME_ORIGINAL: u16 = 36_867;
const SUB_SECOND_ORIGINAL: u16 = 37_521;

/// 只讀拍攝時間需要的欄位。內容不可信，每次存取都檢查範圍。
pub struct Exif<'a> {
    data: &'a [u8],
    little: bool,
}

impl<'a> Exif<'a> {
    pub fn parse(block: &'a [u8]) -> Option<Self> {
        // 各容器在 TIFF 標頭前可能還有「Exif\0\0」或位移欄位。
        let start = block
            .windows(4)
            .take(32)
            .position(|bytes| bytes == b"II*\0" || bytes == b"MM\0*")?;
        let data = &block[start..];
        Some(Self {
            data,
            little: data[0] == b'I',
        })
    }

    pub fn time(&self) -> Option<(NaiveDateTime, TimeSource)> {
        let first = self.long(4)? as usize;
        let original = self.entry(first, EXIF_IFD).and_then(|entry| {
            let directory = self.long(entry + 8)? as usize;
            let mut time = parse_time(&self.text(directory, DATE_TIME_ORIGINAL)?)?;
            let fraction = self
                .text(directory, SUB_SECOND_ORIGINAL)
                .and_then(|digits| format!("0.{}", digits.trim()).parse::<f64>().ok());
            if let Some(fraction) = fraction.filter(|value| (0.0..1.0).contains(value)) {
                time += Duration::microseconds((fraction * 1e6) as i64);
            }
            Some((time, TimeSource::Taken))
        });
        original.or_else(|| {
            let time = parse_time(&self.text(first, DATE_TIME)?)?;
            Some((time, TimeSource::Edited))
        })
    }

    /// TIFF 內嵌的 ICC 描述檔。
    pub fn profile(&self) -> Option<Vec<u8>> {
        let entry = self.entry(self.long(4)? as usize, ICC_PROFILE)?;
        let (length, start) = (self.long(entry + 4)? as usize, self.long(entry + 8)? as usize);
        Some(self.data.get(start..start.checked_add(length)?)?.to_vec())
    }

    fn bytes<const N: usize>(&self, offset: usize) -> Option<[u8; N]> {
        self.data.get(offset..offset.checked_add(N)?)?.try_into().ok()
    }

    fn short(&self, offset: usize) -> Option<u16> {
        let bytes = self.bytes(offset)?;
        Some(if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn long(&self, offset: usize) -> Option<u32> {
        let bytes = self.bytes(offset)?;
        Some(if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }

    fn entry(&self, directory: usize, tag: u16) -> Option<usize> {
        let count = usize::from(self.short(directory)?);
        (0..count)
            .map(|index| directory + 2 + index * 12)
            .find(|entry| self.short(*entry) == Some(tag))
    }

    fn text(&self, directory: usize, tag: u16) -> Option<String> {
        let entry = self.entry(directory, tag)?;
        if self.short(entry + 2)? != 2 {
            return None;
        }
        let length = self.long(entry + 4)? as usize;
        let start = if length <= 4 {
            entry + 8
        } else {
            self.long(entry + 8)? as usize
        };
        let bytes = self.data.get(start..start.checked_add(length.min(64))?)?;
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }
}

fn parse_time(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y:%m:%d %H:%M:%S").ok()
}
