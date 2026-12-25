//! 直接執行編好的程式，確認自檢、結束碼與啟動時的保護。只用暫存資料夾，不碰使用者的設定。
#![cfg(windows)]

use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("mirrorbeat_run_{}_{name}", std::process::id()));
        for folder in ["暫存", "使用者", "別人的專案"] {
            fs::create_dir_all(path.join(folder)).unwrap();
        }
        Self(path)
    }

    /// 從專案資料夾啟動，和雙擊專案檔時一樣。
    fn program(&self, arguments: &[&str], path: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mirrorbeat-desktop"));
        command
            .args(arguments)
            .current_dir(self.0.join("別人的專案"))
            .env("TEMP", self.0.join("暫存"))
            .env("TMP", self.0.join("暫存"))
            .env("LOCALAPPDATA", self.0.join("使用者"))
            .env("PATH", path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn report(&self) -> Value {
        serde_json::from_slice(&fs::read(self.0.join("結果.json")).unwrap()).unwrap()
    }

    fn assert_clean(&self) {
        let left = |folder: &str| fs::read_dir(self.0.join(folder)).unwrap().flatten().map(|entry| entry.file_name());
        let left: Vec<_> = left("暫存").chain(left("使用者")).collect();
        let ours = |name: &std::ffi::OsString| name.to_string_lossy().to_lowercase().contains("mirrorbeat");
        assert!(!left.iter().any(ours), "{left:?}");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn loads(library: &str) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn FreeLibrary(library: *mut c_void) -> i32;
    }
    let name: Vec<u16> = library.encode_utf16().chain([0]).collect();
    let library = unsafe { LoadLibraryW(name.as_ptr()) };
    !library.is_null() && unsafe { FreeLibrary(library) } != 0
}

fn step<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["steps"].as_array().unwrap().iter().find(|step| step["name"] == name).unwrap()
}

#[test]
fn passes_without_trusting_or_locking_the_project_folder() {
    let Some(ffmpeg) = mirrorbeat::ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("project");
    let project = folder.0.join("別人的專案");
    // 繪圖套件會找這個名稱，但 Windows 沒有附。內容換成任何能載入的 DLL 就能測試。
    let system = Path::new(&env::var_os("SystemRoot").unwrap()).join("System32/version.dll");
    fs::write(project.join("dxcompiler.dll"), fs::read(system).unwrap()).unwrap();
    let before = env::current_dir().unwrap();
    env::set_current_dir(&project).unwrap();
    let unprotected = loads("dxcompiler.dll");
    env::set_current_dir(before).unwrap();
    assert!(unprotected, "沒有保護的程式應該會載入它，否則這個測試沒有意義");

    let mut child = folder.program(&["--selftest", r"..\結果.json"], ffmpeg.parent().unwrap()).spawn().unwrap();
    let started = Instant::now();
    while !folder.0.join("結果.json").exists() && started.elapsed() < Duration::from_secs(60) {
        thread::sleep(Duration::from_millis(10));
    }
    fs::rename(&project, folder.0.join("改名")).expect("程式執行中，專案資料夾也要能改名");
    assert!(child.try_wait().unwrap().is_none(), "改名時程式應該還在執行");

    let output = child.wait_with_output().unwrap();
    let report = folder.report();
    assert_eq!(output.status.code(), Some(0), "{report:#}");
    assert_eq!((&report["ok"], &report["running"]), (&Value::Bool(true), &Value::Null));
    assert_eq!(step(&report, "library")["detail"]["clips"], 1);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert!(!report.to_string().contains(folder.0.to_str().unwrap()));
    folder.assert_clean();
}

#[test]
fn a_missing_ffmpeg_fails_but_the_rest_is_still_checked() {
    let folder = Folder::new("missing");
    let output = folder.program(&["--selftest", r"..\結果.json"], Path::new("")).output().unwrap();
    let report = folder.report();
    assert_eq!((output.status.code(), &report["ok"]), (Some(1), &Value::Bool(false)), "{report:#}");
    assert!(step(&report, "ffmpeg")["error"].as_str().unwrap().contains("FFmpeg"));
    for name in ["startup", "photos", "subject", "project", "fonts"] {
        assert_eq!(step(&report, name)["ok"], true, "{report:#}");
    }
    folder.assert_clean();
}

#[test]
fn prints_the_version_and_explains_a_missing_report_name() {
    let folder = Folder::new("version");
    let output = folder.program(&["--version"], Path::new("")).output().unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap(), concat!("MirrorBeat ", env!("CARGO_PKG_VERSION"), "\n"));
    let output = folder.program(&["--selftest"], Path::new("")).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8(output.stderr).unwrap().contains("--selftest report.json"));
}
