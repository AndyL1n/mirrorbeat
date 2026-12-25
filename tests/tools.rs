//! 用本機的伺服器與假的程式走完一鍵安裝，不連網路，也不碰使用者的資料夾。
#![cfg(windows)]

mod support;

use mirrorbeat::{
    tools::{checksum, Checksum, Installed, Source, Step, Tool, Toolbox},
    CANCELLED,
};
use std::{
    cell::RefCell,
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use support::{
    compiled,
    server::{zip, Reply, Server},
};

const CODE: &str = "0123456789abcdef0123456789abcdef";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("mirrorbeat_tools_{}_{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// 路徑裡有空白與中文，和很多人的使用者資料夾一樣。
    fn toolbox(&self, server: &Server) -> Toolbox {
        let sources = ["/ffmpeg.zip", "/yt-dlp.zip", "/deno.zip"].map(|path| server.source(path));
        Toolbox::with_sources(self.0.join("工具 資料夾"), sources)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 一次發行：程式、它自己回報的版本，以及只有這一版才有的檔案。
fn release(version: &str) -> Vec<u8> {
    let program = fs::read(compiled()).unwrap();
    let about = format!("prints {version}\n");
    let own = format!("_internal/{version}/data.bin");
    zip(&[("yt-dlp.exe", &program), ("README.txt", about.as_bytes()), ("_internal/", b""), (&own, b"data")])
}

/// 安裝一次，連同經過的步驟。
fn install(toolbox: &Toolbox, tool: Tool) -> (Result<Installed, String>, Vec<Step>) {
    let steps = RefCell::new(Vec::new());
    let result = toolbox.install(tool, &AtomicBool::new(false), &|step| steps.borrow_mut().push(step));
    (result, steps.into_inner())
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries.map(|entry| entry.file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// 程式直接回報的版本。
fn answer(program: &Path) -> String {
    let output = Command::new(program).arg("--version").output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn installs_skips_and_updates() {
    let folder = Folder::new("install");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("2026.01.02"));
    assert_eq!((toolbox.program(Tool::YtDlp), toolbox.installed(Tool::YtDlp)), (None, None));

    let (result, steps) = install(&toolbox, Tool::YtDlp);
    let first = result.unwrap();
    let total = release("2026.01.02").len() as u64;
    assert_eq!(first.version, "2026.01.02");
    assert_eq!(first.size, fs::metadata(compiled()).unwrap().len() + "prints 2026.01.02\n".len() as u64 + 4);
    assert_eq!((steps[0], *steps.last().unwrap()), (Step::Checking, Step::Unpacking));
    assert!(steps.contains(&Step::Downloading(total, Some(total))), "{steps:?}");
    let program = toolbox.program(Tool::YtDlp).unwrap();
    assert!(program == toolbox.folder().join("yt-dlp/yt-dlp.exe") && toolbox.owns(&program) && !toolbox.owns(compiled()));
    assert_eq!(answer(&program), "2026.01.02");
    assert_eq!(names(toolbox.folder()), ["yt-dlp"], "不能留下暫存或鎖");
    assert_eq!(server.requests().len(), 2);
    for request in server.requests() {
        // 只報上程式名稱，不能帶著電腦或使用者的資料。
        let headers = request.lines().skip(1).filter(|line| !line.is_empty()).map(str::to_lowercase);
        let headers: Vec<_> = headers.filter(|line| !line.starts_with("host: ") && !line.starts_with("connection: ")).collect();
        assert_eq!(headers, ["user-agent: mirrorbeat"], "{request}");
    }
    server.asked();

    // 已經是最新的就只看檢查碼，重新開啟程式之後也一樣。
    let modified = fs::metadata(&program).unwrap().modified().unwrap();
    let toolbox = folder.toolbox(&server);
    assert_eq!(toolbox.installed(Tool::YtDlp).as_ref(), Some(&first));
    let (result, steps) = install(&toolbox, Tool::YtDlp);
    assert_eq!((result.unwrap(), steps), (first.clone(), vec![Step::Checking]));
    assert_eq!(server.asked(), ["/yt-dlp.zip.sums"]);
    assert_eq!(fs::metadata(&program).unwrap().modified().unwrap(), modified);

    // 檔案壞了就算檢查碼沒變，也要重新安裝。
    fs::write(&program, b"broken").unwrap();
    assert_eq!(install(&toolbox, Tool::YtDlp).0.unwrap(), first);
    assert_eq!((answer(&program).as_str(), server.asked().len()), ("2026.01.02", 2));

    // 有新版就換掉，舊版的檔案不留著。
    server.publish("/yt-dlp.zip", release("2026.03.04"));
    let second = install(&toolbox, Tool::YtDlp).0.unwrap();
    assert!(second != first && second.version == "2026.03.04" && answer(&program) == "2026.03.04");
    assert_eq!(names(&toolbox.folder().join("yt-dlp/_internal")), ["2026.03.04"]);
    assert_eq!(names(toolbox.folder()), ["yt-dlp"]);
}

#[test]
fn other_content_than_the_published_one_is_never_used() {
    let folder = Folder::new("checksum");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("1.0"));
    install(&toolbox, Tool::YtDlp).0.unwrap();
    server.publish("/yt-dlp.zip", release("2.0"));
    let (old, new) = (Reply::File(release("1.0")), Reply::File(release("2.0")));
    server.set("/yt-dlp.zip", [Reply::File(release("6.6.6"))]);
    server.asked();
    let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
    assert!(error.contains("檢查碼"), "{error}");
    assert_eq!(server.asked(), ["/yt-dlp.zip.sums", "/yt-dlp.zip", "/yt-dlp.zip.sums", "/yt-dlp.zip"]);
    assert_eq!(names(toolbox.folder()), ["yt-dlp"]);
    assert_eq!(answer(&toolbox.program(Tool::YtDlp).unwrap()), "1.0", "原本的要能繼續用");

    // 看完檢查碼之後剛好發行新版，再拿一次就相符了。
    server.set("/yt-dlp.zip", [old, new]);
    assert_eq!(install(&toolbox, Tool::YtDlp).0.unwrap().version, "2.0");

    // 寫在程式裡的檢查碼不會變，不必再試。
    let fixed = Source {
        archive: server.url("/yt-dlp.zip"),
        checksum: Checksum::Fixed(checksum(&release("1.0"))),
    };
    let strict = Toolbox::with_sources(folder.0.join("固定"), [fixed.clone(), fixed.clone(), fixed]);
    server.asked();
    assert!(install(&strict, Tool::YtDlp).0.unwrap_err().contains("檢查碼"));
    assert_eq!(server.asked(), ["/yt-dlp.zip"]);
    assert!(strict.program(Tool::YtDlp).is_none() && names(strict.folder()).is_empty());

    // 找不到這個檔案的檢查碼，就連下載都不必。
    server.set("/yt-dlp.zip.sums", [Reply::File(b"<html>Not Found</html>".to_vec())]);
    assert!(install(&toolbox, Tool::YtDlp).0.unwrap_err().contains("檢查碼"));
    assert_eq!(server.asked(), ["/yt-dlp.zip.sums"]);
}

#[test]
fn broken_connections_are_tried_once_more_and_explained() {
    let folder = Folder::new("network");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    let whole = release("1.0");
    server.publish("/yt-dlp.zip", whole.clone());
    let broken = Reply::Broken(whole.clone(), whole.len() / 2);
    server.set("/yt-dlp.zip", [broken.clone()]);
    let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
    assert!(error.contains("斷線"), "{error}");
    assert!(toolbox.program(Tool::YtDlp).is_none() && names(toolbox.folder()).is_empty());

    server.set("/yt-dlp.zip", [Reply::Status(404)]);
    let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
    assert!(error.contains("HTTP 404"), "{error}");
    server.set("/yt-dlp.zip", [broken, Reply::File(whole.clone())]);
    assert_eq!(install(&toolbox, Tool::YtDlp).0.unwrap().version, "1.0");
    fs::remove_dir_all(toolbox.folder().join("yt-dlp")).unwrap();

    // 官方的下載位置會轉到別的網址。
    server.set("/moved.zip", [Reply::File(whole)]);
    server.set("/yt-dlp.zip", [Reply::Status(503), Reply::Redirect("/moved.zip")]);
    assert_eq!(install(&toolbox, Tool::YtDlp).0.unwrap().version, "1.0");

    drop(server);
    let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
    assert!(error.contains("網路"), "{error}");
    assert_eq!(answer(&toolbox.program(Tool::YtDlp).unwrap()), "1.0");
}

#[test]
fn a_stalled_download_is_cancelled_at_once() {
    let folder = Folder::new("cancel");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    let whole = release("1.0");
    server.publish("/yt-dlp.zip", whole.clone());
    server.set("/yt-dlp.zip", [Reply::Stuck(whole.clone(), 100_000)]);
    let cancel = AtomicBool::new(false);
    let pressed = RefCell::new(None);
    let result = thread::scope(|scope| {
        toolbox.install(Tool::YtDlp, &cancel, &|step| {
            if matches!(step, Step::Downloading(..)) && pressed.borrow().is_none() {
                assert_eq!(names(toolbox.folder()).len(), 2, "鎖與下載中的資料夾");
                *pressed.borrow_mut() = Some(Instant::now());
                let cancel = &cancel;
                scope.spawn(move || {
                    thread::sleep(Duration::from_millis(300)); // 之後都不會再有資料。
                    cancel.store(true, Ordering::Relaxed);
                });
            }
        })
    });
    assert_eq!(result, Err(CANCELLED.into()));
    let passed = pressed.borrow().unwrap().elapsed();
    assert!(passed < Duration::from_secs(5), "{passed:?}");
    assert!(names(toolbox.folder()).is_empty());

    // 連檢查碼都還沒拿到的時候也一樣。
    server.set("/yt-dlp.zip.sums", [Reply::Stuck(whole, 0)]);
    assert_eq!(toolbox.install(Tool::YtDlp, &cancel, &|_| {}), Err(CANCELLED.into()));
}

/// 不論測試有沒有通過都要結束的程式。
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_running_program_is_not_replaced() {
    let folder = Folder::new("running");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("1.0"));
    install(&toolbox, Tool::YtDlp).0.unwrap();
    let program = toolbox.program(Tool::YtDlp).unwrap();
    let running = Killed(Command::new(&program).arg("linger").stdout(Stdio::null()).spawn().unwrap());

    server.publish("/yt-dlp.zip", release("2.0"));
    server.asked();
    let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
    assert!(error.contains("正在使用中"), "{error}");
    assert_eq!(server.asked(), ["/yt-dlp.zip.sums"], "不能換掉就不必下載");
    assert_eq!((answer(&program).as_str(), names(toolbox.folder())), ("1.0", vec!["yt-dlp".to_owned()]));
    drop(running);
    assert_eq!(install(&toolbox, Tool::YtDlp).0.unwrap().version, "2.0");
}

#[test]
fn only_a_program_that_runs_replaces_the_old_one() {
    let folder = Folder::new("unusable");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("1.0"));
    install(&toolbox, Tool::YtDlp).0.unwrap();

    let program = fs::read(compiled()).unwrap();
    let evil = folder.0.join("evil.txt");
    for (archive, reason) in [
        (zip(&[("yt-dlp.exe", &program)]), "沒辦法執行"),
        (zip(&[("README.txt", b"prints 2.0")]), "沒辦法執行"),
        (zip(&[("yt-dlp.exe", &program), ("README.txt", b"prints 2.0"), ("../../evil.txt", b"")]), "檔名"),
        (b"not a zip".to_vec(), "損壞"),
    ] {
        server.publish("/yt-dlp.zip", archive);
        let error = install(&toolbox, Tool::YtDlp).0.unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert_eq!(answer(&toolbox.program(Tool::YtDlp).unwrap()), "1.0");
        assert!(names(toolbox.folder()) == ["yt-dlp"] && !evil.exists());
    }
}

#[test]
fn leftovers_are_removed_but_nothing_else() {
    let folder = Folder::new("leftovers");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("1.0"));
    install(&toolbox, Tool::YtDlp).0.unwrap();
    let place = |name: String| {
        let path = toolbox.folder().join(name);
        fs::create_dir_all(path.join("files")).unwrap();
        fs::write(path.join("files/data.bin"), b"data").unwrap();
        path
    };
    let ours = [format!("mirrorbeat-new-yt-dlp-{CODE}"), format!("mirrorbeat-new-deno-{CODE}"), format!("mirrorbeat-old-yt-dlp-{CODE}")];
    let ours = ours.map(place);
    let others = [
        "我的工具".to_owned(),
        "mirrorbeat-new-yt-dlp-notes".into(),
        format!("mirrorbeat-new-curl-{CODE}"),
        format!("mirrorbeat-new-yt-dlp-{CODE}0"),
    ];
    let others = others.map(place);
    // 名稱相同但是是檔案，或是指到別處的捷徑。
    let file = toolbox.folder().join(format!("mirrorbeat-new-ffmpeg-{CODE}"));
    fs::write(&file, b"data").unwrap();
    let link = toolbox.folder().join(format!("mirrorbeat-old-ffmpeg-{CODE}"));
    let shell = Path::new(&env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
    let linked = Command::new(shell).args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&others[0]).output().unwrap();
    assert!(linked.status.success(), "{linked:?}");
    toolbox.clean();
    assert!(ours.iter().all(|path| !path.exists()));
    assert!(others.iter().all(|path| path.join("files/data.bin").is_file()) && file.is_file() && link.exists());
    fs::remove_dir(&link).unwrap();

    // 正好在換上新版的那一刻中斷：舊的還在旁邊，要放回去。
    let program = toolbox.program(Tool::YtDlp).unwrap();
    fs::rename(toolbox.folder().join("yt-dlp"), &ours[2]).unwrap();
    assert!(toolbox.program(Tool::YtDlp).is_none());
    toolbox.clean();
    assert!(answer(&program) == "1.0" && !ours[2].exists());

    // 不是我們放的東西就不覆蓋。
    let mine = toolbox.folder().join("deno/我的檔案.txt");
    fs::create_dir(mine.parent().unwrap()).unwrap();
    fs::write(&mine, b"keep").unwrap();
    let deno = zip(&[("deno.exe", &fs::read(compiled()).unwrap()), ("README.txt", b"prints deno 2.9.10 (stable)")]);
    server.publish("/deno.zip", deno);
    let error = install(&toolbox, Tool::Deno).0.unwrap_err();
    assert!(error.contains("請先移走") && fs::read(&mine).unwrap() == b"keep", "{error}");
    fs::remove_file(&mine).unwrap();
    assert_eq!(install(&toolbox, Tool::Deno).0.unwrap().version, "2.9.10");
}

#[test]
fn two_windows_share_one_download() {
    let folder = Folder::new("together");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    server.publish("/yt-dlp.zip", release("1.0"));
    let results: Vec<_> = thread::scope(|scope| {
        let windows: Vec<_> = (0..4).map(|_| scope.spawn(|| install(&toolbox, Tool::YtDlp))).collect();
        windows.into_iter().map(|window| window.join().unwrap()).collect()
    });
    assert!(results.iter().all(|(result, _)| result.as_ref().unwrap().version == "1.0"));
    assert!(results.iter().any(|(_, steps)| steps.contains(&Step::Waiting)));
    assert_eq!(server.asked().iter().filter(|path| *path == "/yt-dlp.zip").count(), 1);
    assert_eq!(names(toolbox.folder()), ["yt-dlp"]);
}

#[test]
fn ffmpeg_is_taken_out_of_its_folder() {
    let folder = Folder::new("ffmpeg");
    let server = Server::start();
    let toolbox = folder.toolbox(&server);
    let program = fs::read(compiled()).unwrap();
    server.publish("/ffmpeg.zip", zip(&[
        ("ffmpeg-9.1/bin/ffmpeg.exe", &program),
        ("ffmpeg-9.1/bin/ffplay.exe", &program),
        ("ffmpeg-9.1/bin/avcodec-63.dll", b"library"),
        ("ffmpeg-9.1/doc/manual.html", b"manual"),
        ("ffmpeg-9.1/LICENSE", b"GPL"),
        ("ffmpeg-9.1/README.txt", b"prints ffmpeg version 9.1-full_build-www.gyan.dev Copyright (c) 2000-2026"),
    ]));
    let installed = install(&toolbox, Tool::Ffmpeg).0.unwrap();
    assert_eq!(installed.version, "9.1");
    let inside = names(&toolbox.folder().join("ffmpeg"));
    assert_eq!(inside, ["LICENSE", "README.txt", "avcodec-63.dll", "ffmpeg.exe", "mirrorbeat.json"]);
}

#[test]
fn relative_folders_are_refused() {
    let server = Server::start();
    let sources = [(); 3].map(|()| server.source("/yt-dlp.zip"));
    let toolbox = Toolbox::with_sources("工具".into(), sources);
    assert!(install(&toolbox, Tool::YtDlp).0.unwrap_err().contains("絕對路徑"));
    assert!(toolbox.program(Tool::YtDlp).is_none() && server.asked().is_empty() && !Path::new("工具").exists());
}
