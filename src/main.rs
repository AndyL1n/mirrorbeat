use mirrorbeat::alignment::{placement, render, Circle, Fill, Size};
use mirrorbeat::audio::{analyse, decode, extract, Analysis};
use mirrorbeat::encode::{encode_raw, Quality, VideoFormat};
use mirrorbeat::encoders::{self, Encoder};
use mirrorbeat::export::{self, Clip, Event, Job};
use mirrorbeat::files;
use mirrorbeat::fx::Effects;
use mirrorbeat::housekeeping::{self, AutoSave, Backup, Places, Session};
use mirrorbeat::job::Part;
use mirrorbeat::library::Library;
use mirrorbeat::overlay::Texts;
use mirrorbeat::detect;
use mirrorbeat::photo::{capture_time, open_photo, Photo};
use mirrorbeat::planner::{align_to_beats, uniform, Plan, Schedule};
use mirrorbeat::project::{self, Opened, Saving, Sound};
use mirrorbeat::tools::{Step, Tool, Toolbox};
use rayon::prelude::*;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    env,
    fs::File,
    io,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    str::FromStr,
    sync::{atomic::AtomicBool, Mutex},
};

const HELP: &str = "\
MirrorBeat 命令列工具

用法
  mirrorbeat plan beats <音樂秒數> <照片張數> <拍點逗號清單> [--offset 拍數] [--fit] [共用選項]
  mirrorbeat plan uniform <音樂秒數> <照片張數> [--bpm BPM] [--step 秒數] [--offset 秒數] [共用選項]
  mirrorbeat encode-raw <FFmpeg 絕對路徑> <BGR24 畫格檔> <輸出 MP4> <寬> <高> <fps>
  mirrorbeat align-raw <BGR24 畫格檔> <來源寬x高> <畫布寬x高> <圓心 X> <圓心 Y> <半徑> <blur|black|edge>
  mirrorbeat align-photo <照片> <畫布寬x高> <圓心 X> <圓心 Y> <半徑> <blur|black|edge>
  mirrorbeat photo-info <照片>
  mirrorbeat detect <照片>...
  mirrorbeat detect-near <照片> <X> <Y> [預期半徑]
  mirrorbeat render-stills [--audio WAV] [--bpm BPM] <FFmpeg 絕對路徑> <輸出 MP4> <畫布寬x高> <fps> <每張秒數|beats> <照片 X Y 半徑>...
  mirrorbeat analyse-wave [--bpm BPM] <FFmpeg 絕對路徑> <WAV>
  mirrorbeat project-info <專案檔>
  mirrorbeat project-copy <專案檔> <新專案檔>
  mirrorbeat render-project [--fast] [--encoder 名稱|auto] <FFmpeg 絕對路徑> <專案檔> <輸出 MP4>
  mirrorbeat project-frames <專案檔>
  mirrorbeat leftovers [--clean] <暫存資料夾> <備份資料夾>
  mirrorbeat backups <備份資料夾>
  mirrorbeat restore-backup <暫存資料夾> <備份資料夾> <新專案檔>
  mirrorbeat hold-session <暫存資料夾> [<專案檔> <備份資料夾>]
  mirrorbeat library-info <素材庫資料夾>
  mirrorbeat library-add [--title 曲名] [--youtube 影片代號] <FFmpeg 絕對路徑> <素材庫資料夾> <音樂檔>
  mirrorbeat library-clip [--name 名稱] [--replace 片段代號] <FFmpeg 絕對路徑> <素材庫資料夾> <歌曲代號> <起點秒數> <終點秒數>
  mirrorbeat install-tools [--folder 資料夾] <ffmpeg|yt-dlp|deno>...

共用選項
  --beats-per-image 拍數   每張預設拍數（預設 2）
  --holds 拍數逗號清單     各張停留拍數（0 表示使用預設拍數）
  --fill-audio            將最後一張延長到音樂結尾

