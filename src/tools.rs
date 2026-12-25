//! 一鍵安裝 FFmpeg、yt-dlp 與 Deno。
//!
//! 只從官方的發行頁下載，檢查碼相符才解開、執行，而且只放在 MirrorBeat 自己的資料夾：不需要系統管理員，
//! 不改 PATH，電腦上原有的版本也不會動到。下載與解壓縮都在旁邊的暫存資料夾完成，確定能執行才換上去，
//! 所以不論在哪一步失敗，原本能用的都還能用。

mod http;
mod zip;

use self::http::Problem;
use crate::{ffmpeg, files, housekeeping::identifier, library::hexadecimal, lock::Lock, youtube, CANCELLED};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// 每個工具的資料夾裡都有這個檔案，記下版本與檢查碼，也用來確認整個資料夾是我們放的。
const RECORD: &str = "mirrorbeat.json";
/// 還沒完成的安裝，以及剛被換下來的舊版；後面接工具名稱與代號。
const NEW: &str = "mirrorbeat-new-";
const OLD: &str = "mirrorbeat-old-";

/// 壓縮檔與解開後的上限。最大的 FFmpeg 是 100 MB 與 246 MB，超過這麼多一定不對勁。
const ARCHIVE_LIMIT: u64 = 400 << 20;
const UNPACKED_LIMIT: u64 = 1 << 30;
const CHECKSUM_LIMIT: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    Ffmpeg,
    YtDlp,
    Deno,
}

/// 到哪裡下載，以及怎麼確認內容。
#[derive(Clone, Debug)]
pub struct Source {
    pub archive: String,
    pub checksum: Checksum,
}

