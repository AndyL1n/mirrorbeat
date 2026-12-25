//! 解開 ZIP。只支援官方發行檔用到的寫法：單一檔案、沒有加密、小於 4 GB，內容原樣存放或以 Deflate 壓縮。
//!
//! 壓縮檔是外來的資料：名稱只收單純的相對路徑，連結與裝置一律拒絕，大小與檢查碼都要和目錄寫的一樣。

use crate::CANCELLED;
use flate2::{read::DeflateDecoder, Crc};
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    str,
    sync::atomic::{AtomicBool, Ordering},
};

const DAMAGED: &str = "壓縮檔不完整或已經損壞";
const UNSUPPORTED: &str = "不支援這種壓縮檔";

/// 目錄的結尾（End of central directory）除了註解以外的長度。
const END: usize = 22;
/// 目錄本身的上限。官方發行檔只有幾百個檔案，目錄不到 100 KB。
const DIRECTORY: u64 = 8 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// 用「/」分隔的相對路徑，每一層都已經確認是普通的名稱。
    pub name: String,
    /// 解開之後的位元組數。
    pub size: u64,
    packed: u64,
    deflated: bool,
    crc: u32,
    /// 這個檔案從壓縮檔的哪裡開始。
    place: u64,
}

fn short(data: &[u8], place: usize) -> u64 {
    u16::from_le_bytes([data[place], data[place + 1]]).into()
}

fn long(data: &[u8], place: usize) -> u64 {
    u32::from_le_bytes([data[place], data[place + 1], data[place + 2], data[place + 3]]).into()
}

