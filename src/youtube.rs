//! 下載一支 YouTube 影片的聲音。實際的下載交給使用者自己安裝的 yt-dlp。
//!
//! 網址與標題都是外來的資料：網址只取出影片代號再重新組合，標題只當成一行純文字。

use crate::{audio, ffmpeg, photo::has_extension, CANCELLED};
use serde_json::{Map, Value};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

const HOSTS: [&str; 3] = ["youtube.com", "youtu.be", "youtube-nocookie.com"];

/// 沒有單獨的音軌時會連影像一起下載，所以比音樂需要的大得多；八小時的音樂也不到這個大小。
const MEGABYTES: u64 = 500;

/// 我們要 yt-dlp 印出來的行，用開頭和它自己的訊息區分。
const INFO: &str = "MIRRORBEAT-INFO ";
const PROGRESS: &str = "MIRRORBEAT-PROGRESS ";

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// 讀取影片資料，還沒開始下載。
    Reading,
    /// 已經下載的位元組與總量；總量不一定知道。
    Downloading(u64, Option<u64>),
    /// 換一種連線方式從頭再試。
    Retrying,
    /// 下載完了，取出聲音。
    Finishing,
}

// ---------------------------------------------------------------- 網址

/// 拆成主機、路徑與查詢字串；不是 YouTube 就沒有。
fn split(link: &str) -> Option<(String, &str, &str)> {
    let link = link.trim();
    let rest = match link.split_once("://") {
        Some((scheme, rest)) if ["https", "http"].contains(&scheme.to_ascii_lowercase().as_str()) => rest,
        Some(_) => return None,
        None => link, // 從瀏覽器複製時可能少了開頭。
    };
    let rest = rest.split('#').next()?;
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    // 主機只能是一般的名稱。帳號（youtube.com@別的網站）、反斜線與長得像的外文字母都不收。
    let plain = host.bytes().all(|letter| letter.is_ascii_alphanumeric() || b".-".contains(&letter));
    let known = |name: &&str| host.strip_suffix(*name).is_some_and(|front| front.is_empty() || front.ends_with('.'));
    (plain && HOSTS.iter().any(known)).then_some((host, path, query))
}

/// 取出影片代號，或說明這個連結為什麼不能用。
pub fn video_id(link: &str) -> Result<String, String> {
    let (host, path, query) = split(link).ok_or("只支援 YouTube 的連結")?;
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let first = parts.next();
    let id = match first {
        _ if host.ends_with("youtu.be") => first,
        Some("shorts" | "embed" | "live" | "v") => parts.next(),
        _ => query.split('&').find_map(|pair| pair.strip_prefix("v=")),
    };
    id.filter(|id| id.len() == 11 && id.bytes().all(|letter| letter.is_ascii_alphanumeric() || b"-_".contains(&letter)))
        .map(str::to_owned)
        .ok_or_else(|| "這不是單一影片的連結，請開啟影片後再複製網址".into())
}

/// 標題只當成一行文字。控制字元與改變書寫方向的字元會讓畫面看起來是別的內容。
fn clean(title: &str) -> String {
    let hidden = |letter: &char| matches!(letter, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let text: String = title
        .chars()
        .filter(|letter| !hidden(letter))
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(200).collect()
}

// ---------------------------------------------------------------- 尋找程式

/// 依序找程式旁邊、PATH 的絕對路徑與常見的安裝位置。和 FFmpeg 一樣不看目前目錄。
pub fn find() -> Option<PathBuf> {
    search("yt-dlp")
}

pub fn check(program: &Path) -> Result<(), String> {
    if !program.is_absolute() || !program.is_file() {
        return Err("請指定 yt-dlp 執行檔的絕對路徑".into());
    }
    Ok(())
}

fn search(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", env::consts::EXE_SUFFIX);
    let beside = env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf()));
    let path = env::var_os("PATH").unwrap_or_default();
    beside
        .into_iter()
        .chain(env::split_paths(&path))
        .chain(installed())
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(&name))
        .find(|candidate| candidate.is_file())
}

