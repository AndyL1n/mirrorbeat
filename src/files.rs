//! 寫檔與複製的共同做法。中途當機、取消或磁碟滿了，都不能弄壞原本的檔案或留下半個檔案。

use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const BLOCK: usize = 1 << 20;

/// 這個使用者的資料夾，放設定、音樂素材庫、自動備份與安裝的工具。
/// 只收絕對路徑，才不會跟著目前目錄跑到別人的資料夾裡。
pub fn user_folder() -> Option<PathBuf> {
    let root = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    root.is_absolute().then(|| root.join("MirrorBeat"))
}

/// 刪掉自己建立的資料夾。剛結束的程式和防毒軟體可能還沒放開檔案，等一下再試。
pub fn remove_folder(folder: &Path) {
    for _ in 0..20 {
        if fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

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

/// 完整的路徑：展開縮短的名稱（例如 RUNNER~1）與連結，大小寫也和磁碟上的一致。找不到時維持原樣。
pub fn full_path(path: &Path) -> PathBuf {
    let Ok(full) = path.canonicalize() else {
        return path.to_owned();
    };
    if !cfg!(windows) {
        return full;
    }
    // Windows 會加上 \\?\ 前綴，其他程式不一定看得懂。網路位置拿掉前綴就不對了，所以維持原樣。
    let plain = full.to_str().and_then(|text| text.strip_prefix(r"\\?\"));
    plain.filter(|text| text.as_bytes().get(1) == Some(&b':')).map_or_else(|| path.to_owned(), PathBuf::from)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn shortened_names_are_expanded() {
        use std::{os::windows::process::CommandExt, process::Command};
        let folder = full_path(&env::temp_dir()).join(format!("mirrorbeat full path {}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let shell = Path::new(&env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let command = format!("/d /c for %I in (\"{}\") do @echo %~sI", folder.display());
        let output = Command::new(shell).raw_arg(command).output().unwrap();
        // 磁碟可以停用縮短的名稱，這時拿到的就是原本的路徑；使用者名稱不是英文時可能讀不出來。
        let short = String::from_utf8(output.stdout).map_or_else(|_| folder.clone(), |text| text.trim().into());
        let upper = PathBuf::from(folder.to_str().unwrap().to_ascii_uppercase());
        let expanded = [&short, &upper, &folder].map(|path| full_path(path));
        fs::remove_dir(&folder).unwrap();
        assert!(expanded.iter().all(|path| *path == folder), "{expanded:?}，縮短的寫法是 {}", short.display());
        assert_eq!(full_path(&folder), folder, "找不到的路徑維持原樣");
    }
}
