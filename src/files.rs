//! 寫檔與複製的共同做法。中途當機、取消或磁碟滿了，都不能弄壞原本的檔案或留下半個檔案。

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const BLOCK: usize = 1 << 20;

/// 先寫到旁邊再換名，取代原本的檔案。
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".tmp");
    let result = File::create(&partial)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, path));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

fn read_block(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// 逐位元組複製成新檔，保留修改時間，回傳位元組數。目的地已經存在就失敗，不會蓋掉它。
pub fn copy(source: &Path, target: &Path, cancel: &AtomicBool) -> Result<u64, String> {
    let describe = |error: io::Error| format!("無法複製 {}：{error}", source.display());
    let mut input = File::open(source).map_err(describe)?;
    let mut output = File::create_new(target).map_err(describe)?;
    let mut work = || {
        let mut buffer = vec![0; BLOCK];
        let mut total = 0;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::CANCELLED.to_owned());
            }
            let count = read_block(&mut input, &mut buffer).map_err(describe)?;
            output.write_all(&buffer[..count]).map_err(describe)?;
            total += count as u64;
            if count < buffer.len() {
                break;
            }
        }
        // 有些檔案系統不能設定時間；那只影響之後能不能認出同一份檔案。
        if let Ok(modified) = input.metadata().and_then(|metadata| metadata.modified()) {
            let _ = output.set_modified(modified);
        }
        Ok(total)
    };
    let result = work();
    drop(output);
    if result.is_err() {
        let _ = fs::remove_file(target);
    }
    result
}

/// 兩個檔案的內容是否完全相同。讀不到就當作不同。
pub fn same_content(first: &Path, second: &Path, cancel: &AtomicBool) -> bool {
    let compare = || -> io::Result<bool> {
        let (mut first, mut second) = (File::open(first)?, File::open(second)?);
        if first.metadata()?.len() != second.metadata()?.len() {
            return Ok(false);
        }
        let (mut left, mut right) = (vec![0; BLOCK], vec![0; BLOCK]);
        loop {
            let count = read_block(&mut first, &mut left)?;
            if cancel.load(Ordering::Relaxed)
                || read_block(&mut second, &mut right)? != count
                || left[..count] != right[..count]
            {
                return Ok(false);
            }
            if count < left.len() {
                return Ok(true);
            }
        }
    };
    compare().unwrap_or(false)
}