/// WinGet、pip、Scoop、Chocolatey 與 Deno 安裝程式放執行檔的資料夾。
/// 剛裝好的程式還不在我們的 PATH 裡，pip 則常常根本沒有加進去。
fn installed() -> Vec<PathBuf> {
    let root = |name: &str| env::var_os(name).map(PathBuf::from);
    let inside = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut folders = Vec::new();
    if let Some(local) = root("LOCALAPPDATA") {
        folders.push(local.join("Microsoft/WinGet/Links"));
        folders.extend(inside(local.join("Microsoft/WinGet/Packages")));
        folders.extend(inside(local.join("Programs/Python")).map(|python| python.join("Scripts")));
    }
    if let Some(roaming) = root("APPDATA") {
        folders.extend(inside(roaming.join("Python")).map(|python| python.join("Scripts")));
    }
    if let Some(programs) = root("ProgramFiles") {
        folders.push(programs.join("WinGet/Links"));
        folders.extend(inside(programs.join("WinGet/Packages")));
    }
    if let Some(home) = root("USERPROFILE") {
        folders.extend([home.join("scoop/shims"), home.join(".deno/bin")]);
    }
    if let Some(data) = root("ProgramData") {
        folders.push(data.join("chocolatey/bin"));
    }
    folders
}

// ---------------------------------------------------------------- 下載

/// 下載到新建立的 folder，成功後裡面只有一個音樂檔；失敗或取消就整個刪掉。
pub fn download(
    program: &Path,
    ffmpeg: &Path,
    link: &str,
    folder: &Path,
    cancel: &AtomicBool,
    report: &dyn Fn(Step),
) -> Result<Download, String> {
    let id = video_id(link)?;
    check(program)?;
    ffmpeg::check(ffmpeg)?;
    create(folder)?;
    fetch(program, ffmpeg, &id, folder, cancel, report).inspect_err(|_| remove(folder))
}

/// 已經存在就會失敗，所以裡面一定都是這次下載的東西，可以整個刪掉。
fn create(folder: &Path) -> Result<(), String> {
    fs::create_dir(folder).map_err(|error| format!("無法建立暫存資料夾：{error}"))
}

