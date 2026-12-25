//! 假的 yt-dlp：照著旁邊的腳本輸出訊息與檔案，不會連上網路。
//!
//! 也用來冒充 FFmpeg 與 Deno：旁邊的 README.txt 可以寫「prints 問版本時的回答」，
//! 以及「forward 真正要執行的程式」。沒寫 prints 就像壞掉的程式，一執行就失敗。
//!
//! 腳本是 plan-<模擬的瀏覽器>.txt，沒有的話用 plan.txt。每行一個動作：
//! info <JSON>、progress <已下載> <總量>、copy <旁邊的檔案>、print <文字>、error <文字>、
//! child（再啟動一個程式）、wait（一直不結束）、exit <代碼>。

use std::{env, fs, io::Write, path::Path, process::Command, thread, time::Duration};

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments == ["linger"] {
        thread::sleep(Duration::from_secs(60));
        return;
    }
    let program = env::current_exe().unwrap();
    let folder = program.parent().unwrap();
    let about = fs::read_to_string(folder.join("README.txt")).unwrap_or_default();
    let about = |name: &str| about.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
    if arguments.iter().any(|argument| argument.trim_start_matches('-') == "version") {
        match about("prints") {
            Some(answer) => println!("{answer}"),
            None => std::process::exit(1),
        }
        return;
    }
    if let Some(program) = about("forward") {
        let status = Command::new(program).args(&arguments).status().unwrap();
        std::process::exit(status.code().unwrap_or(1));
    }
    let value = |name: &str| {
        let place = arguments.iter().position(|argument| argument == name)?;
        arguments.get(place + 1).map(String::as_str)
    };

    let mut calls = fs::OpenOptions::new().create(true).append(true).open(folder.join("calls.txt")).unwrap();
    let mut call = arguments.clone();
    for name in ["YTDLP_NO_PLUGINS", "TEMP", "TMP", "DENO_DIR"] {
        call.push(format!("{name}={}", env::var(name).unwrap_or_default()));
    }
    call.push(format!("folder={}", env::current_dir().unwrap().display()));
    writeln!(calls, "{}", call.join("\n") + "\n").unwrap();

    let plan = format!("plan-{}.txt", value("--impersonate").unwrap_or_default());
    let plan = fs::read_to_string(folder.join(plan)).or_else(|_| fs::read_to_string(folder.join("plan.txt"))).unwrap();
    for line in plan.lines() {
        let (action, rest) = line.split_once(' ').unwrap_or((line, ""));
        match action {
            "info" => {
                let template = value("--print").unwrap();
                let (start, _) = template.split_once("%(").unwrap();
                println!("{}{rest}", start.split_once(':').unwrap().1);
            }
            "progress" => {
                let (done, total) = rest.split_once(' ').unwrap();
                let template = value("--progress-template").unwrap().strip_prefix("download:").unwrap();
                let text = template.replace("%(progress.downloaded_bytes)s", done);
                println!("{}", text.replace("%(progress.total_bytes,progress.total_bytes_estimate)s", total));
            }
            "copy" => {
                let extension = Path::new(rest).extension().unwrap().to_str().unwrap();
                let output = value("--output").unwrap().replace("%(ext)s", extension);
                fs::copy(folder.join(rest), output).unwrap();
            }
            "print" => println!("{rest}"),
            "error" => eprintln!("{rest}"),
            // 真的 yt-dlp 會再啟動 Deno 與 FFmpeg。
            "child" => drop(Command::new(&program).arg("linger").spawn().unwrap()),
            "wait" => thread::sleep(Duration::from_secs(60)),
            "exit" => std::process::exit(rest.parse().unwrap()),
            _ => panic!("看不懂的動作：{line}"),
        }
    }
}