拍點分析
  --bpm BPM                追蹤拍點時參考的速度，用來修正自動估成半速或倍速的歌

輸出專案
  --fast                   換用較快的編碼設定
  --encoder 名稱           x264（預設）、nvenc、amf、qsv、videotoolbox 或 vulkan；auto 會試出這台電腦能用的顯示卡。
                           顯示卡編碼失敗時自動改用 x264。

plan 每行輸出一段，起訖秒數以 Tab 分隔。align-raw 與 align-photo 直接寫出一格 BGR24。
project-info 以 JSON 輸出檢查過的專案內容。project-copy 連同照片與音樂另存一份完整的專案。
render-project 不會覆寫既有的影片，完成後輸出實際使用的編碼器與影格數。project-frames 不編碼，依序寫出每一格 BGR24。
leftovers 每行輸出一份當機後殘留的暫存，位元組數與路徑以 Tab 分隔；加上 --clean 就清掉並輸出份數與位元組數。
backups 由新到舊輸出當機前的自動備份：時間、備份與原本的專案檔。restore-backup 把最新的一份還原成新的專案。
hold-session 佔用一個工作資料夾直到標準輸入結束，用來測試當機後的清理與還原。
library-info 以 JSON 輸出音樂素材庫的內容。library-add 存入整首音樂並輸出歌曲代號；同一首只留一份。
library-clip 從素材庫的歌曲剪一段、分析拍點後存起來，並輸出片段代號。
install-tools 從官方的發行頁下載，核對檢查碼後安裝；已經是最新的就不下載。每行輸出名稱、版本、位元組數與執行檔，
以 Tab 分隔。沒有指定資料夾時，放在桌面版使用的位置。
提示與錯誤寫入標準錯誤。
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

fn size(value: &str) -> Result<Size, String> {
    let (width, height) = value.split_once('x').ok_or("畫面尺寸須使用寬x高格式")?;
    Ok(Size {
        width: parse(Some(width), "寬")?,
        height: parse(Some(height), "高")?,
    })
}

fn align(photo: Photo, args: &[String], mut output: impl Write) -> Result<(), String> {
    let [canvas, x, y, radius, fill] = args else {
        return Err("對齊需要畫布尺寸、主體圓心與半徑、填滿模式".into());
    };
    let canvas = size(canvas)?;
    let subject = Circle {
        x: parse(Some(x), "圓心 X")?,
        y: parse(Some(y), "圓心 Y")?,
        radius: parse(Some(radius), "半徑")?,
    };
    let fill = match fill.as_str() {
        "blur" => Fill::Blur,
        "black" => Fill::Black,
        "edge" => Fill::Edge,
        _ => return Err("填滿模式須為 blur、black 或 edge".into()),
    };
    let geometry = placement(photo.size, canvas, subject, None)?;
    let frame = render(&photo.bgr, photo.size, canvas, &geometry, fill)?;
    output.write_all(&frame).map_err(|error| error.to_string())
}