/// 每一層都要是普通的名稱，解開時才不會跑到別的資料夾。
/// Windows 會去掉結尾的點與空白、把冒號後面當成另一個資料流，還把 NUL 之類的名稱當成裝置。
fn is_plain(name: &str) -> bool {
    name.split('/').all(|part| {
        let device = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let numbered = ["COM", "LPT"].iter().any(|kind| {
            device.strip_prefix(kind).is_some_and(|number| number.chars().count() == 1)
        });
        !part.is_empty()
            && !part.ends_with(['.', ' '])
            && !part.chars().any(|letter| letter.is_control() || r#"<>:"/\|?*"#.contains(letter))
            && !["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&&*device)
            && !numbered
    })
}

/// 列出裡面的檔案，不含資料夾。
pub fn files(archive: &mut (impl Read + Seek)) -> Result<Vec<Entry>, String> {
    let damaged = |_: io::Error| DAMAGED.to_owned();
    // 目錄放在檔案最後面，它的結尾之後只剩註解。
    let length = archive.seek(SeekFrom::End(0)).map_err(damaged)?;
    let tail = length.min(END as u64 + u64::from(u16::MAX));
    archive.seek(SeekFrom::Start(length - tail)).map_err(damaged)?;
    let mut data = Vec::new();
    archive.by_ref().take(tail).read_to_end(&mut data).map_err(damaged)?;
    let is_end = |place: &usize| {
        let end = &data[*place..];
        end.starts_with(b"PK\x05\x06") && short(end, 20) as usize == end.len() - END
    };
    let last = data.len().checked_sub(END).ok_or(DAMAGED)?;
    let place = (0..=last).rev().find(is_end).ok_or(DAMAGED)?;
    let end = &data[place..];
    let (disks, here, total) = (short(end, 4) + short(end, 6), short(end, 8), short(end, 10));
    let (size, start) = (long(end, 12), long(end, 16));
    if disks != 0 || here != total || total == u64::from(u16::MAX) || size > DIRECTORY {
        return Err(UNSUPPORTED.into()); // 分割成好幾個檔案，或是 ZIP64。
    }
    if start + size > length - tail + place as u64 {
        return Err(DAMAGED.into());
    }

    archive.seek(SeekFrom::Start(start)).map_err(damaged)?;
    let mut directory = vec![0; size as usize];
    archive.read_exact(&mut directory).map_err(damaged)?;
    let mut rest = &directory[..];
    let mut found = Vec::new();
    for _ in 0..total {
        let header = rest.get(..46).filter(|header| header.starts_with(b"PK\x01\x02")).ok_or(DAMAGED)?;
        let [name, extra, comment] = [28, 30, 32].map(|place| short(header, place) as usize);
        let text = rest.get(46..46 + name).ok_or(DAMAGED)?;
        let next = rest.get(46 + name + extra + comment..).ok_or(DAMAGED)?;
        let text = str::from_utf8(text).map_err(|_| UNSUPPORTED)?;
        let (path, folder) = text.strip_suffix('/').map_or((text, false), |path| (path, true));
        if !is_plain(path) {
            return Err(format!("壓縮檔裡有不能使用的檔名：{}", path.escape_debug()));
        }
        let (encrypted, method) = (short(header, 8) & 0x2041 != 0, short(header, 10));
        // Unix 的檔案類型放在最前面四個位元：0 是沒有記錄，4 是資料夾，8 是一般檔案，其餘是連結或裝置。
        // 0x400 是 Windows 的重新分析點，也就是連結。
        let kind = long(header, 38);
        if encrypted || ![0, 8].contains(&method) || ![0, 4, 8].contains(&(kind >> 28)) || kind & 0x400 != 0 {
            return Err(UNSUPPORTED.into());
        }
        if !folder {
            found.push(Entry {
                name: path.into(),
                size: long(header, 24),
                packed: long(header, 20),
                deflated: method == 8,
                crc: long(header, 16) as u32,
                place: long(header, 42),
            });
        }
        rest = next;
    }
    Ok(found)
}

/// 解開一個檔案並核對內容。寫入失敗的原因由 describe 說明，和壓縮檔損壞分開。
pub fn extract(
    archive: &mut (impl Read + Seek),
    entry: &Entry,
    output: &mut impl Write,
    cancel: &AtomicBool,
    describe: impl Fn(io::Error) -> String,
) -> Result<(), String> {
    let damaged = |_: io::Error| DAMAGED.to_owned();
    let mut header = [0; 30];
    archive.seek(SeekFrom::Start(entry.place)).map_err(damaged)?;
    archive.read_exact(&mut header).map_err(damaged)?;
    if !header.starts_with(b"PK\x03\x04") {
        return Err(DAMAGED.into());
    }
    // 這裡的附加欄位可以和目錄裡的不一樣長。
    let skip = short(&header, 26) + short(&header, 28);
    archive.seek(SeekFrom::Current(skip as i64)).map_err(damaged)?;
    let packed = archive.by_ref().take(entry.packed);
    let content: &mut dyn Read = if entry.deflated { &mut DeflateDecoder::new(packed) } else { &mut { packed } };
    // 多讀一個位元組，內容比目錄寫的長時才看得出來，也不會無止境地寫下去。
    let mut content = content.take(entry.size + 1);
    let (mut crc, mut size) = (Crc::new(), 0);
    let mut buffer = vec![0; 1 << 17];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        let count = content.read(&mut buffer).map_err(damaged)?;
        if count == 0 {
            break;
        }
        crc.update(&buffer[..count]);
        size += count as u64;
        if size > entry.size {
            break;
        }
        output.write_all(&buffer[..count]).map_err(&describe)?;
    }
    if size != entry.size || crc.sum() != entry.crc {
        return Err(DAMAGED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Cursor;

    /// 一個項目在目錄裡的欄位；測試再逐一改成有問題的樣子。
    struct Part {
        name: Vec<u8>,
        content: Vec<u8>,
        deflated: bool,
        flags: u16,
        method: Option<u16>,
        attributes: u32,
        /// 目錄寫的大小與檢查碼，None 就照實寫。
        size: Option<u32>,
        crc: Option<u32>,
        place: Option<u32>,
    }

    fn part(name: &str, content: &[u8]) -> Part {
        Part {
            name: name.into(),
            content: content.into(),
            deflated: true,
            flags: 0,
            method: None,
            attributes: 0,
            size: None,
            crc: None,
            place: None,
        }
    }

    fn pack(parts: &[Part]) -> Vec<u8> {
        let (mut data, mut directory) = (Vec::new(), Vec::new());
        for part in parts {
            let place = data.len() as u32;
            let packed = if part.deflated {
                let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(&part.content).unwrap();
                encoder.finish().unwrap()
            } else {
                part.content.clone()
            };
            let mut crc = Crc::new();
            crc.update(&part.content);
            let method = part.method.unwrap_or(if part.deflated { 8 } else { 0 });
            let mut fields = Vec::new();
            for value in [part.flags, method, 0, 0] {
                fields.extend(value.to_le_bytes());
            }
            fields.extend(part.crc.unwrap_or(crc.sum()).to_le_bytes());
            fields.extend((packed.len() as u32).to_le_bytes());
            fields.extend(part.size.unwrap_or(part.content.len() as u32).to_le_bytes());
            fields.extend((part.name.len() as u16).to_le_bytes());
            // 檔案前面的附加欄位有五個位元組，目錄裡的沒有。
            data.extend(b"PK\x03\x04\x14\0");
            data.extend(&fields);
            data.extend([5, 0]);
            data.extend(&part.name);
            data.extend(b"extra");
            data.extend(packed);
            directory.extend(b"PK\x01\x02\x14\x03\x14\0");
            directory.extend(&fields);
            directory.extend([0; 8]);
            directory.extend(part.attributes.to_le_bytes());
            directory.extend(part.place.unwrap_or(place).to_le_bytes());
            directory.extend(&part.name);
        }
        let start = data.len() as u32;
        data.extend(&directory);
        data.extend(b"PK\x05\x06\0\0\0\0");
        data.extend([(parts.len() as u16).to_le_bytes(); 2].concat());
        data.extend((directory.len() as u32).to_le_bytes());
        data.extend(start.to_le_bytes());
        data.extend(b"\x07\0comment");
        data
    }

    fn unpack(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut archive = Cursor::new(data);
        let mut unpacked = Vec::new();
        for entry in files(&mut archive)? {
            let mut output = Vec::new();
            extract(&mut archive, &entry, &mut output, &AtomicBool::new(false), |error| error.to_string())?;
            unpacked.push((entry.name, output));
        }
        Ok(unpacked)
    }

    #[test]
    fn stored_and_deflated_files_come_back_unchanged() {
        let long: Vec<u8> = (0..300_000_u64).map(|value| (value * value % 251) as u8).collect();
        let mut stored = part("folder/原樣.txt", b"stored");
        stored.deflated = false;
        let mut folder = part("folder/", b"");
        (folder.deflated, folder.attributes) = (false, 0o040_755 << 16 | 0x10);
        let mut regular = part("folder/deep/long.bin", &long);
        regular.attributes = 0o100_644 << 16;
        let expected = [("folder/原樣.txt", b"stored".to_vec()), ("folder/deep/long.bin", long), ("empty", Vec::new())];
        let unpacked = unpack(&pack(&[folder, stored, regular, part("empty", b"")])).unwrap();
        assert_eq!(unpacked, expected.map(|(name, content)| (name.to_owned(), content)));
        assert_eq!(unpack(&pack(&[])), Ok(Vec::new()));
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for name in [
            "../evil.exe", "a/../../evil.exe", "/evil.exe", "//server/share/evil.exe", "C:/evil.exe", "C:evil.exe",
            "a\\..\\evil.exe", "a//evil.exe", "./evil.exe", "a/.", "file.txt:hidden", "NUL", "a/con.txt", "Com1.dll",
            "lpt9", "aux .txt", "dots...", "space ", "line\nbreak", "zero\0", "what?", "", "/",
        ] {
            assert!(unpack(&pack(&[part(name, b"x")])).unwrap_err().contains("檔名"), "{name:?}");
        }
        for name in ["console.txt", "com10.dll", "a..b", ".hidden", "中文 檔名.txt", "COMMON"] {
            assert!(unpack(&pack(&[part(name, b"x")])).is_ok(), "{name}");
        }
        let mut wrong = part("", b"x");
        wrong.name = b"\xff\xfe".to_vec();
        assert_eq!(unpack(&pack(&[wrong])), Err(UNSUPPORTED.into()));
    }

    #[test]
    fn links_devices_and_unknown_formats_are_refused() {
        let changes: [fn(&mut Part); 8] = [
            |part| part.attributes = 0o120_777 << 16, // 符號連結
            |part| part.attributes = 0o060_644 << 16, // 裝置
            |part| part.attributes = 0x400,           // Windows 的連結
            |part| part.flags = 1,                    // 加密
            |part| part.flags = 0x41,
            |part| part.method = Some(12), // bzip2
            |part| part.method = Some(9),
            |part| part.method = Some(93), // zstd
        ];
        for change in changes {
            let mut part = part("file", b"content");
            change(&mut part);
            assert_eq!(unpack(&pack(&[part])), Err(UNSUPPORTED.into()));
        }
    }

    #[test]
    fn sizes_and_checksums_must_match_the_directory() {
        let changes: [fn(&mut Part); 6] = [
            |part| part.crc = Some(1),
            |part| part.size = Some(6),
            |part| part.size = Some(8),
            |part| part.size = Some(u32::MAX - 1),
            |part| part.place = Some(7),
            |part| part.place = Some(u32::MAX - 1),
        ];
        for change in changes {
            for deflated in [true, false] {
                let mut part = part("file", b"content");
                part.deflated = deflated;
                change(&mut part);
                assert_eq!(unpack(&pack(&[part])), Err(DAMAGED.into()));
            }
        }
    }

    #[test]
    fn cut_or_changed_archives_never_panic() {
        let whole = pack(&[part("first.txt", b"first"), part("second.txt", &[7; 5000])]);
        let expected = unpack(&whole).unwrap();
        for length in 0..whole.len() {
            assert!(unpack(&whole[..length]).is_err(), "{length}");
        }
        for place in 0..whole.len() {
            for value in [0, 0xff, whole[place] ^ 1] {
                let mut changed = whole.clone();
                changed[place] = value;
                // 時間、版本之類用不到的欄位改了沒關係，但是內容只能是原本的，或是失敗。
                if let Ok(unpacked) = unpack(&changed) {
                    let contents = |files: &[(String, Vec<u8>)]| files.iter().map(|file| file.1.clone()).collect::<Vec<_>>();
                    assert!(unpacked.is_empty() || contents(&unpacked) == contents(&expected), "{place} {value}");
                }
            }
        }
    }

    #[test]
    fn unpacking_can_be_cancelled_and_reports_a_full_disk() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut archive = Cursor::new(pack(&[part("file", b"content")]));
        let entry = files(&mut archive).unwrap().remove(0);
        let mut extract = |cancel| extract(&mut archive, &entry, &mut Full, &AtomicBool::new(cancel), |_| "滿了".into());
        assert_eq!((extract(true), extract(false)), (Err(CANCELLED.into()), Err("滿了".into())));
    }
}
