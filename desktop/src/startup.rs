//! 啟動時最先做的事：限制 DLL 的來源、讀命令列，再離開目前資料夾。

use crate::selftest;
use std::{
    env,
    path::{self, Path, PathBuf},
    process,
};

#[cfg(windows)]
mod system {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(flags: u32) -> i32;
        fn AttachConsole(process: u32) -> i32;
    }

    /// 之後用名稱載入的 DLL 只從程式資料夾與 System32 找。
    ///
    /// 雙擊專案檔時，目前資料夾就是專案所在的資料夾。繪圖套件會嘗試載入不屬於 Windows 的
    /// dxcompiler.dll，不限制的話，別人給的專案旁邊放一個同名檔案就會被執行。
    pub fn restrict_libraries() {
        const SEARCH_DEFAULT_DIRS: u32 = 0x1000;
        unsafe { SetDefaultDllDirectories(SEARCH_DEFAULT_DIRS) };
    }

    /// 視窗程式沒有自己的主控台，借用啟動它的那一個才看得到訊息。
    pub fn borrow_console() {
        const PARENT: u32 = u32::MAX;
        unsafe { AttachConsole(PARENT) };
    }
}

#[cfg(not(windows))]
mod system {
    pub fn restrict_libraries() {}
    pub fn borrow_console() {}
}

/// 命令列要求開啟的檔案。`--version` 與 `--selftest` 做完就直接結束程式。
pub fn files() -> Vec<PathBuf> {
    system::restrict_libraries();
    let option = env::args_os().nth(1);
    let option = option.as_ref().and_then(|option| option.to_str());
    // 相對路徑以啟動時的資料夾為準，離開之前要先換成絕對路徑。
    let mut paths = env::args_os().skip(1).filter_map(|argument| path::absolute(argument).ok());
    match option {
        Some("--version") => {
            system::borrow_console();
            println!("MirrorBeat {}", env!("CARGO_PKG_VERSION"));
            process::exit(0);
        }
        Some("--selftest") => {
            system::borrow_console();
            let Some(report) = paths.nth(1) else {
                eprintln!("用法：MirrorBeat.exe --selftest report.json");
                process::exit(2);
            };
            leave_folder();
            process::exit(selftest::run(&report));
        }
        _ => {
            let files = paths.filter(|path| path.is_file()).collect();
            leave_folder();
            files
        }
    }
}

/// 一直停在專案資料夾裡的話，程式開著時它不能改名或刪除，啟動的 FFmpeg 也會從那裡找 DLL。
fn leave_folder() {
    if let Some(home) = env::current_exe().ok().as_deref().and_then(Path::parent) {
        let _ = env::set_current_dir(home);
    }
}
