//! 用假的 yt-dlp 走完整個下載流程，不連網路。

mod support;

use mirrorbeat::{
    ffmpeg,
    tools::{self, Tool, Toolbox},
    youtube::{self, Failure, Programs, Step},
    CANCELLED,
};
use std::{
    cell::RefCell,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use support::FakeYtDlp;

const LINK: &str = "https://youtu.be/abcdefghijk?si=x";
const EXE: &str = env::consts::EXE_SUFFIX;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("mirrorbeat_youtube_{}_{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn fake(&self) -> FakeYtDlp {
        FakeYtDlp::new(&self.0.join("程式"))
    }

    fn target(&self) -> PathBuf {
        self.0.join("下載")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 不需要轉檔的測試用不到真的 FFmpeg，只要是存在的檔案就好。
fn programs(fake: &FakeYtDlp) -> Programs {
    Programs {
        yt_dlp: fake.program.clone(),
        ffmpeg: fake.program.clone(),
        deno: None,
    }
}

fn run(folder: &Folder, fake: &FakeYtDlp) -> (Result<youtube::Download, Failure>, Vec<Step>) {
    let steps = RefCell::new(Vec::new());
    let report = |step| steps.borrow_mut().push(step);
    let cancel = AtomicBool::new(false);
    let result = youtube::download(&programs(fake), LINK, &folder.target(), &cancel, &report);
    (result, steps.into_inner())
}

fn reason(folder: &Folder, fake: &FakeYtDlp) -> String {
    run(folder, fake).0.unwrap_err().reason
}

#[test]
fn the_current_directory_is_never_searched() {
    // 目前目錄與環境變數是整個程序共用的，所以在另一個程序裡找。
    if let Some(expected) = env::var_os("MIRRORBEAT_EXPECTED") {
        assert_eq!(tools::search(Tool::YtDlp).unwrap_or_default(), PathBuf::from(expected));
        let local = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
        assert_eq!(Toolbox::of_user().is_some(), local.is_absolute());
        return;
    }
    let folder = Folder::new("search");
    let place = |name: &str| {
        let path = folder.0.join(name).join(format!("yt-dlp{EXE}"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"").unwrap();
        path
    };
    place("專案");
    place("專案/bin");
    let found = |path: &str, local: &str, expected: &Path| {
        let mut command = Command::new(env::current_exe().unwrap());
        command.args(["--exact", "the_current_directory_is_never_searched"]);
        for name in ["APPDATA", "ProgramFiles", "ProgramData", "USERPROFILE"] {
            command.env(name, folder.0.join("空的"));
        }
        command.current_dir(folder.0.join("專案")).env("PATH", path).env("LOCALAPPDATA", local);
        assert!(command.env("MIRRORBEAT_EXPECTED", expected).output().unwrap().status.success(), "{path} {local}");
    };
    let separator = if cfg!(windows) { ";" } else { ":" };
    let relative = [".", "", "bin"].join(separator);
    found(&relative, ".", Path::new(""));
    let installed = place("工具");
    let absolute = [relative.as_str(), installed.parent().unwrap().to_str().unwrap()].join(separator);
    found(&absolute, ".", &installed);
    // 剛用 WinGet 裝好的還不在 PATH 裡。
    let winget = place("本機/Microsoft/WinGet/Packages/yt-dlp.yt-dlp_Source");
    found(&relative, folder.0.join("本機").to_str().unwrap(), &winget);
}

#[test]
fn downloads_only_the_sound_of_one_video() {
    let folder = Folder::new("sound");
    let fake = folder.fake();
    fs::write(folder.0.join("程式/sound.m4a"), b"sound").unwrap();
    fake.plan(
        "plan",
        &[
            r#"info {"title": "\u602a\n\u202e\"%(ext)s\" ../\\:*? \ud83c\udfb5"}"#,
            "print [download] Destination: abcdefghijk.m4a",
            "progress 1024 NA",
            "progress 2048 4096",
            r#"info {"acodec": "mp4a.40.2"}"#,
            "copy sound.m4a",
        ],
    );
    let (result, steps) = run(&folder, &fake);
    let download = result.unwrap();
    assert_eq!(download.id, "abcdefghijk");
    assert_eq!(download.title, r#"怪 "%(ext)s" ../\:*? 🎵"#);
    assert_eq!(download.path, folder.target().join("abcdefghijk.m4a"));
    assert_eq!(fs::read(&download.path).unwrap(), b"sound");
    assert_eq!(fs::read_dir(folder.target()).unwrap().count(), 1, "不能留下暫存檔");
    assert_eq!(steps, [Step::Reading, Step::Downloading(1024, None), Step::Downloading(2048, Some(4096))]);

    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let temp = folder.target().join("temp").display().to_string();
    let deno = format!("DENO_DIR={}", Path::new(&temp).join("deno").display());
    for line in ["--ignore-config", "YTDLP_NO_PLUGINS=1", &format!("TEMP={temp}"), &deno] {
        assert!(calls[0].lines().any(|other| other == line), "{line}\n{}", calls[0]);
    }
    // 目前目錄是剛建立的資料夾，網址是重新組合的。
    assert!(calls[0].lines().any(|line| line.starts_with("folder=") && line.ends_with("下載")), "{}", calls[0]);
    assert!(calls[0].contains("\n--\nhttps://www.youtube.com/watch?v=abcdefghijk\nYTDLP"), "{}", calls[0]);
}

#[test]
fn other_connections_are_tried_only_when_they_may_help() {
    let folder = Folder::new("retry");
    let fake = folder.fake();
    fs::write(folder.0.join("程式/sound.m4a"), b"sound").unwrap();
    let success = [r#"info {"title": "song"}"#, "copy sound.m4a"];
    let browsers = || -> Vec<String> {
        let name = |call: String| call.lines().skip_while(|line| *line != "--impersonate").nth(1).map(str::to_owned);
        let calls = fake.calls().into_iter().map(|call| name(call).unwrap_or_default()).collect();
        fs::remove_file(folder.0.join("程式/calls.txt")).unwrap();
        calls
    };

    fake.plan("plan", &success);
    fake.plan("plan-chrome", &["error ERROR: unable to download video data: HTTP Error 403: Forbidden", "exit 1"]);
    let (result, steps) = run(&folder, &fake);
    assert_eq!(result.unwrap().title, "song");
    assert_eq!(steps, [Step::Reading, Step::Retrying]);
    assert_eq!(browsers(), ["chrome", "safari"]);
    fs::remove_dir_all(folder.target()).unwrap();

    // 這個 yt-dlp 沒有附模擬瀏覽器的元件，直接改用一般的連線。
    fake.plan("plan-chrome", &["error YoutubeDLError: Impersonate target \"chrome\" is not available.", "exit 1"]);
    run(&folder, &fake).0.unwrap();
    assert_eq!(browsers(), ["chrome", ""]);
    fs::remove_dir_all(folder.target()).unwrap();

    fake.plan("plan-chrome", &["error ERROR: [youtube] abcdefghijk: Video unavailable", "exit 1"]);
    assert!(reason(&folder, &fake).contains("找不到這支影片"));
    assert_eq!(browsers(), ["chrome"]);
}

#[test]
fn failures_leave_nothing_behind() {
    let folder = Folder::new("failure");
    let fake = folder.fake();
    fake.plan("plan", &["progress 10 20", "error ERROR: [youtube] abcdefghijk: Private video. Sign in", "exit 1"]);
    let error = reason(&folder, &fake);
    assert!(error.contains("私人") && error.contains("Private video"), "{error}");
    assert!(!folder.target().exists());

    // 直播與太大的檔案會正常結束，只是沒有檔案。
    fake.plan("plan", &["print [download] song does not pass filter (!is_live), skipping .."]);
    assert!(reason(&folder, &fake).contains("直播"));
    fake.plan("plan", &[]);
    assert!(run(&folder, &fake).0.is_err());
    assert!(!folder.target().exists());

    // 已經存在的資料夾不是這次建立的，裡面的東西不能動。
    fs::create_dir(folder.target()).unwrap();
    fs::write(folder.target().join("別人的檔案.txt"), b"keep").unwrap();
    let calls = fake.calls().len();
    assert!(run(&folder, &fake).0.is_err());
    assert_eq!(fs::read(folder.target().join("別人的檔案.txt")).unwrap(), b"keep");
    assert_eq!(fake.calls().len(), calls, "還沒執行就該停下來");
}

#[test]
fn bad_links_and_programs_are_refused_before_anything_runs() {
    let folder = Folder::new("refuse");
    let fake = folder.fake();
    let refused = |programs: Programs, link: &str, expected: &str| {
        let result = youtube::download(&programs, link, &folder.target(), &AtomicBool::new(false), &|_| {});
        let Failure { reason, outdated } = result.unwrap_err();
        assert!(reason.contains(expected) && !outdated, "{reason}");
    };
    refused(programs(&fake), "https://example.com/watch?v=abcdefghijk", "YouTube");
    refused(programs(&fake), "https://www.youtube.com/playlist?list=PL123", "單一影片");
    let relative = PathBuf::from(format!("yt-dlp{EXE}"));
    refused(Programs { yt_dlp: relative.clone(), ..programs(&fake) }, LINK, "yt-dlp 執行檔的絕對路徑");
    refused(Programs { ffmpeg: relative, ..programs(&fake) }, LINK, "FFmpeg 執行檔的絕對路徑");
    assert!(fake.calls().is_empty() && !folder.target().exists());
}

#[test]
fn stuck_downloads_can_be_cancelled() {
    let folder = Folder::new("cancel");
    let fake = folder.fake();
    // 其他系統還不會結束整個程序樹。
    fake.plan("plan", if cfg!(windows) { &["child", "progress 10 20", "wait"] } else { &["progress 10 20", "wait"] });
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let report = |step| {
        if step == Step::Downloading(10, Some(20)) {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let result = youtube::download(&programs(&fake), LINK, &folder.target(), &cancel, &report);
    assert_eq!(result, Err(CANCELLED.to_owned().into()));
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    // 還有程式在執行的話，Windows 不讓人刪掉它的目前目錄。
    assert!(!folder.target().exists());
}

#[test]
fn huge_downloads_are_stopped() {
    let folder = Folder::new("huge");
    let fake = folder.fake();
    fake.plan("plan", &["progress 1024 600000000.5", "wait"]);
    let started = Instant::now();
    assert!(reason(&folder, &fake).contains("500 MB"));
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    assert!(!folder.target().exists());
}

#[test]
fn sound_is_taken_out_of_videos_without_encoding_it_again() {
    let Some(program) = ffmpeg::find() else {
        eprintln!("略過：找不到 FFmpeg");
        return;
    };
    let folder = Folder::new("video");
    let fake = folder.fake();
    let cancel = AtomicBool::new(false);
    let run = |arguments: &[&str]| {
        let mut command = ffmpeg::command(&program);
        command.current_dir(folder.0.join("程式")).args(["-v", "error", "-nostdin"]).args(arguments);
        String::from_utf8(ffmpeg::capture(&mut command, &cancel, None).unwrap()).unwrap()
    };
    let packets = |file: &Path| run(&["-i", file.to_str().unwrap(), "-map", "0:a", "-c", "copy", "-f", "hash", "-"]);
    let (sine, picture) = ("sine=frequency=440:duration=2", "testsrc=size=64x64:rate=5:duration=2");
    run(&["-f", "lavfi", "-i", sine, "-f", "lavfi", "-i", picture, "-c:a", "aac", "-c:v", "mpeg4", "video.mp4"]);
    run(&["-f", "lavfi", "-i", sine, "-c:a", "libopus", "sound.webm"]);
    for (file, codec, extension) in
        [("video.mp4", "mp4a.40.2", "m4a"), ("sound.webm", "opus", "opus"), ("video.mp4", "unknown", "mka")]
    {
        fake.plan("plan", &[&format!(r#"info {{"title": "song", "acodec": "{codec}"}}"#), &format!("copy {file}")]);
        let target = folder.target();
        let steps = RefCell::new(Vec::new());
        let report = |step| steps.borrow_mut().push(step);
        let programs = Programs { ffmpeg: program.clone(), ..programs(&fake) };
        let download = youtube::download(&programs, LINK, &target, &cancel, &report).unwrap();
        assert_eq!(download.path, target.join(format!("abcdefghijk.{extension}")));
        assert_eq!(packets(&download.path), packets(&folder.0.join("程式").join(file)));
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1, "影片用完就要刪掉");
        assert_eq!(steps.into_inner(), [Step::Reading, Step::Finishing]);
        fs::remove_dir_all(target).unwrap();
    }
}