/// 剛結束的程式可能還沒放開檔案，等一下再試。
fn remove(folder: &Path) {
    for _ in 0..20 {
        if fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn fetch(
    program: &Path,
    ffmpeg: &Path,
    id: &str,
    folder: &Path,
    cancel: &AtomicBool,
    report: &dyn Fn(Step),
) -> Result<Download, String> {
    let temp = folder.join("temp");
    create(&temp)?;
    report(Step::Reading);
    let deno = search("deno");
    let mut finished = Finished::default();
    // 請求看起來不像瀏覽器時，YouTube 常常只列出格式，真正下載卻回 403，所以先模擬瀏覽器。
    for browser in [Some("chrome"), Some("safari"), None] {
        if browser.is_some() && finished.log.contains(NO_BROWSER) {
            continue;
        }
        let mut command = ffmpeg::command(program);
        command
            .args(arguments(id, ffmpeg, deno.as_deref(), browser))
            .current_dir(folder)
            .env("YTDLP_NO_PLUGINS", "1")
            // 單一執行檔版的 yt-dlp 會先解壓縮到暫存區，中途取消時來不及清掉。
            .envs(["TEMP", "TMP", "TMPDIR"].map(|name| (name, &temp)));
        finished = run(&mut command, cancel, report)?;
        if finished.success || !WORTH_RETRYING.iter().any(|reason| finished.log.contains(reason)) {
            break;
        }
        if browser.is_some() {
            report(Step::Retrying);
        }
    }
    remove(&temp);

    let file = if finished.success { downloaded(folder, id) } else { None };
    let file = file.ok_or_else(|| explain(&finished.log, program))?;
    let text = |key: &str| finished.info.get(key).and_then(Value::as_str).unwrap_or_default();
    let title = clean(text("title"));
    let path = if has_extension(&file, &["mp4", "webm", "mkv", "mov"]) {
        report(Step::Finishing);
        only_sound(ffmpeg, &file, text("acodec"), cancel)?
    } else {
        file
    };
    Ok(Download {
        id: id.into(),
        title: if title.is_empty() { id.into() } else { title },
        path,
    })
}

fn arguments(id: &str, ffmpeg: &Path, deno: Option<&Path>, browser: Option<&str>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        // 使用者的設定檔與外掛可以要求執行別的程式；下載額外元件與快取也都不需要。
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-remote-components",
        "--no-cache-dir",
        // 只要這一支影片。轉到別的網站就停下來，直播沒有結尾所以不收。
        "--use-extractors",
        "youtube",
        "--no-playlist",
        "--match-filters",
        "!is_live",
        "--max-filesize",
        &format!("{MEGABYTES}M"),
        "--socket-timeout",
        "20",
        "--retries",
        "3",
        "--fragment-retries",
        "3",
        // 沒有單獨的音軌時才下載影片，畫面用不到，挑小的就好。
        "--format",
        "bestaudio/best[height<=640]/best",
        "--output",
        &format!("{id}.%(ext)s"),
        // 標題用 JSON 印出來，裡面有換行或奇怪的字元也不會和其他訊息混在一起。
        "--encoding",
        "utf-8",
        "--no-simulate",
        "--no-quiet",
        "--print",
        &format!("pre_process:{INFO}%(.{{title}})j"),
        "--print",
        &format!("video:{INFO}%(.{{acodec}})j"),
        "--newline",
        "--progress",
        "--progress-delta",
        "0.2",
        "--progress-template",
        &format!("download:{PROGRESS}%(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"),
        "--ffmpeg-location",
    ]
    .map(OsString::from)
    .into();
    arguments.push(ffmpeg.into());
    if let Some(deno) = deno {
        let mut runtime = OsString::from("deno:");
        runtime.push(deno);
        arguments.extend(["--js-runtimes".into(), runtime]);
    }
    if let Some(browser) = browser {
        arguments.extend(["--impersonate".into(), browser.into()]);
    }
    arguments.extend(["--".into(), format!("https://www.youtube.com/watch?v={id}").into()]);
    arguments
}

#[derive(Default)]
struct Finished {
    success: bool,
    info: Map<String, Value>,
    log: String,
}

/// 執行 yt-dlp 並隨時回報進度。取消或檔案太大就連同它啟動的程式一起結束。
fn run(command: &mut Command, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<Finished, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("無法啟動 yt-dlp：{error}"))?;
    let output = child.stdout.take().expect("已設為 pipe");
    let mut errors = child.stderr.take().expect("已設為 pipe");
    let (sender, lines) = channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                let _ = sender.send(String::from_utf8_lossy(&line).trim_end().to_owned());
            }
        });
        let errors = scope.spawn(move || {
            let mut data = Vec::new();
            let _ = errors.read_to_end(&mut data);
            data
        });
        let mut finished = Finished::default();
        let mut stopped = None;
        while stopped.is_none() {
            if cancel.load(Ordering::Relaxed) {
                stopped = Some(CANCELLED.to_owned());
                break;
            }
            let line = match lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if let Some(numbers) = line.strip_prefix(PROGRESS) {
                if let Some((done, total)) = progress(numbers) {
                    if done.max(total.unwrap_or(0)) > MEGABYTES << 20 {
                        stopped = Some(too_large());
                    }
                    report(Step::Downloading(done, total));
                }
            } else if let Some(info) = line.strip_prefix(INFO) {
                if let Ok(Value::Object(info)) = serde_json::from_str(info) {
                    finished.info.extend(info);
                }
            } else {
                finished.log.push_str(&line);
                finished.log.push('\n');
            }
        }
        if stopped.is_some() {
            ffmpeg::kill(&mut child);
        }
        let status = child.wait().map_err(|error| error.to_string())?;
        finished.success = status.success();
        finished.log.push_str(&String::from_utf8_lossy(&errors.join().expect("讀取執行緒不會中斷")));
        match stopped {
            Some(reason) => Err(reason),
            None => Ok(finished),
        }
    })
}

/// 「已下載 總量」；不知道的總量會是 NA，估計的總量帶小數。
fn progress(numbers: &str) -> Option<(u64, Option<u64>)> {
    let mut numbers = numbers.split(' ').map(|number| {
        let number = number.parse::<f64>().ok()?;
        (number.is_finite() && number >= 0.0).then_some(number as u64)
    });
    let done = numbers.next()??;
    Some((done, numbers.next().flatten().filter(|&total| total > 0)))
}

fn downloaded(folder: &Path, id: &str) -> Option<PathBuf> {
    let mut files = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    files.find(|path| path.file_stem().is_some_and(|stem| stem == id) && has_extension(path, &audio::EXTENSIONS))
}

/// 從影片容器取出聲音，原樣複製不重新壓縮。
fn only_sound(program: &Path, video: &Path, codec: &str, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let sound = video.with_extension(match codec {
        "opus" => "opus",
        codec if codec.starts_with("mp4a") => "m4a",
        _ => "mka",
    });
    let mut command = ffmpeg::command(program);
    command
        .args(["-y", "-v", "error", "-nostdin"])
        .args(ffmpeg::media_input(video)?)
        .args(["-map", "0:a:0", "-vn", "-c:a", "copy"])
        .arg(&sound);
    ffmpeg::capture(&mut command, cancel, None)
        .map_err(|error| if error == CANCELLED { error } else { format!("無法取出聲音：{error}") })?;
    let _ = fs::remove_file(video);
    Ok(sound)
}

