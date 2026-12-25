//! 準備假的 yt-dlp、FFmpeg 與 Deno。函式庫與桌面版的測試共用，每個測試只用到其中一部分。
#![allow(dead_code)]

pub mod server;

use std::{
    collections::hash_map::DefaultHasher,
    env, fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

const SOURCE: &str = include_str!("yt_dlp.rs");

/// 當場編譯，放在測試程式旁邊，也就是編譯目錄裡；檔名跟著原始碼變，沒改就不必重編。
pub fn compiled() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let mut hasher = DefaultHasher::new();
        SOURCE.hash(&mut hasher);
        let name = format!("fake_yt_dlp_{:x}", hasher.finish());
        let folder = env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let program = folder.join(format!("{name}{}", env::consts::EXE_SUFFIX));
        if !program.is_file() {
            // 另一個測試程式可能同時在編，先用自己的檔名，完成後再換過去。
            let source = folder.join(format!("{name}_{}.rs", std::process::id()));
            let output = source.with_extension("tmp");
            fs::write(&source, SOURCE).unwrap();
            let compiler = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let result = Command::new(compiler)
                .args(["--edition", "2021", "--crate-name", "fake_yt_dlp", "-C", "strip=symbols", "-o"])
                .args([&output, &source])
                .output()
                .expect("測試需要 rustc 來編譯假的 yt-dlp");
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            fs::remove_file(&source).unwrap();
            fs::rename(&output, &program).unwrap();
        }
        program
    })
}

pub struct FakeYtDlp {
    folder: PathBuf,
    pub program: PathBuf,
}

impl FakeYtDlp {
    /// 已經裝在這個資料夾裡的。
    pub fn at(folder: &Path) -> Self {
        let program = folder.join(format!("yt-dlp{}", env::consts::EXE_SUFFIX));
        Self { folder: folder.into(), program }
    }

    /// 「安裝」到指定的資料夾。
    pub fn new(folder: &Path) -> Self {
        fs::create_dir_all(folder).unwrap();
        let fake = Self::at(folder);
        fs::copy(compiled(), &fake.program).unwrap();
        fake
    }

    /// 接下來要做的事，寫法見 yt_dlp.rs。name 是 plan，或只給某種瀏覽器的 plan-chrome。
    pub fn plan(&self, name: &str, actions: &[&str]) {
        fs::write(self.folder.join(format!("{name}.txt")), actions.join("\n")).unwrap();
    }

    /// 每次被執行時的參數與環境，一次一段。
    pub fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.folder.join("calls.txt")).unwrap_or_default();
        calls.split_terminator("\n\n").map(str::to_owned).collect()
    }
}
