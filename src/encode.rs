use crate::{audio::fade_lengths, encoders::Encoder, ffmpeg};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::{Child, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::Duration,
};

static NEXT_EXPORT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl VideoFormat {
    fn frame_bytes(&self) -> Result<u64, String> {
        if self.width == 0
            || self.height == 0
            || !self.width.is_multiple_of(2)
            || !self.height.is_multiple_of(2)
            || self.fps == 0
        {
            return Err("寬高必須為正偶數，影格率必須為正數".into());
        }
        (u64::from(self.width) * u64::from(self.height))
            .checked_mul(3)
            .ok_or_else(|| "畫格尺寸過大".into())
    }
}

#[derive(Clone, Copy)]
pub struct Quality {
    pub encoder: Encoder,
    pub crf: u32,
    pub fast: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            encoder: Encoder::X264,
            crf: 18,
            fast: false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Soundtrack<'a> {
    pub path: &'a Path,
    /// 影片的影格總數；音樂以它為準裁切或補靜音。
    pub frames: u64,
    /// 淡入與淡出的秒數。
    pub fade: (f64, f64),
}

pub fn encode_raw(program: &Path, input: &Path, output: &Path, format: &VideoFormat) -> Result<(), String> {
    let frame_bytes = format.frame_bytes()?;
    ffmpeg::check(program)?;
    let file = File::open(input).map_err(|error| format!("無法開啟原始畫格：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() % frame_bytes != 0 {
        return Err("原始畫格檔必須包含完整的 BGR24 畫格".into());
    }
    publish(output, false, |staged| {
        let child = start(program, file.into(), staged, format, Quality::default(), None)?;
        finish(child, &AtomicBool::new(false), None::<fn(&mut dyn Write) -> Result<(), String>>)
    })
}

/// 由 feed 逐格寫入 BGR24，編碼成功才交付到 output；失敗或取消不會留下檔案，也不會動到舊檔。
#[allow(clippy::too_many_arguments)]
pub fn encode_frames(
    program: &Path,
    output: &Path,
    overwrite: bool,
    format: &VideoFormat,
    quality: Quality,
    audio: Option<Soundtrack>,
    cancel: &AtomicBool,
    feed: impl FnOnce(&mut dyn Write) -> Result<(), String> + Send,
) -> Result<(), String> {
    format.frame_bytes()?;
    ffmpeg::check(program)?;
    if audio.is_some_and(|audio| audio.frames == 0) {
        return Err("有音訊的影片至少需要一格".into());
    }
    publish(output, overwrite, |staged| {
        let child = start(program, Stdio::piped(), staged, format, quality, audio)?;
        finish(child, cancel, Some(feed))
    })
}

fn publish(output: &Path, overwrite: bool, encode: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let output = std::path::absolute(output).map_err(|error| error.to_string())?;
    if !overwrite && output.symlink_metadata().is_ok() {
        return Err("輸出檔已存在".into());
    }
    let parent = output.parent().ok_or("缺少輸出資料夾")?;
    let directory = loop {
        let index = NEXT_EXPORT.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".mirrorbeat-export-{}-{index}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("無法建立暫存輸出資料夾：{error}")),
        }
    };
    let staged = directory.join("video.mp4");
    let result = encode(&staged).and_then(|()| deliver(&staged, &output, overwrite));
    // 剛被結束的 FFmpeg 可能還佔著檔案一會兒。
    for _ in 0..20 {
        if fs::remove_dir_all(&directory).is_ok() || !directory.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    result
}

fn deliver(staged: &Path, output: &Path, overwrite: bool) -> Result<(), String> {
    if overwrite {
        return fs::rename(staged, output).map_err(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                let name = output.file_name().unwrap_or_default().to_string_lossy();
                format!("無法覆蓋 {name}，可能正在被播放器開啟。關掉它或換個檔名再試一次。")
            } else {
                format!("無法交付輸出影片：{error}")
            }
        });
    }
    match fs::hard_link(staged, output) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err("輸出檔已存在".into()),
        // exFAT 等檔案系統沒有硬連結，改以「只建立新檔」的方式複製。
        Err(_) => {
            let mut source = File::open(staged).map_err(|error| error.to_string())?;
            let mut target =
                File::create_new(output).map_err(|error| format!("無法交付輸出影片：{error}"))?;
            io::copy(&mut source, &mut target).map(|_| ()).map_err(|error| {
                drop(target);
                let _ = fs::remove_file(output);
                format!("無法交付輸出影片：{error}")
            })
        }
    }
}

