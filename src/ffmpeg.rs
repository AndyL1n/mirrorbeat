//! 尋找並執行外部的 FFmpeg。所有子程序都從這裡建立，才會有相同的限制。

mod stream;

pub use stream::{Stopper, Stream};

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const EXECUTABLE: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

/// 只接受一般的影音容器。播放清單類的格式能讓 FFmpeg 再去開別的檔案或網址。
const CONTAINERS: &str = "aac,ac3,eac3,aiff,asf,avi,caf,flac,matroska,webm,mov,mp4,m4a,3gp,3g2,mj2,mp3,ogg,wav,w64";

/// 執行到結束的 FFmpeg 最多留下這麼多訊息。
const MESSAGE: u64 = 4 << 20;

/// 依序找程式旁邊、PATH 的絕對路徑與 WinGet 的安裝位置。
///
/// 不看目前目錄：雙擊專案檔時那就是專案所在的資料夾，下載來的資料夾裡可能放著假的 ffmpeg.exe。
pub fn find() -> Option<PathBuf> {
    let beside = env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.to_path_buf()));
    let path = env::var_os("PATH").unwrap_or_default();
    beside
        .into_iter()
        .chain(env::split_paths(&path))
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(EXECUTABLE))
        .find(|candidate| candidate.is_file())
        .or_else(winget)
}

fn winget() -> Option<PathBuf> {
    let packages = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Microsoft/WinGet/Packages");
    let mut found = Vec::new();
    for package in fs::read_dir(packages).ok()?.flatten() {
        if !package.file_name().to_string_lossy().contains("FFmpeg") {
            continue;
        }
        for build in fs::read_dir(package.path()).into_iter().flatten().flatten() {
            let candidate = build.path().join("bin").join(EXECUTABLE);
            if candidate.is_file() {
                found.push(candidate);
            }
        }
    }
    found.into_iter().max()
}

pub fn check(ffmpeg: &Path) -> Result<(), String> {
    if !ffmpeg.is_absolute() || !ffmpeg.is_file() {
        return Err("請指定 FFmpeg 執行檔的絕對路徑".into());
    }
    Ok(())
}

pub fn command(ffmpeg: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // 從桌面版呼叫時不跳出主控台。
    }
    command
}

/// 本機影音檔的輸入參數。限定協定與容器，偽裝成音樂的清單就不能要 FFmpeg 連網或讀其他檔案。
pub fn media_input(path: &Path) -> Result<Vec<OsString>, String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    if !path.is_file() {
        return Err(format!("找不到檔案：{}", path.display()));
    }
    let mut url = OsString::from("file:");
    url.push(path);
    Ok(vec![
        "-protocol_whitelist".into(),
        "file".into(),
        "-format_whitelist".into(),
        CONTAINERS.into(),
        "-i".into(),
        url,
    ])
}

/// 連同子程序啟動的程式一起結束。Chocolatey 與 Scoop 的 ffmpeg 是轉接程式，
/// 只結束它，真正的 FFmpeg 會繼續在背景編碼並佔住輸出檔。
pub fn kill(child: &mut Child) {
    #[cfg(windows)]
    {
        let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let _ = command(&Path::new(&root).join("System32/taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// 執行到結束並回傳標準輸出。取消或逾時會結束整個程序樹。不只 FFmpeg，其他外部程式也用它執行。
pub fn capture(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
) -> Result<Vec<u8>, String> {
    read(command, cancel, timeout, everything)
}

/// 同 [`capture`]，標準輸出由 take 邊收邊處理，資料很多時不必先整份放進記憶體。
pub fn read<T: Send>(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
    take: impl FnOnce(ChildStdout) -> io::Result<T> + Send,
) -> Result<T, String> {
    let (success, output, message) = watch(command, cancel, timeout, take)?;
    if success {
        Ok(output)
    } else {
        Err(tail(&message))
    }
}

/// 同 [`capture`]，但不論成敗都回傳是否成功、標準輸出與訊息的開頭。
pub fn run(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
) -> Result<(bool, Vec<u8>, Vec<u8>), String> {
    watch(command, cancel, timeout, everything)
}

fn everything(mut output: ChildStdout) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    output.read_to_end(&mut data).map(|_| data)
}

/// 訊息裡有檔案自己寫的內容，長度不可信，太長的部分不留。
fn watch<T: Send>(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
    take: impl FnOnce(ChildStdout) -> io::Result<T> + Send,
) -> Result<(bool, T, Vec<u8>), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            let program = Path::new(command.get_program()).file_name().unwrap_or_default();
            format!("無法啟動 {}：{error}", program.display())
        })?;
    let stdout = child.stdout.take().expect("已設為 pipe");
    let mut stderr = child.stderr.take().expect("已設為 pipe");
    thread::scope(|scope| {
        let output = scope.spawn(move || take(stdout));
        let message = scope.spawn(move || {
            let mut data = Vec::new();
            let _ = (&mut stderr).take(MESSAGE).read_to_end(&mut data);
            let _ = io::copy(&mut stderr, &mut io::sink());
            data
        });
        let started = std::time::Instant::now();
        let mut stopped = None;
        while !output.is_finished() {
            if cancel.load(Ordering::Relaxed) {
                stopped = Some(crate::CANCELLED);
            } else if timeout.is_some_and(|limit| started.elapsed() > limit) {
                stopped = Some("逾時");
            }
            if stopped.is_some() {
                kill(&mut child);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let status = child.wait().map_err(|error| error.to_string())?;
        let output = output.join().expect("讀取執行緒不會中斷");
        let message = message.join().expect("讀取執行緒不會中斷");
        if let Some(reason) = stopped {
            return Err(reason.into());
        }
        Ok((status.success(), output.map_err(|error| error.to_string())?, message))
    })
}

/// FFmpeg 訊息的最後幾行，原因通常在這裡。
pub fn tail(message: &[u8]) -> String {
    let text = String::from_utf8_lossy(message);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    if lines.is_empty() {
        return "沒有錯誤訊息".into();
    }
    lines[lines.len().saturating_sub(12)..].join("\n")
}
