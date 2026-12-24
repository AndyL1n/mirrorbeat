//! 啟動時最先做的事：讀命令列。

use crate::selftest;
use std::{
    env,
    path::{self, PathBuf},
    process,
};

#[cfg(windows)]
mod system {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }

    /// 視窗程式沒有自己的主控台，借用啟動它的那一個才看得到訊息。
    pub fn borrow_console() {
        const PARENT: u32 = u32::MAX;
        unsafe { AttachConsole(PARENT) };
    }
}

#[cfg(not(windows))]
mod system {
    pub fn borrow_console() {}
}

/// 命令列要求開啟的檔案。`--version` 與 `--selftest` 做完就直接結束程式。
pub fn files() -> Vec<PathBuf> {
    let option = env::args_os().nth(1);
    let option = option.as_ref().and_then(|option| option.to_str());
    // 相對路徑以啟動時的資料夾為準。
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
            process::exit(selftest::run(&report));
        }
        _ => paths.filter(|path| path.is_file()).collect(),
    }
}