// ---------------------------------------------------------------- 失敗的說明

const NO_BROWSER: &str = "Impersonate target";

/// 換一種連線方式可能有用的失敗；影片不存在之類的原因，再試幾次都一樣。
const WORTH_RETRYING: [&str; 5] = [NO_BROWSER, "HTTP Error 403", "not a bot", "curl: (35)", "curl: (56)"];

/// yt-dlp 的訊息裡常見的字句，以及使用者能怎麼辦。前面的比較明確，先符合的為準。
const REASONS: [(&[&str], &str); 10] = [
    (
        &["does not pass filter", "Premieres in", "live event will begin"],
        "這是直播或還沒開始的首播，請等它結束、可以正常重播之後再匯入。",
    ),
    (
        &["not a bot", "captcha"],
        "YouTube 要求登入來確認不是機器人。這通常和目前的網路有關，例如 VPN、公司網路，或短時間內下載太多次。\
         請過一陣子或換個網路再試；MirrorBeat 不會讀取你的 YouTube 帳號。",
    ),
    (&["confirm your age", "age-restricted"], "這支影片有年齡限制，必須登入才能播放，所以無法匯入。"),
    (
        &["Private video", "video is private", "members", "requires payment"],
        "這是私人、會員限定或付費的影片，沒有公開就無法匯入。",
    ),
    (&["in your country", "geo restriction", "in your location"], "這支影片沒有開放給你所在的地區。"),
    (&["DRM"], "這支影片有版權保護（DRM），無法匯入。"),
    (
        &["HTTP Error 429", "rate-limited"],
        "短時間內下載太多次，YouTube 暫時不讓這個網路下載。請過一個小時再試。",
    ),
    (
        &["CERTIFICATE_VERIFY_FAILED", "curl: (60)"],
        "無法確認連線的安全憑證，可能是防毒軟體或公司網路攔截了連線。",
    ),
    (
        &[
            "curl: (", "getaddrinfo", "Failed to resolve", "Failed to establish", "timed out", "Connection aborted",
            "Connection reset", "WinError 100", "connect to proxy",
        ],
        "連不上 YouTube，請檢查網路、防火牆或 VPN。",
    ),
    (
        &["Video unavailable", "has been removed", "no longer available", "This video is not available"],
        "找不到這支影片，可能已經刪除或下架。請確認在瀏覽器裡能正常播放。",
    ),
];

fn too_large() -> String {
    format!("這支影片太大（超過 {MEGABYTES} MB），請改用比較短的影片。")
}

fn explain(log: &str, program: &Path) -> String {
    // 警告常常和失敗無關，有錯誤訊息時只看錯誤。
    let errors: Vec<&str> = log.lines().filter(|line| line.contains("ERROR: ")).collect();
    let main = if errors.is_empty() { log.to_owned() } else { errors.join("\n") };
    let has = |text: &str, words: &[&str]| words.iter().any(|word| text.contains(word));
    let update = update(program);
    let advice = if has(&main, &["no such option"]) {
        format!("這個 yt-dlp 太舊了，請先更新：\n{update}")
    } else if has(&main, &["larger than max-filesize"]) {
        too_large()
    } else if let Some((_, advice)) = REASONS.iter().find(|(words, _)| has(&main, words)) {
        (*advice).into()
    } else if has(log, &["No supported JavaScript runtime", "challenge solving failed", "Signature solving failed"]) {
        // 官方的執行檔已經包含解題用的指令稿，用 pip 安裝的要另外裝。
        "yt-dlp 需要 Deno 才能處理這支影片。請在「終端機」執行：\nwinget install DenoLand.Deno\n\n\
         如果 yt-dlp 是用 pip 安裝的，還要執行：\npython -m pip install -U \"yt-dlp[default]\""
            .into()
    } else {
        format!("YouTube 沒有讓 yt-dlp 下載。最常見的原因是 yt-dlp 太舊，跟不上 YouTube 的改變，請先更新：\n{update}")
    };
    let last = errors.last().copied().or_else(|| log.lines().rfind(|line| !line.trim().is_empty()));
    match last.map(shorten) {
        Some(message) => format!("{advice}\n\nyt-dlp 的訊息：{message}"),
        None => advice,
    }
}