#[derive(Clone, Debug)]
pub enum Checksum {
    /// 寫在程式裡，之後網站上的檔案被換掉就不會安裝。
    Fixed(String),
    /// 和檔案一起公布的網址，跟著最新版改變。
    Published(String),
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Ffmpeg, Self::YtDlp, Self::Deno];

    /// 資料夾與執行檔的名稱，也用在命令列。
    pub fn name(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::YtDlp => "yt-dlp",
            Self::Deno => "deno",
        }
    }

    /// 給使用者看的名稱。
    pub fn label(self) -> &'static str {
        match self {
            Self::Ffmpeg => "FFmpeg",
            Self::YtDlp => "yt-dlp",
            Self::Deno => "Deno",
        }
    }

    /// 發行檔整體的授權。yt-dlp 本身是 Unlicense，但 Windows 版裡面有 GPL 的元件。
    pub fn license(self) -> &'static str {
        match self {
            Self::Ffmpeg | Self::YtDlp => "GPL-3.0",
            Self::Deno => "MIT",
        }
    }

    /// 官方的下載頁，想自己安裝就從這裡下載。
    pub fn page(self) -> &'static str {
        match self {
            Self::Ffmpeg => "https://github.com/GyanD/codexffmpeg/releases/tag/9.1",
            Self::YtDlp => "https://github.com/yt-dlp/yt-dlp/releases/latest",
            Self::Deno => "https://github.com/denoland/deno/releases/latest",
        }
    }

    /// 下載前先告訴使用者的大小。yt-dlp 與 Deno 跟著最新版，只是大約。
    pub fn download_size(self) -> u64 {
        match self {
            Self::Ffmpeg => 104_990_867,
            Self::YtDlp => 24_000_000,
            Self::Deno => 44_000_000,
        }
    }

    /// 官方的發行檔。
    ///
    /// FFmpeg 固定用測試過的版本：新版偶爾會改掉參數，舊版則不會壞掉。它的官方網站不提供 Windows 執行檔，
    /// 而是連到 gyan.dev；選 full 是因為 essentials 沒有 Vulkan 編碼器，選 shared 是因為小了一半。
    /// yt-dlp 要跟得上 YouTube 的改變，一定要最新版；Deno 是替它執行 JavaScript 的，跟著一起更新。
    pub fn source(self) -> Source {
        let latest = |repository: &str, file: &str, checksum: &str| {
            let address = |file: &str| format!("https://github.com/{repository}/releases/latest/download/{file}");
            Source {
                archive: address(file),
                checksum: Checksum::Published(address(checksum)),
            }
        };
        match self {
            Self::Ffmpeg => Source {
                archive: "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.zip".into(),
                checksum: Checksum::Fixed("d010a19b78d5eae62dca8d4c7f195acd56dae8ed6fb85f72821edd9437da2898".into()),
            },
            // 資料夾版不必每次執行都先解壓縮到暫存區。
            Self::YtDlp => latest("yt-dlp/yt-dlp", "yt-dlp_win.zip", "SHA2-256SUMS"),
            Self::Deno => {
                let file = "deno-x86_64-pc-windows-msvc.zip";
                latest("denoland/deno", file, &format!("{file}.sha256sum"))
            }
        }
    }

    /// 壓縮檔裡的檔案要放到哪裡；None 是用不到。
    fn place(self, name: &str) -> Option<&str> {
        let Self::Ffmpeg = self else {
            return Some(name);
        };
        // 裡面還有 ffplay、ffprobe、標頭檔與說明文件，都用不到。授權條款一定要留著。
        let (_, inside) = name.split_once('/')?;
        match inside.strip_prefix("bin/") {
            Some(program) => (program == "ffmpeg.exe" || program.ends_with(".dll")).then_some(program),
            None => ["LICENSE", "README.txt"].contains(&inside).then_some(inside),
        }
    }

    fn program(self, folder: &Path) -> PathBuf {
        folder.join(format!("{}{}", self.name(), env::consts::EXE_SUFFIX))
    }

    /// 執行一次並讀出版本。能執行才算安裝好。
    fn version(self, folder: &Path, cancel: &AtomicBool) -> Result<String, String> {
        let mut command = ffmpeg::command(&self.program(folder));
        command.current_dir(folder);
        match self {
            Self::Ffmpeg => command.arg("-version"),
            Self::YtDlp => command.args(["--ignore-config", "--version"]).env("YTDLP_NO_PLUGINS", "1"),
            Self::Deno => command.arg("--version").env("DENO_NO_UPDATE_CHECK", "1"),
        };
        let output = ffmpeg::capture(&mut command, cancel, Some(Duration::from_secs(120)))?;
        let output = String::from_utf8_lossy(&output);
        // 「ffmpeg version 9.1-full_build-…」「2026.12.12」「deno 2.9.10 (stable, …)」
        let number = |word: &&str| word.starts_with(|letter: char| letter.is_ascii_digit());
        let word = output.split_whitespace().take(5).find(number).ok_or("沒有回報版本")?;
        Ok(word.split('-').next().unwrap_or(word).chars().take(40).collect())
    }
}

/// 電腦上原有的工具：程式旁邊、PATH 與常見的安裝位置。
pub fn search(tool: Tool) -> Option<PathBuf> {
    match tool {
        Tool::Ffmpeg => ffmpeg::find(),
        Tool::YtDlp | Tool::Deno => youtube::search(tool.name()),
    }
}

/// 已經安裝的版本。內容相同就是同一次發行。
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub version: String,
    /// 解開後佔用的位元組數。
    pub size: u64,
    checksum: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// 另一個視窗正在安裝同一個工具，等它做完。
    Waiting,
    /// 向官方網站確認最新版的檢查碼。
    Checking,
    /// 已經下載的位元組與總量；總量不一定知道。
    Downloading(u64, Option<u64>),
    /// 檢查碼相符，解開並試著執行。
    Unpacking,
}

/// 安裝到一半的資料夾，不論成功或失敗，最後都會刪掉。
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        files::remove_folder(&self.0);
    }
}

fn describe(error: io::Error) -> String {
    const VIRUS_INFECTED: i32 = 225;
    if error.kind() == io::ErrorKind::StorageFull {
        "磁碟空間不夠，請清出 1 GB 以上的空間再試一次。".into()
    } else if error.raw_os_error() == Some(VIRUS_INFECTED) {
        "防毒軟體擋下了這個檔案，請看它的通知或紀錄。".into()
    } else {
        format!("無法寫入安裝的位置：{error}")
    }
}