fn read_raw(input: &str, source: Size) -> Result<Photo, String> {
    let expected = (u64::from(source.width) * u64::from(source.height))
        .checked_mul(3)
        .ok_or("來源畫格尺寸過大")?;
    let file = File::open(input).map_err(|error| format!("無法開啟原始畫格：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() != expected {
        return Err("來源必須恰好包含一格 BGR24 畫格".into());
    }
    let mut data = Vec::new();
    file.take(expected)
        .read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    Ok(Photo {
        size: source,
        bgr: data,
    })
}

fn render_stills(args: &[String]) -> Result<(), String> {
    let mut args = args;
    let mut audio = None;
    let mut bpm = None;
    while let [option, value, rest @ ..] = args {
        match option.as_str() {
            "--audio" => audio = Some(Path::new(value)),
            "--bpm" => bpm = Some(parse(Some(value), option)?),
            _ => break,
        }
        args = rest;
    }
    let [ffmpeg, output, canvas, fps, seconds, photos @ ..] = args else {
        return Err("render-stills 需要 FFmpeg、輸出、畫布尺寸、影格率、每張秒數與照片".into());
    };
    if photos.is_empty() || !photos.len().is_multiple_of(4) {
        return Err("每張照片需要路徑、圓心 X、圓心 Y 與半徑".into());
    }
    let canvas = size(canvas)?;
    let fps = parse(Some(fps), "影格率")?;
    let clips = photos
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[path, x, y, radius]| {
            Ok(Clip {
                path: path.into(),
                subject: Some(Circle {
                    x: parse(Some(x), "圓心 X")?,
                    y: parse(Some(y), "圓心 Y")?,
                    radius: parse(Some(radius), "半徑")?,
                }),
                date: String::new(),
                footage: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if bpm.is_some() && seconds != "beats" {
        return Err("--bpm 只適用於拍點模式".into());
    }
    let plan = if seconds == "beats" {
        let audio = audio.ok_or("拍點模式需要 --audio WAV")?;
        let analysis = analyse_wave(Path::new(ffmpeg), audio, bpm)?;
        let schedule = Schedule {
            duration: analysis.duration,
            photos: clips.len(),
            beats_per_photo: 1,
            holds: &[],
            fill_audio: true,
        };
        align_to_beats(&schedule, &analysis.beats, 0, true)?
    } else {
        let seconds: f64 = parse(Some(seconds), "每張秒數")?;
        if !seconds.is_finite() || seconds < 0.05 {
            return Err("每張秒數須為有限數值，且至少為 0.05 秒".into());
        }
        let schedule = Schedule {
            duration: clips.len() as f64 * seconds,
            photos: clips.len(),
            beats_per_photo: 1,
            holds: &[],
            fill_audio: false,
        };
        uniform(&schedule, None, Some(seconds), 0.0)?
    };
    if let Some(notice) = &plan.notice {
        eprintln!("{notice}");
    }
    let total = plan.spans.last().map_or(0.0, |span| span.end);
    let sound = audio.map(|path| Part {
        path: path.into(),
        from: 0.0,
        at: 0.0,
        length: total,
        volume: 1.0,
        fade: (0.0, 0.0),
        music: true,
    });
    let job = Job {
        clips,
        spans: plan.spans,
        layers: Vec::new(),
        canvas,
        target: None,
        fill: Fill::Edge,
        fps,
        quality: Quality::default(),
        parts: sound.into_iter().collect(),
        fade: (0.0, 0.0),
        effects: Effects::default(),
        beats: Vec::new(),
        texts: Texts::default(),
        notice: plan.notice,
    };
    export::run(Path::new(ffmpeg), Path::new(output), false, &job, &AtomicBool::new(false), &|_| {})
}

fn describe(found: detect::Found) -> String {
    let detect::Found {
        circle,
        method,
        confidence,
    } = found;
    format!("{}\t{}\t{}\t{confidence}\t{}", circle.x, circle.y, circle.radius, method.name())
}

fn analyse_wave(ffmpeg: &Path, input: &Path, bpm: Option<f64>) -> Result<Analysis, String> {
    Ok(analyse(&decode(ffmpeg, input, &AtomicBool::new(false))?, bpm)?)
}

/// 連同素材存成新的專案，回傳有沒有找不到的素材。
fn save_copy(opened: Opened, target: &Path, mut output: impl Write) -> Result<bool, String> {
    if target.exists() {
        return Err("新專案檔已經存在".into());
    }
    let saving = Saving {
        copy: &|_| true,
        keep: &HashSet::new(),
        known: &HashMap::new(),
        cancel: &AtomicBool::new(false),
        report: &|done, total, name| eprintln!("{} / {total}　{name}", done + 1),
    };
    let saved = project::save(&opened.project, target, &saving)?;
    for name in opened.missing.iter().chain(&saved.missing) {
        eprintln!("找不到素材：{name}");
    }
    writeln!(output, "{}\t{}", saved.copies.len(), saved.copied).map_err(|error| error.to_string())?;
    Ok(opened.missing.is_empty() && saved.missing.is_empty())
}

fn leftovers(args: &[String], mut output: impl Write) -> Result<(), String> {
    let (clean, args) = match args {
        [option, rest @ ..] if option == "--clean" => (true, rest),
        _ => (false, args),
    };
    let [temporary, backups] = args else {
        return Err("leftovers 需要暫存資料夾與備份資料夾".into());
    };
    let places = Places {
        temporary: files::full_path(Path::new(temporary)),
        backups: Some(backups.into()),
        session: PathBuf::new(),
    };
    let found = places.leftovers();
    let mut write = |line: String| writeln!(output, "{line}").map_err(|error| error.to_string());
    if clean {
        let (count, bytes) = housekeeping::clean(&found);
        return write(format!("{count}\t{bytes}"));
    }
    found.iter().try_for_each(|left| write(format!("{}\t{}", left.size, left.path.display())))
}

fn list_backups(folder: &Path, mut output: impl Write) -> Result<(), String> {
    for backup in Backup::pending(folder) {
        let time = chrono::DateTime::<chrono::Local>::from(backup.time).format("%Y-%m-%dT%H:%M:%S");
        let original = backup.project.as_ref().map_or("-".into(), |path| path.to_string_lossy());
        writeln!(output, "{time}\t{}\t{original}", backup.path().display()).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn restore_backup(args: &[String], output: impl Write) -> Result<(), String> {
    let [temporary, backups, target] = args else {
        return Err("restore-backup 需要暫存資料夾、備份資料夾與新的專案檔".into());
    };
    let temporary = files::full_path(Path::new(temporary));
    let session = Session::start(&temporary);
    let places = Places {
        temporary,
        backups: Some(backups.into()),
        session: session.folder().into(),
    };
    let backup = Backup::pending(Path::new(backups)).into_iter().next().ok_or("沒有可以還原的備份")?;
    let opened = backup.open(&places, &AtomicBool::new(false))?;
    // 有素材找不到時先留著備份：可能只是外接硬碟沒接上。
    if save_copy(opened, Path::new(target), output)? {
        backup.discard();
    }
    Ok(())
}

/// 和桌面版一樣佔用工作資料夾、寫出備份，等到標準輸入結束才正常離開。
fn hold_session(args: &[String], mut output: impl Write) -> Result<(), String> {
    let (temporary, work) = match args {
        [temporary] => (temporary, None),
        [temporary, project, backups] => (temporary, Some((project, backups))),
        _ => return Err("hold-session 需要暫存資料夾，或是再加上專案檔與備份資料夾".into()),
    };
    let session = Session::start(&files::full_path(Path::new(temporary)));
    let mut saver = None;
    if let Some((path, backups)) = work {
        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
        let mut project = project::load(&path)?.project;
        if let Some(sound) = project.sounds.first_mut() {
            let song = session.folder().join("song_1.wav");
            files::copy(&sound.path, &song, &AtomicBool::new(false))?;
            sound.path = song;
        }
        saver.insert(AutoSave::new(backups.into())).save(&project, Some(&path), session.folder())?;
    }
    writeln!(output, "{}", session.folder().display())
        .and_then(|()| output.flush())
        .and_then(|()| io::stdin().read_to_end(&mut Vec::new()))
        .map_err(|error| error.to_string())?;
    if let Some(saver) = &mut saver {
        saver.clear();
    }
    Ok(())
}

/// 命令列沒有地方補選素材，少了任何一個就停下來，不輸出缺照片的影片。
fn project_job(input: &str, fast: bool) -> Result<Job, String> {
    let opened = project::load(Path::new(input))?;
    if !opened.missing.is_empty() {
        return Err(format!("找不到這些素材：\n{}", opened.missing.join("\n")));
    }
    let setup = &opened.project.setup;
    let outdated = |sound: &Sound| setup.guides(sound) && sound.pulse.as_ref().is_some_and(|pulse| !pulse.is_current());
    if opened.project.sounds.iter().any(outdated) {
        eprintln!("專案裡的拍點是用舊的方法分析的，照原樣輸出。用視窗開啟專案會自動重新分析。");
    }
    let job = opened.project.job(fast, &|shot| capture_time(&shot.path).ok())?;
    if let Some(notice) = &job.notice {
        eprintln!("{notice}");
    }
    Ok(job)
}

fn render_project(args: &[String], mut output: impl Write) -> Result<(), String> {
    let mut args = args;
    let (mut fast, mut encoder) = (false, Some(Encoder::X264));
    while let [option, rest @ ..] = args {
        args = match (option.as_str(), rest) {
            ("--fast", rest) => {
                fast = true;
                rest
            }
            ("--encoder", [name, rest @ ..]) => {
                encoder = match name.as_str() {
                    "auto" => None,
                    name => Some(Encoder::from_name(name).ok_or_else(|| format!("沒有這種編碼器：{name}"))?),
                };
                rest
            }
            _ => break,
        };
    }
    let [ffmpeg, input, target] = args else {
        return Err("render-project 需要 FFmpeg 絕對路徑、專案檔與輸出 MP4".into());
    };
    let (ffmpeg, target) = (Path::new(ffmpeg), Path::new(target));
    if target.symlink_metadata().is_ok() {
        return Err("輸出檔已存在".into());
    }
    let mut job = project_job(input, fast)?;
    let cancel = AtomicBool::new(false);
    job.quality.encoder =
        encoder.or_else(|| encoders::detect(ffmpeg, &cancel).encoder).unwrap_or(Encoder::X264);
    let used = Mutex::new((job.quality.encoder, 0));
    export::run(ffmpeg, target, false, &job, &cancel, &|event| match event {
        Event::Progress(done, total, encoder) => {
            *used.lock().unwrap() = (encoder, done);
            if done * 10 / total != (done - 1) * 10 / total {
                eprintln!("{}%", done * 100 / total);
            }
        }
        Event::Fallback(encoder, error) => {
            eprintln!("{} 編碼失敗，改用處理器重新編碼。\n{error}", encoder.label());
        }
    })?;
    let (encoder, frames) = *used.lock().unwrap();
    writeln!(output, "{}\t{frames}", encoder.name()).map_err(|error| error.to_string())
}

/// 取出開頭的「--選項 值」，剩下的是依位置排列的參數。
fn options<'a, const COUNT: usize>(
    mut args: &'a [String],
    names: [&str; COUNT],
) -> ([Option<&'a str>; COUNT], &'a [String]) {
    let mut values = [None; COUNT];
    while let [option, value, rest @ ..] = args {
        let Some(place) = names.iter().position(|name| name == option) else {
            break;
        };
        values[place] = Some(value.as_str());
        args = rest;
    }
    (values, args)
}

fn library_add(args: &[String]) -> Result<String, String> {
    let ([title, youtube], args) = options(args, ["--title", "--youtube"]);
    let [ffmpeg, folder, input] = args else {
        return Err("library-add 需要 FFmpeg 絕對路徑、素材庫資料夾與音樂檔".into());
    };
    let library = Library::new(folder.into());
    let cancel = AtomicBool::new(false);
    let report = |text: &str| eprintln!("{text}");
    Ok(library.add(Path::new(input), Path::new(ffmpeg), title, youtube, &cancel, &report)?.id)
}

fn library_clip(args: &[String]) -> Result<String, String> {
    let ([name, replace], args) = options(args, ["--name", "--replace"]);
    let [ffmpeg, folder, id, start, end] = args else {
        return Err("library-clip 需要 FFmpeg 絕對路徑、素材庫資料夾、歌曲代號與起訖秒數".into());
    };
    let (ffmpeg, library) = (Path::new(ffmpeg), Library::new(folder.into()));
    let range = (parse(Some(start), "起點秒數")?, parse(Some(end), "終點秒數")?);
    let track = library.track(id).ok_or("素材庫裡沒有這首歌")?;
    let session = Session::start(&housekeeping::temporary()); // 中途被結束時，下次開啟桌面版會清掉剪到一半的片段。
    let wave = session.folder().join("clip.wav");
    extract(ffmpeg, &library.source(&track), range, &wave, &AtomicBool::new(false))?;
    let clip = library.save_clip(id, range, &wave, name.unwrap_or_default(), replace)?;
    match analyse_wave(ffmpeg, &wave, None) {
        Ok(analysis) => library.set_analysis(id, &clip.id, range, 0.0, &analysis)?,
        Err(error) => eprintln!("已存起來，但找不到拍點：{error}"),
    }
    Ok(clip.id)
}

fn install_tools(args: &[String], mut output: impl Write) -> Result<(), String> {
    let ([folder], names) = options(args, ["--folder"]);
    let find = |name: &String| Tool::ALL.into_iter().find(|tool| tool.name() == name);
    let tools: Option<Vec<Tool>> = names.iter().map(find).collect();
    let tools = tools.filter(|tools| !tools.is_empty()).ok_or("install-tools 需要 ffmpeg、yt-dlp 或 deno，可以一次寫好幾個")?;
    let toolbox = match folder {
        Some(folder) => Toolbox::new(std::path::absolute(folder).map_err(|error| error.to_string())?),
        None => Toolbox::of_user().ok_or("找不到使用者的資料夾，請用 --folder 指定位置")?,
    };
    for tool in tools {
        let shown = Cell::new(String::new());
        // 進度每多一成才寫一行，紀錄檔才不會太長。
        let report = |step| {
            let line = match step {
                Step::Waiting => "等待另一個視窗安裝完".into(),
                Step::Checking => "確認最新版".into(),
                Step::Downloading(done, Some(total)) => format!("下載 {} %", done * 10 / total.max(1) * 10),
                Step::Downloading(done, None) => format!("下載 {} MB", (done >> 20) / 10 * 10),
                Step::Unpacking => "檢查碼相符，解壓縮".into(),
            };
            if shown.replace(line.clone()) != line {
                eprintln!("{}：{line}", tool.label());
            }
        };
        let installed = toolbox.install(tool, &AtomicBool::new(false), &report)?;
        let program = toolbox.program(tool).ok_or("安裝好的程式不見了，可能是防毒軟體刪掉的")?;
        let (name, version, size) = (tool.name(), installed.version, installed.size);
        writeln!(output, "{name}\t{version}\t{size}\t{}", program.display()).map_err(|error| error.to_string())?;
    }
    Ok(())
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
    if command == "align-raw" {
        let [input, source, settings @ ..] = rest else {
            return Err("align-raw 需要畫格檔與來源尺寸".into());
        };
        return align(read_raw(input, size(source)?)?, settings, output);
    }
    if command == "align-photo" {
        let [input, settings @ ..] = rest else {
            return Err("align-photo 需要照片路徑".into());
        };
        return align(open_photo(Path::new(input))?, settings, output);
    }
    if command == "detect" {
        if rest.is_empty() {
            return Err("detect 需要至少一張照片".into());
        }
        let candidates = rest
            .par_iter()
            .map(|path| Ok(detect::whole_photo(&open_photo(Path::new(path))?)))
            .collect::<Result<Vec<_>, String>>()?;
        for found in detect::agree(&candidates).0 {
            let line = found.map_or_else(|| "none".to_owned(), describe);
            writeln!(output, "{line}").map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    if command == "detect-near" {
        let [input, x, y, hint @ ..] = rest else {
            return Err("detect-near 需要照片與點選的座標".into());
        };
        let hint = hint.first().map(|value| parse(Some(value), "預期半徑")).transpose()?;
        let photo = open_photo(Path::new(input))?;
        let found = detect::near(&photo, parse(Some(x), "X")?, parse(Some(y), "Y")?, hint);
        return writeln!(output, "{}", describe(found)).map_err(|error| error.to_string());
    }
    if command == "photo-info" {
        let [input] = rest else {
            return Err("photo-info 需要一張照片".into());
        };
        let size = open_photo(Path::new(input))?.size;
        let (time, source) = capture_time(Path::new(input))?;
        return writeln!(
            output,
            "{}x{}\t{}\t{}",
            size.width,
            size.height,
            time.format("%Y-%m-%dT%H:%M:%S%.6f"),
            source.label()
        )
        .map_err(|error| error.to_string());
    }
    if command == "render-stills" {
        let _session = Session::start(&housekeeping::temporary()); // 中途被結束時，下次開啟桌面版會清掉寫到一半的影片。
        return render_stills(rest);
    }
    if command == "analyse-wave" {
        let (bpm, rest) = match rest {
            [option, value, rest @ ..] if option == "--bpm" => (Some(parse(Some(value), option)?), rest),
            _ => (None, rest),
        };
        let [ffmpeg, input] = rest else {
            return Err("analyse-wave 需要 FFmpeg 絕對路徑與 WAV 檔案".into());
        };
        let analysis = analyse_wave(Path::new(ffmpeg), Path::new(input), bpm)?;
        writeln!(output, "{}\t{}", analysis.bpm, analysis.duration).map_err(|error| error.to_string())?;
        for beat in analysis.beats {
            writeln!(output, "{beat}").map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    if command == "project-info" {
        let [input] = rest else {
            return Err("project-info 需要一個專案檔".into());
        };
        let opened = project::load(Path::new(input))?;
        let mut data = opened.project.describe();
        data["missing"] = opened.missing.into();
        data["outside"] = opened.outside.into();
        return writeln!(output, "{data:#}").map_err(|error| error.to_string());
    }
    if command == "project-copy" {
        let [input, target] = rest else {
            return Err("project-copy 需要專案檔與新的專案檔".into());
        };
        return save_copy(project::load(Path::new(input))?, Path::new(target), output).map(drop);
    }
    if command == "leftovers" {
        return leftovers(rest, output);
    }
    if command == "backups" {
        let [folder] = rest else {
            return Err("backups 需要備份資料夾".into());
        };
        return list_backups(Path::new(folder), output);
    }
    if command == "restore-backup" {
        return restore_backup(rest, output);
    }
    if command == "hold-session" {
        return hold_session(rest, output);
    }
    if command == "render-project" {
        return render_project(rest, output);
    }
    if command == "project-frames" {
        let [input] = rest else {
            return Err("project-frames 需要一個專案檔".into());
        };
        let program = mirrorbeat::ffmpeg::find(); // 只有影片才用得到。
        return export::frames(program.as_deref(), &project_job(input, false)?, &AtomicBool::new(false), |frame| {
            output.write_all(frame).map_err(|error| error.to_string())
        });
    }
    if command == "library-info" {
        let [folder] = rest else {
            return Err("library-info 需要素材庫資料夾".into());
        };
        let tracks: Value = Library::new(folder.into()).tracks().iter().map(|track| track.describe()).collect();
        return writeln!(output, "{tracks:#}").map_err(|error| error.to_string());
    }
    if command == "library-add" || command == "library-clip" {
        let id = if command == "library-add" { library_add(rest)? } else { library_clip(rest)? };
        return writeln!(output, "{id}").map_err(|error| error.to_string());
    }
    if command == "install-tools" {
        return install_tools(rest, output);
    }
    if command == "encode-raw" {
        let [ffmpeg, input, output, width, height, fps] = rest else {
            return Err("encode-raw 需要 FFmpeg 路徑、畫格檔、輸出路徑、寬、高與 fps".into());
        };
        let _session = Session::start(&housekeeping::temporary());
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
        return Err("請使用 --help 查看可用指令".into());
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