/// 同一件事 yt-dlp 會重複說好幾遍，後面還有請人回報問題的說明；只留下開頭。
fn shorten(line: &str) -> String {
    let line = line.split(" (caused by ").next().unwrap_or(line);
    let line = line.split("; please report this issue").next().unwrap_or(line);
    line.trim().chars().take(300).collect()
}

/// 更新的方法要看當初是怎麼安裝的。
fn update(program: &Path) -> &'static str {
    if program.to_string_lossy().to_lowercase().contains("winget") {
        "winget upgrade yt-dlp.yt-dlp"
    } else if program.parent().is_some_and(|folder| folder.ends_with("Scripts")) {
        "python -m pip install -U \"yt-dlp[default]\""
    } else {
        "yt-dlp -U"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_ids_come_from_every_kind_of_link() {
        for link in [
            "https://www.youtube.com/watch?v=abcdefghijk&t=3",
            "https://www.youtube.com/watch?list=PL123&v=abcdefghijk#top",
            "https://youtu.be/abcdefghijk?si=x",
            "https://m.youtube.com/shorts/abcdefghijk",
            "https://www.youtube.com/live/abcdefghijk",
            "https://music.youtube.com/watch?v=abcdefghijk",
            "https://www.youtube-nocookie.com/embed/abcdefghijk",
            "HTTP://YouTube.com/watch?v=abcdefghijk",
            "  youtu.be/abcdefghijk \r\n",
        ] {
            assert_eq!(video_id(link).as_deref(), Ok("abcdefghijk"), "{link}");
        }
        assert_eq!(video_id("https://youtu.be/-_Abc123-_9").as_deref(), Ok("-_Abc123-_9"));
    }

    #[test]
    fn links_that_only_look_like_youtube_are_refused() {
        for link in [
            "",
            "你好",
            "https://example.com/watch?v=abcdefghijk",
            "https://evil.example/youtube.com/watch?v=abcdefghijk",
            "https://youtube.com.evil.example/watch?v=abcdefghijk",
            "https://notyoutube.com/watch?v=abcdefghijk",
            "https://youtube.com@evil.example/watch?v=abcdefghijk",
            "https://evil.example@www.youtube.com/watch?v=abcdefghijk",
            "https://evil.example\\.youtube.com/watch?v=abcdefghijk",
            "https://evil.example?.youtube.com/watch?v=abcdefghijk",
            "https://evil.example#.youtube.com/watch?v=abcdefghijk",
            "https://www.you\ttube.com/watch?v=abcdefghijk",
            "https://youtub\u{0435}.com/watch?v=abcdefghijk",
            "http://127.0.0.1/watch?v=abcdefghijk",
            "file:///c:/youtube.com/watch?v=abcdefghijk",
            "javascript://youtube.com/watch?v=abcdefghijk",
            "--exec=calc https://youtu.be/abcdefghijk",
            "C:\\youtube.com\\abcdefghijk",
        ] {
            assert_eq!(video_id(link), Err("只支援 YouTube 的連結".into()), "{link:?}");
        }
    }

    #[test]
    fn links_without_exactly_one_video_are_refused() {
        for link in [
            "https://youtu.be/",
            "https://www.youtube.com/",
            "https://www.youtube.com/watch?v=abc",
            "https://www.youtube.com/watch?v=abcdefghijkl",
            "https://www.youtube.com/watch?v=abcdefg%20jk",
            "https://www.youtube.com/watch?v=\"abcdefghi",
            "https://youtu.be/%(title)s12",
            "https://www.youtube.com/playlist?list=PL1234567890",
            "https://www.youtube.com/@channel/videos",
        ] {
            assert!(video_id(link).unwrap_err().contains("單一影片"), "{link}");
        }
    }

    #[test]
    fn titles_become_one_plain_line() {
        assert_eq!(clean("  第一行\r\n第二行\t\u{7}結尾 "), "第一行 第二行 結尾");
        assert_eq!(clean("song\u{202e}gpj.exe\u{2066}"), "songgpj.exe");
        assert_eq!(clean(&"長".repeat(5000)).chars().count(), 200);
        assert_eq!(clean("\n\u{202e}"), "");
    }

    #[test]
    fn arguments_keep_other_people_out() {
        let ffmpeg = Path::new("C:/工具/ffmpeg.exe");
        let arguments = arguments("-abcdefghij", ffmpeg, Some(Path::new("C:/deno.exe")), Some("chrome"));
        let has = |words: &[&str]| arguments.windows(words.len()).any(|part| part == words);
        for words in [
            &["--ignore-config"][..],
            &["--no-plugin-dirs"],
            &["--no-remote-components"],
            &["--no-playlist"],
            &["--use-extractors", "youtube"],
            &["--max-filesize", "500M"],
            &["--ffmpeg-location", "C:/工具/ffmpeg.exe"],
            &["--js-runtimes", "deno:C:/deno.exe"],
            &["--impersonate", "chrome"],
        ] {
            assert!(has(words), "{words:?}");
        }
        // 代號可以用減號開頭，前面一定要有「--」，才不會被當成選項。
        assert!(arguments.ends_with(&["--".into(), "https://www.youtube.com/watch?v=-abcdefghij".into()]));
    }

    #[test]
    fn progress_accepts_unknown_and_estimated_totals() {
        assert_eq!(progress("1024 296100"), Some((1024, Some(296_100))));
        assert_eq!(progress("1024 NA"), Some((1024, None)));
        assert_eq!(progress("0 2048.75"), Some((0, Some(2048))));
        for text in ["", "NA NA", "-5 10", "nan 1", "inf 1"] {
            assert_eq!(progress(text), None, "{text}");
        }
    }

    #[test]
    fn failures_are_explained() {
        let program = Path::new("C:/tools/yt-dlp.exe");
        let runtime = "WARNING: [youtube] No supported JavaScript runtime could be found. Only deno is enabled\n";
        for (log, expected) in [
            ("yt-dlp: error: no such option: --no-remote-components", "太舊"),
            ("[download] 標題 does not pass filter (!is_live), skipping ..", "直播"),
            ("[download] File is larger than max-filesize (9 bytes > 1 bytes). Aborting.", "500 MB"),
            ("ERROR: [youtube] abcdefghijk: Sign in to confirm you’re not a bot. Use --cookies", "機器人"),
            ("ERROR: [youtube] abcdefghijk: Sign in to confirm your age. This video may be inappropriate", "年齡"),
            ("ERROR: [youtube] abcdefghijk: Private video. Sign in if you've been granted access", "私人"),
            ("ERROR: [youtube] abcdefghijk: Join this channel to get access to members-only content", "會員"),
            (
                "ERROR: [youtube] abcdefghijk: Video unavailable. The uploader has not made this video available in \
                 your country",
                "地區",
            ),
            ("ERROR: [youtube] abcdefghijk: Video unavailable. This video has been removed by the uploader", "刪除"),
            ("ERROR: [youtube] abcdefghijk: Unable to download API page: HTTP Error 429: Too Many Requests", "一個小時"),
            ("ERROR: [youtube] abcdefghijk: Failed to perform, curl: (6) Could not resolve host", "網路"),
            ("ERROR: [youtube] abcdefghijk: Failed to establish a new connection: [WinError 10061]", "網路"),
            ("ERROR: unable to download video data: HTTP Error 403: Forbidden", "yt-dlp -U"),
        ] {
            let text = explain(log, program);
            assert!(text.contains(expected), "{log}\n→ {text}");
            // 沒有 JavaScript 執行環境只是警告，不能蓋過真正的原因。
            if !log.contains("403") {
                assert!(explain(&format!("{runtime}{log}"), program).contains(expected), "{log}");
            }
        }
        let text = explain(&format!("{runtime}ERROR: [youtube] abcdefghijk: Requested format is not available"), program);
        assert!(text.contains("winget install DenoLand.Deno"), "{text}");
    }

    #[test]
    fn update_instructions_match_the_installation() {
        let advice = |program: &str| update(Path::new(program));
        assert_eq!(advice("C:/AppData/Microsoft/WinGet/Packages/yt-dlp.yt-dlp_x/yt-dlp.exe"), "winget upgrade yt-dlp.yt-dlp");
        assert!(advice("C:/Python313/Scripts/yt-dlp.exe").contains("pip"));
        assert_eq!(advice("C:/tools/yt-dlp.exe"), "yt-dlp -U");
    }

    #[test]
    fn long_messages_are_cut() {
        let line = "ERROR: 連不上 (caused by TransportError('連不上')); please report this issue on  https://example.com";
        assert_eq!(shorten(line), "ERROR: 連不上");
        assert_eq!(shorten(&"x".repeat(5000)).len(), 300);
    }
}