/// 防毒軟體可能正在檢查剛寫好的檔案，那時不能換名稱；多試一會兒。
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let started = Instant::now();
    loop {
        match fs::rename(from, to) {
            Err(_) if started.elapsed() < Duration::from_secs(5) => thread::sleep(Duration::from_millis(100)),
            result => return result,
        }
    }
}

/// 從公布的內容取出 file 的檢查碼。有的一行一個「檢查碼 檔名」，有的只寫這一個檔案的。
fn find_checksum(text: &str, file: &str) -> Option<String> {
    let is_checksum = |word: &&str| word.len() == 64 && word.bytes().all(|digit| digit.is_ascii_hexdigit());
    let listed = text.lines().find_map(|line| {
        let (checksum, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then_some(checksum)
    });
    let mut every = text.split_whitespace().filter(is_checksum);
    let only = every.next().filter(|_| every.next().is_none());
    listed.filter(is_checksum).or(only).map(str::to_ascii_lowercase)
}

/// 內容的檢查碼，和官方公布的寫法相同。
pub fn checksum(data: &[u8]) -> String {
    hexadecimal(&Sha256::digest(data))
}

/// 放工具的資料夾，每個工具一個子資料夾。
#[derive(Clone, Debug)]
pub struct Toolbox {
    folder: PathBuf,
    sources: [Source; 3],
}

impl Toolbox {
    pub fn new(folder: PathBuf) -> Self {
        Self::with_sources(folder, Tool::ALL.map(Tool::source))
    }

    /// 依 Tool::ALL 的順序指定下載位置；測試用本機的伺服器代替。
    pub fn with_sources(folder: PathBuf, sources: [Source; 3]) -> Self {
        Self { folder, sources }
    }

    /// 這個使用者的工具資料夾。找不到使用者的資料夾就沒有。
    pub fn of_user() -> Option<Self> {
        Some(Self::new(files::user_folder()?.join("tools")))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn place(&self, tool: Tool) -> PathBuf {
        self.folder.join(tool.name())
    }

    /// 已經安裝在這裡的執行檔。相對路徑會跟著目前目錄變，所以不算。
    pub fn program(&self, tool: Tool) -> Option<PathBuf> {
        let program = tool.program(&self.place(tool));
        (program.is_absolute() && program.is_file()).then_some(program)
    }

    pub fn installed(&self, tool: Tool) -> Option<Installed> {
        self.program(tool)?;
        let record: Value = serde_json::from_slice(&fs::read(self.place(tool).join(RECORD)).ok()?).ok()?;
        Some(Installed {
            version: record["version"].as_str()?.into(),
            size: record["size"].as_u64()?,
            checksum: record["sha256"].as_str()?.into(),
        })
    }

    /// 這個執行檔是不是由這裡安裝的。
    pub fn owns(&self, program: &Path) -> bool {
        program.starts_with(&self.folder)
    }

    /// 安裝最新的版本；已經是最新的就只確認能不能執行。
    pub fn install(&self, tool: Tool, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<Installed, String> {
        if !self.folder.is_absolute() {
            return Err("工具的資料夾必須是絕對路徑".into());
        }
        fs::create_dir_all(&self.folder).map_err(describe)?;
        let _lock = self.lock(tool, cancel, report)?;
        self.tidy(tool);

        report(Step::Checking);
        let source = &self.sources[tool as usize];
        let mut expected = published(source, cancel).map_err(|problem| problem.text)?;
        if let Some(installed) = self.installed(tool).filter(|installed| installed.checksum == expected) {
            match tool.version(&self.place(tool), cancel) {
                Ok(_) => return Ok(installed),
                Err(error) if error == CANCELLED => return Err(error),
                Err(_) => {} // 檔案壞了，重新安裝。
            }
        }
        self.check_unused(tool)?;
        let mut again = true;
        loop {
            let staging = Staging(self.folder.join(format!("{NEW}{}-{}", tool.name(), identifier())));
            fs::create_dir(&staging.0).map_err(describe)?;
            let archive = staging.0.join("archive.zip");
            let mut archive = File::options().read(true).write(true).create_new(true).open(archive).map_err(describe)?;
            let problem = match download(&source.archive, &mut archive, cancel, report) {
                Ok(checksum) if checksum == expected => {
                    report(Step::Unpacking);
                    return self.put(tool, &mut archive, &staging.0.join("files"), expected, cancel);
                }
                Ok(_) => Problem {
                    text: "下載的內容和官方公布的檢查碼不同，已經刪掉，沒有執行。\
                           可能是網路連線受到干擾，請換個網路再試一次。"
                        .into(),
                    // 剛好在這段時間發行新版的話，再拿一次就會相符。
                    again: matches!(source.checksum, Checksum::Published(_)),
                },
                Err(problem) => problem,
            };
            if !problem.again || !std::mem::take(&mut again) {
                return Err(problem.text);
            }
            report(Step::Checking);
            expected = published(source, cancel).map_err(|problem| problem.text)?;
        }
    }

    /// 解開內容已經確認過的壓縮檔，試著執行，再換掉原本的。
    fn put(
        &self,
        tool: Tool,
        archive: &mut File,
        folder: &Path,
        checksum: String,
        cancel: &AtomicBool,
    ) -> Result<Installed, String> {
        let entries = zip::files(archive)?;
        let wanted: Vec<_> = entries.iter().filter_map(|entry| Some((entry, tool.place(&entry.name)?))).collect();
        let size = wanted.iter().map(|(entry, _)| entry.size).sum();
        if size > UNPACKED_LIMIT {
            return Err("解開後的內容比預期大得多，已經停止。".into());
        }
        for (entry, name) in wanted {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap_or(folder)).map_err(describe)?;
            let mut output = File::create_new(&path).map_err(describe)?;
            zip::extract(archive, entry, &mut output, cancel, describe)?;
            // 換上去之前要真的寫進磁碟，剛好斷電時才不會只剩檔名。
            output.sync_all().map_err(describe)?;
        }
        let version = self.try_out(tool, folder, cancel)?;
        let record = json!({ "tool": tool.name(), "version": version, "size": size, "sha256": checksum });
        let mut output = File::create_new(folder.join(RECORD)).map_err(describe)?;
        output.write_all(format!("{record:#}\n").as_bytes()).and_then(|()| output.sync_all()).map_err(describe)?;
        drop(output);
        self.swap(tool, folder)?;
        Ok(Installed { version, size, checksum })
    }

    /// 防毒軟體可能要先檢查剛解開的程式，暫時不讓它執行；等一下再試。
    fn try_out(&self, tool: Tool, folder: &Path, cancel: &AtomicBool) -> Result<String, String> {
        let mut attempts = 0;
        loop {
            match tool.version(folder, cancel) {
                Err(error) if error == CANCELLED => return Err(error),
                Err(error) if attempts == 3 => {
                    return Err(format!("下載的內容沒有問題，但是沒辦法執行，可能是防毒軟體擋下來了。\n{error}"));
                }
                Err(_) => {
                    attempts += 1;
                    thread::sleep(Duration::from_secs(1));
                }
                version => return version,
            }
        }
    }

    /// 把準備好的資料夾換上去。原本的先移到旁邊，換不成就放回來。
    fn swap(&self, tool: Tool, new: &Path) -> Result<(), String> {
        let place = self.place(tool);
        // 不是我們放的東西不能刪；空的資料夾留著也沒有用。
        if place.symlink_metadata().is_ok() && !is_ours(&place) && fs::remove_dir(&place).is_err() {
            return Err(format!("這個位置已經有別的東西，請先移走再試一次：{}", place.display()));
        }
        let old = self.folder.join(format!("{OLD}{}-{}", tool.name(), identifier()));
        let replacing = place.exists();
        if replacing {
            self.check_unused(tool)?; // 下載的時候可能又開始用了。
            rename(&place, &old).map_err(|_| in_use(tool))?;
        }
        if let Err(error) = rename(new, &place) {
            if replacing {
                let _ = rename(&old, &place);
            }
            return Err(describe(error));
        }
        if replacing {
            files::remove_folder(&old);
        }
        Ok(())
    }

    /// 正在執行的舊版不能換掉：Windows 會答應把它的資料夾換名稱，但是它之後要讀的檔案就找不到了。
    fn check_unused(&self, tool: Tool) -> Result<(), String> {
        const SHARING_VIOLATION: i32 = 32;
        let Some(program) = self.program(tool) else {
            return Ok(());
        };
        let started = Instant::now();
        // 正在執行的檔案不能開啟來寫。防毒軟體檢查檔案時也會這樣，所以多看一會兒。
        while let Err(error) = File::options().write(true).open(&program) {
            if error.raw_os_error() != Some(SHARING_VIOLATION) {
                break;
            }
            if started.elapsed() > Duration::from_secs(2) {
                return Err(in_use(tool));
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// 同一個工具一次只能有一個人安裝。
    fn lock(&self, tool: Tool, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<Lock, String> {
        let path = self.lock_file(tool);
        let mut refused = 0;
        loop {
            if let Some(lock) = Lock::try_new(&path) {
                return Ok(lock);
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            // 檔案存在才是有人在用；一直建立不了，就是這個資料夾不能寫入。
            if path.exists() {
                refused = 0;
                report(Step::Waiting);
            } else {
                refused += 1;
                if refused > 20 {
                    return Err(format!("無法寫入安裝的位置：{}", self.folder.display()));
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn lock_file(&self, tool: Tool) -> PathBuf {
        self.folder.join(format!("mirrorbeat-{}.lock", tool.name()))
    }

    /// 上次中斷時留下的資料夾。名稱要完全符合我們的寫法，捷徑不算。
    fn left(&self, tool: Tool, kind: &str) -> Vec<PathBuf> {
        let start = format!("{kind}{}-", tool.name());
        let ours = |entry: &fs::DirEntry| {
            let name = entry.file_name();
            let code = name.to_str().and_then(|name| name.strip_prefix(&start));
            let is_code = |code: &str| code.len() == 32 && code.bytes().all(|digit| digit.is_ascii_hexdigit());
            code.is_some_and(is_code) && entry.file_type().is_ok_and(|kind| kind.is_dir())
        };
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries.filter(ours).map(|entry| entry.path()).collect()
    }

    /// 要先取得鎖。正好在換上新版的那一刻中斷，就把舊的放回去，其餘的刪掉。
    fn tidy(&self, tool: Tool) {
        let place = self.place(tool);
        for old in self.left(tool, OLD) {
            if place.exists() || !is_ours(&old) {
                files::remove_folder(&old);
            } else {
                let _ = rename(&old, &place);
            }
        }
        for new in self.left(tool, NEW) {
            files::remove_folder(&new);
        }
    }

    /// 清掉上次沒有完成的安裝；別的視窗正在安裝的不動。
    pub fn clean(&self) {
        if !self.folder.is_absolute() {
            return;
        }
        for tool in Tool::ALL {
            if self.left(tool, OLD).is_empty() && self.left(tool, NEW).is_empty() {
                continue;
            }
            if let Some(_lock) = Lock::try_new(&self.lock_file(tool)) {
                self.tidy(tool);
            }
        }
    }
}

fn in_use(tool: Tool) -> String {
    let label = tool.label();
    format!("{label} 正在使用中，不能更新。請等其他 MirrorBeat 視窗的工作結束，再試一次。")
}

/// 真正的資料夾，而且裡面有我們的紀錄。
fn is_ours(folder: &Path) -> bool {
    let is_folder = folder.symlink_metadata().is_ok_and(|metadata| metadata.is_dir());
    is_folder && folder.join(RECORD).symlink_metadata().is_ok_and(|metadata| metadata.is_file())
}

/// 要安裝的內容應該有的檢查碼。
fn published(source: &Source, cancel: &AtomicBool) -> Result<String, Problem> {
    let address = match &source.checksum {
        Checksum::Fixed(checksum) => return Ok(checksum.clone()),
        Checksum::Published(address) => address,
    };
    let read = || {
        let mut text = Vec::new();
        http::get(address, CHECKSUM_LIMIT, cancel, &mut |data, _| {
            text.extend_from_slice(data);
            Ok(())
        })?;
        Ok(text)
    };
    let text = read().or_else(|problem: Problem| if problem.again { read() } else { Err(problem) })?;
    let file = source.archive.rsplit('/').next().unwrap_or_default();
    find_checksum(&String::from_utf8_lossy(&text), file)
        .ok_or_else(|| "官方網站公布檢查碼的方式改變了，沒有辦法確認下載的內容。請更新 MirrorBeat 或自行安裝。".to_owned().into())
}

/// 下載到 file 並回傳內容的檢查碼。
fn download(address: &str, file: &mut File, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<String, Problem> {
    let mut hasher = Sha256::new();
    let mut done = 0;
    let mut shown = None::<Instant>;
    http::get(address, ARCHIVE_LIMIT, cancel, &mut |data, total| {
        hasher.update(data);
        file.write_all(data).map_err(describe)?;
        done += data.len() as u64;
        // 每秒有好幾百塊，不必每一塊都說。
        if Some(done) == total || shown.is_none_or(|time| time.elapsed() > Duration::from_millis(80)) {
            shown = Some(Instant::now());
            report(Step::Downloading(done, total));
        }
        Ok(())
    })?;
    Ok(hexadecimal(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "838224680e56894d2873fad6441c29a6f52641d96f7ecfd03dd3c799be53a9d7";
    const SECOND: &str = "90c1380673d50cf1e5d864328e04036c2199d08ea4205a165ddb386fa9364e1f";

    #[test]
    fn checksums_are_found_by_the_exact_file_name() {
        let list = format!("{FIRST}  yt-dlp_win.zip\n{SECOND} *yt-dlp_win_arm64.zip\n");
        assert_eq!(find_checksum(&list, "yt-dlp_win.zip").as_deref(), Some(FIRST));
        assert_eq!(find_checksum(&list.replace('\n', "\r\n"), "yt-dlp_win_arm64.zip").as_deref(), Some(SECOND));
        for file in ["yt-dlp.exe", "win.zip", "yt-dlp_win", ""] {
            assert_eq!(find_checksum(&list, file), None, "{file}");
        }
    }

    #[test]
    fn a_checksum_of_one_file_may_be_written_in_any_way() {
        // Deno 直接存下 PowerShell 的輸出，用的是大寫。
        let table = format!("\r\nAlgorithm : SHA256\r\nHash      : {}\r\nPath      : D:\\deno.zip\r\n\r\n", FIRST.to_uppercase());
        assert_eq!(find_checksum(&table, "deno.zip").as_deref(), Some(FIRST));
        assert_eq!(find_checksum(FIRST, "deno.zip").as_deref(), Some(FIRST));
        for text in ["", "Not Found", &FIRST[1..], &format!("{FIRST}0"), &FIRST.replace('8', "g")] {
            assert_eq!(find_checksum(text, "deno.zip"), None, "{text}");
        }
    }

    #[test]
    fn only_the_needed_parts_of_ffmpeg_are_kept() {
        let place = |name| Tool::Ffmpeg.place(name);
        assert_eq!(place("ffmpeg-9.1/bin/ffmpeg.exe"), Some("ffmpeg.exe"));
        assert_eq!(place("ffmpeg-9.1/bin/avcodec-63.dll"), Some("avcodec-63.dll"));
        assert_eq!(place("ffmpeg-9.1/LICENSE"), Some("LICENSE"));
        for name in ["ffmpeg-9.1/bin/ffprobe.exe", "ffmpeg-9.1/lib/avcodec.lib", "ffmpeg-9.1/doc/README.txt", "LICENSE"] {
            assert_eq!(place(name), None, "{name}");
        }
        assert_eq!(Tool::YtDlp.place("_internal/base_library.zip"), Some("_internal/base_library.zip"));
    }

    #[test]
    fn official_sources_are_encrypted_and_pinned_or_checked() {
        for tool in Tool::ALL {
            let source = tool.source();
            let start = "https://github.com/";
            assert!(source.archive.starts_with(start) && tool.page().starts_with(start));
            match source.checksum {
                Checksum::Fixed(checksum) => assert_eq!(find_checksum(&checksum, "").as_deref(), Some(&*checksum)),
                Checksum::Published(address) => assert!(address.starts_with(start)),
            }
        }
    }
}
