use mirrorbeat::encode::{encode_raw, VideoFormat};
use mirrorbeat::planner::{align_to_beats, uniform, Plan, Schedule};
use std::{env, io, io::Write, path::Path, process::ExitCode, str::FromStr};

const HELP: &str = "\
MirrorBeat Rust 排程工具

用法
  mirrorbeat plan beats <音樂秒數> <照片張數> <拍點逗號清單> [--offset 拍數] [--fit] [共用選項]
  mirrorbeat plan uniform <音樂秒數> <照片張數> [--bpm BPM] [--step 秒數] [--offset 秒數] [共用選項]
  mirrorbeat encode-raw <FFmpeg 絕對路徑> <BGR24 畫格檔> <輸出 MP4> <寬> <高> <fps>

共用選項
  --beats-per-image 拍數   每張預設拍數（預設 2）
  --holds 拍數逗號清單     各張停留拍數（0 表示使用預設拍數）
  --fill-audio            將最後一張延長到音樂結尾

標準輸出每行一段，起訖秒數以 Tab 分隔。提示與錯誤寫入標準錯誤。
";

enum Mode {
    Beats {
        times: Vec<f64>,
        offset: isize,
        fit: bool,
    },
    Uniform {
        bpm: Option<f64>,
        step: Option<f64>,
        offset: f64,
    },
}

fn parse<T: FromStr>(text: Option<&str>, name: &str) -> Result<T, String> {
    text.ok_or_else(|| format!("缺少 {name}"))?
        .parse()
        .map_err(|_| format!("{name} 的數值格式不正確"))
}

fn list<T: FromStr>(text: Option<&str>, name: &str) -> Result<Vec<T>, String> {
    text.ok_or_else(|| format!("缺少 {name}"))?
        .split(',')
        .map(|part| parse(Some(part.trim()), name))
        .collect()
}

fn plan(args: &[String]) -> Result<Plan, String> {
    let mut args = args.iter().map(String::as_str);
    let mode = args.next().ok_or("請指定 beats 或 uniform 模式")?;
    let duration = parse(args.next(), "音樂秒數")?;
    let photos = parse(args.next(), "照片張數")?;
    let mut mode = match mode {
        "beats" => Mode::Beats {
            times: list(args.next(), "拍點")?,
            offset: 0,
            fit: false,
        },
        "uniform" => Mode::Uniform {
            bpm: None,
            step: None,
            offset: 0.0,
        },
        _ => return Err("請指定 beats 或 uniform 模式".into()),
    };
    let mut beats_per_photo = 2;
    let mut holds = Vec::new();
    let mut fill_audio = false;
    while let Some(option) = args.next() {
        match (option, &mut mode) {
            ("--beats-per-image", _) => beats_per_photo = parse(args.next(), option)?,
            ("--holds", _) => holds = list(args.next(), option)?,
            ("--fill-audio", _) => fill_audio = true,
            ("--fit", Mode::Beats { fit, .. }) => *fit = true,
            ("--offset", Mode::Beats { offset, .. }) => *offset = parse(args.next(), option)?,
            ("--offset", Mode::Uniform { offset, .. }) => *offset = parse(args.next(), option)?,
            ("--step", Mode::Uniform { step, .. }) => *step = Some(parse(args.next(), option)?),
            ("--bpm", Mode::Uniform { bpm, .. }) => *bpm = Some(parse(args.next(), option)?),
            _ => return Err(format!("此模式不支援參數 {option}")),
        }
    }
    let schedule = Schedule {
        duration,
        photos,
        beats_per_photo,
        holds: &holds,
        fill_audio,
    };
    match mode {
        Mode::Beats { times, offset, fit } => align_to_beats(&schedule, &times, offset, fit),
        Mode::Uniform { bpm, step, offset } => uniform(&schedule, bpm, step, offset),
    }
    .map_err(str::to_owned)
}

fn run(args: &[String], mut output: impl Write) -> Result<(), String> {
    if args.is_empty()
        || matches!(args, [arg] if arg == "--help" || arg == "-h")
        || matches!(args, [cmd, arg] if cmd == "plan" && arg == "--help")
    {
        return write!(output, "{HELP}").map_err(|err| err.to_string());
    }
    if matches!(args, [arg] if arg == "--version") {
        return writeln!(output, "mirrorbeat {}", env!("CARGO_PKG_VERSION"))
            .map_err(|err| err.to_string());
    }
    let [command, rest @ ..] = args else {
        unreachable!("已處理空參數")
    };
    if command == "encode-raw" {
        let [ffmpeg, input, output, width, height, fps] = rest else {
            return Err("encode-raw 需要 FFmpeg 路徑、畫格檔、輸出路徑、寬、高與 fps".into());
        };
        return encode_raw(
            Path::new(ffmpeg),
            Path::new(input),
            Path::new(output),
            &VideoFormat {
                width: parse(Some(width), "寬")?,
                height: parse(Some(height), "高")?,
                fps: parse(Some(fps), "影格率")?,
            },
        );
    }
    if command != "plan" {
        return Err("請使用 plan、encode-raw、--help 或 --version".into());
    }
    let result = plan(rest)?;
    if let Some(notice) = result.notice {
        eprintln!("{notice}");
    }
    for span in result.spans {
        writeln!(output, "{}\t{}", span.start, span.end).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Option<Vec<String>> = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().ok())
        .collect();
    let result = args
        .ok_or_else(|| "參數須為 UTF-8".to_owned())
        .and_then(|args| {
            let mut output = io::BufWriter::new(io::stdout().lock());
            run(&args, &mut output)?;
            output.flush().map_err(|err| err.to_string())
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
