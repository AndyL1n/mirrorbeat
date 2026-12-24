//! 鎖檔：同時開兩個程式時不互相干擾，當機留下的鎖也能分辨。與 Python 版使用的 QLockFile 相容。
//!
//! 持有期間檔案一直開著。Windows 不允許別人刪除開啟中的檔案，所以刪得掉就代表主人已經不在，
//! 不必猜測行程編號是不是被別的程式重複使用。

use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub struct Lock {
    path: PathBuf,
    file: Option<File>,
}

#[cfg(windows)]
fn create(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ: u32 = 1;
    let open = || File::options().read(true).write(true).share_mode(SHARE_READ).create_new(true).open(path);
    open().or_else(|error| {
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
        fs::remove_file(path)?;
        open()
    })
}

#[cfg(not(windows))]
fn create(path: &Path) -> io::Result<File> {
    let file = File::options().read(true).write(true).create(true).truncate(false).open(path)?;
    file.try_lock()?;
    file.set_len(0)?;
    Ok(file)
}

impl Lock {
    /// 取得鎖；主人還活著就是 None。主人已經不在的舊鎖會自動接手。
    pub fn try_new(path: &Path) -> Option<Self> {
        let mut file = create(path).ok()?;
        // QLockFile 的格式：行程編號、程式名稱、電腦名稱，後面兩行可以留空。
        let program = env::current_exe().ok();
        let program = program.as_deref().and_then(Path::file_stem).unwrap_or_default().to_string_lossy();
        let computer = env::var(if cfg!(windows) { "COMPUTERNAME" } else { "HOSTNAME" }).unwrap_or_default();
        let _ = file.write_all(format!("{}\n{program}\n{computer}\n\n\n", std::process::id()).as_bytes());
        let _ = file.flush();
        Some(Self {
            path: path.to_owned(),
            file: Some(file),
        })
    }

    /// 等別人放開鎖，最多等到 limit。
    pub fn wait(path: &Path, limit: Duration) -> Option<Self> {
        let started = Instant::now();
        loop {
            if let Some(lock) = Self::try_new(path) {
                return Some(lock);
            }
            if started.elapsed() >= limit {
                return None;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.file = None; // 先關閉才刪得掉。
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_owner_at_a_time_and_dead_owners_are_replaced() {
        let path = env::temp_dir().join(format!("mirrorbeat_lock_{}.lock", std::process::id()));
        let first = Lock::try_new(&path).expect("沒有人使用");
        assert!(Lock::try_new(&path).is_none() && Lock::wait(&path, Duration::from_millis(80)).is_none());
        drop(first);
        assert!(!path.exists());
        fs::write(&path, "1\nMirrorBeat\nsomewhere\n\n\n").unwrap(); // 當機時沒有刪掉的鎖。
        let second = Lock::try_new(&path);
        assert!(second.is_some());
        drop(second);
        assert!(!path.exists());
    }
}
