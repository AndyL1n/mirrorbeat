use std::{
    ffi::OsString,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_EXPORT: AtomicU64 = AtomicU64::new(0);

pub fn decode_wave(ffmpeg: &Path, path: &Path) -> Result<Vec<f32>, String> {
    if !ffmpeg.is_absolute() || !ffmpeg.is_file() {
        return Err("請指定 FFmpeg 執行檔的絕對路徑".into());
    }
    let mut input = OsString::from("file:");
    input.push(wave_input(path)?);
    let result = ffmpeg_command(ffmpeg)
        .args(["-v", "error", "-nostdin", "-protocol_whitelist", "file", "-f", "wav", "-i"])
        .arg(input)
        .args(["-map", "0:a:0", "-ac", "1", "-ar"])
        .arg(crate::onset::SAMPLE_RATE.to_string())
        .args(["-f", "f32le", "-c:a", "pcm_f32le", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("無法啟動 FFmpeg：{error}"))?;
    if !result.status.success() {
        return Err(format!("FFmpeg 音訊解碼失敗：{}", String::from_utf8_lossy(&result.stderr).trim()));
    }
    let (bytes, remainder) = result.stdout.as_chunks::<4>();
    if bytes.is_empty() || !remainder.is_empty() {
        return Err("音訊檔沒有完整的波形資料".into());
    }
    Ok(bytes.iter().copied().map(f32::from_le_bytes).collect())
}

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

pub fn encode_raw(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    format: &VideoFormat,
) -> Result<(), String> {
    let frame_bytes = format.frame_bytes()?;
    if !ffmpeg.is_absolute() || !ffmpeg.is_file() {
        return Err("請指定 FFmpeg 執行檔的絕對路徑".into());
    }
    let file = File::open(input).map_err(|error| format!("無法開啟原始畫格：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() % frame_bytes != 0 {
        return Err("原始畫格檔必須包含完整的 BGR24 畫格".into());
    }
    publish(output, |staged| {
        let mut child = start_encoder(ffmpeg, file.into(), staged, format, None)?;
        wait_for_encoder(&mut child)
    })
}

pub fn encode_frames(
    ffmpeg: &Path,
    output: &Path,
    format: &VideoFormat,
    audio: Option<(&Path, u64)>,
    feed: impl FnOnce(&mut dyn Write) -> Result<(), String>,
) -> Result<(), String> {
    format.frame_bytes()?;
    if !ffmpeg.is_absolute() || !ffmpeg.is_file() {
        return Err("請指定 FFmpeg 執行檔的絕對路徑".into());
    }
    let audio = audio
        .map(|(path, frames)| {
            if frames == 0 {
                return Err("有音訊的影片至少需要一格".into());
            }
            wave_input(path).map(|path| (path, frames as f64 / f64::from(format.fps)))
        })
        .transpose()?;
    publish(output, |staged| {
        let audio = audio.as_ref().map(|(path, seconds)| (path.as_path(), *seconds));
        let mut child = start_encoder(ffmpeg, Stdio::piped(), staged, format, audio)?;
        let mut pipe = child.stdin.take().expect("FFmpeg stdin 已設為 pipe");
        let result = feed(&mut pipe);
        drop(pipe);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = wait_for_encoder(&mut child);
        result.and(status)
    })
}

fn wave_input(path: &Path) -> Result<PathBuf, String> {
    use std::io::Read;

    let path = std::env::current_dir()
        .map_err(|error| error.to_string())?
        .join(path);
    if !path.is_absolute() || !path.is_file() {
        return Err("音訊須為本機 WAV 檔案".into());
    }
    let mut header = [0; 12];
    File::open(&path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|error| format!("無法讀取音訊：{error}"))?;
    if !matches!(&header[..4], b"RIFF" | b"RF64") || &header[8..] != b"WAVE" {
        return Err("音訊內容須為 WAV 格式".into());
    }
    Ok(path)
}

fn publish(output: &Path, encode: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let output = std::env::current_dir()
        .map_err(|error| error.to_string())?
        .join(output);
    if !output.is_absolute() {
        return Err("無法解析輸出檔的絕對路徑".into());
    }
    if output.symlink_metadata().is_ok() {
        return Err("輸出檔已存在".into());
    }
    let parent = output.parent().ok_or("缺少輸出資料夾")?;
    let directory = loop {
        let index = NEXT_EXPORT.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".mirrorbeat-export-{}-{index}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("無法建立暫存輸出資料夾：{error}")),
        }
    };
    let staged = directory.join("video.mp4");
    let result = encode(&staged).and_then(|()| {
        fs::hard_link(&staged, output).map_err(|error| format!("無法交付輸出影片：{error}"))
    });
    let _ = fs::remove_file(staged);
    let _ = fs::remove_dir(directory);
    result
}

fn start_encoder(
    ffmpeg: &Path,
    input: Stdio,
    output: &Path,
    format: &VideoFormat,
    audio: Option<(&Path, f64)>,
) -> Result<Child, String> {
    let mut file_url = OsString::from("file:");
    file_url.push(output);
    let mut command = ffmpeg_command(ffmpeg);
    // 讓 FFmpeg 只從 stdin 解析原始畫格。
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-n",
            "-xerror",
        ])
        .args(["-f", "rawvideo", "-pixel_format", "bgr24", "-video_size"])
        .arg(format!("{}x{}", format.width, format.height))
        .arg("-framerate")
        .arg(format.fps.to_string())
        .args(["-protocol_whitelist", "pipe", "-i", "pipe:0"]);
    if let Some((audio, seconds)) = audio {
        let mut input = OsString::from("file:");
        input.push(audio);
        command
            .args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
            .arg(input)
            .args(["-map", "0:v:0", "-map", "1:a:0"])
            // 指定 twoloop：FFmpeg 9.1 的新預設（nmr）遇到某些單聲道內容會無限迴圈。
            .args(["-c:a", "aac", "-aac_coder", "twoloop", "-b:a", "192k", "-af"])
            .arg(format!("apad,atrim=duration={seconds:.9}"));
    } else {
        command.arg("-an");
    }
    command
        .args([
            "-vf",
            concat!(
                "scale=out_color_matrix=bt709:out_range=tv:flags=bicubic+accurate_rnd+full_chroma_int,",
                "format=yuv420p,setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709"
            ),
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-f",
            "mp4",
        ])
        .arg(file_url)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("無法啟動 FFmpeg：{error}"))
}

fn ffmpeg_command(ffmpeg: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // 從桌面版呼叫時不跳出主控台。
    }
    command
}

fn wait_for_encoder(child: &mut Child) -> Result<(), String> {
    let result = child
        .wait()
        .map_err(|error| format!("無法取得 FFmpeg 結果：{error}"))?;
    if !result.success() {
        return Err(format!("FFmpeg 編碼失敗（{result}）"));
    }
    Ok(())
}