fn start(
    program: &Path,
    input: Stdio,
    output: &Path,
    format: &VideoFormat,
    quality: Quality,
    audio: Option<Soundtrack>,
) -> Result<Child, String> {
    let mut file_url = OsString::from("file:");
    file_url.push(output);
    let mut command = ffmpeg::command(program);
    // 讓 FFmpeg 只從 stdin 解析原始畫格。
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-xerror"])
        .args(quality.encoder.device())
        .args(["-f", "rawvideo", "-pixel_format", "bgr24", "-video_size"])
        .arg(format!("{}x{}", format.width, format.height))
        .arg("-framerate")
        .arg(format.fps.to_string())
        .args(["-protocol_whitelist", "pipe", "-i", "pipe:0"]);
    if let Some(audio) = audio {
        let seconds = audio.frames as f64 / f64::from(format.fps);
        let (fade_in, fade_out) = fade_lengths(audio.fade, seconds);
        let mut filter = format!("apad,atrim=duration={seconds:.9}");
        if fade_in > 0.0 {
            filter += &format!(",afade=t=in:st=0:d={fade_in:.3}");
        }
        if fade_out > 0.0 {
            filter += &format!(",afade=t=out:st={:.3}:d={fade_out:.3}", seconds - fade_out);
        }
        command
            .args(ffmpeg::media_input(audio.path)?)
            .args(["-map", "0:v:0", "-map", "1:a:0"])
            // 指定 twoloop：FFmpeg 9.1 的新預設（nmr）遇到某些單聲道內容會無限迴圈。
            .args(["-c:a", "aac", "-aac_coder", "twoloop", "-b:a", "192k", "-af", &filter]);
    } else {
        command.arg("-an");
    }
    command
        .args(["-vf", &quality.encoder.filter()])
        .args(quality.encoder.arguments(quality.crf, format.fps, quality.fast))
        .args(["-color_range", "tv", "-colorspace", "bt709"])
        .args(["-color_primaries", "bt709", "-color_trc", "bt709", "-f", "mp4"])
        .arg(file_url)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("無法啟動 FFmpeg：{error}"))
}

/// 記得寫入失敗是不是 FFmpeg 自己先結束，原因要看它的訊息。
struct Pipe<T> {
    inner: T,
    broken: bool,
}

impl<T: Write> Write for Pipe<T> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.inner.write(data).inspect_err(|_| self.broken = true)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush().inspect_err(|_| self.broken = true)
    }
}

fn finish(
    mut child: Child,
    cancel: &AtomicBool,
    feed: Option<impl FnOnce(&mut dyn Write) -> Result<(), String> + Send>,
) -> Result<(), String> {
    let mut stderr = child.stderr.take().expect("FFmpeg stderr 已設為 pipe");
    let stdin = child.stdin.take();
    thread::scope(|scope| {
        let message = scope.spawn(move || {
            let mut data = Vec::new();
            let _ = stderr.read_to_end(&mut data);
            data
        });
        let feeder = feed.zip(stdin).map(|(feed, stdin)| {
            scope.spawn(move || {
                let mut pipe = Pipe {
                    inner: stdin,
                    broken: false,
                };
                let result = feed(&mut pipe);
                (result, pipe.broken)
            })
        });
        let mut cancelled = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(error) => {
                    ffmpeg::kill(&mut child);
                    break Err(format!("無法取得 FFmpeg 結果：{error}"));
                }
            }
            if !cancelled && cancel.load(Ordering::Relaxed) {
                cancelled = true;
                ffmpeg::kill(&mut child);
            }
            thread::sleep(Duration::from_millis(5));
        };
        let message = message.join().expect("讀取執行緒不會中斷");
        let fed = feeder.map(|feeder| feeder.join().unwrap_or_else(|_| (Err("產生畫格時中斷".into()), false)));
        if cancelled || cancel.load(Ordering::Relaxed) {
            return Err(crate::CANCELLED.into());
        }
        if let Some((Err(error), false)) = fed {
            return Err(error);
        }
        let status = status?;
        if !status.success() {
            return Err(format!("FFmpeg 編碼失敗（{status}）：{}", ffmpeg::tail(&message)));
        }
        fed.map_or(Ok(()), |(result, _)| result)
    })
}
