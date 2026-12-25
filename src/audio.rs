//! 音訊解碼、擷取與拍點分析。解碼交給 FFmpeg，任何它認得的影音檔都能用。

use crate::{
    ffmpeg,
    mix::{Wave, CHANNELS, RATE},
    onset,
    photo::has_extension,
    tempo,
};
use std::{
    io::{self, Read},
    path::Path,
    process::Command,
    sync::{atomic::AtomicBool, Arc},
};

/// 可匯入的副檔名，檔案對話框、拖放與專案檔檢查共用。影片只取聲音。
pub const EXTENSIONS: [&str; 19] = [
    "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "wma", "mp4", "mov", "webm", "mkv", "mka", "aif", "aiff",
    "m4b", "caf", "ac3", "avi",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub bpm: f64,
    pub duration: f64,
    pub beats: Vec<f64>,
}

/// 解成分析用的單聲道波形（取樣率見 [`onset::SAMPLE_RATE`]）。
pub fn decode(program: &Path, input: &Path, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    mono(reading(program, input, 0)?, cancel)
}

/// 同 [`decode`]，但只解 start 到 end 秒；秒數的算法見 [`decode_range`]。
pub fn decode_part(
    program: &Path,
    input: &Path,
    (start, end): (f64, f64),
    cancel: &AtomicBool,
) -> Result<Vec<f32>, String> {
    let place = |seconds: f64| (seconds * f64::from(onset::SAMPLE_RATE)).round() as u64;
    check_range((start, end))?;
    mono(cut(program, input, onset::SAMPLE_RATE, (place(start), place(end)))?, cancel)
}

fn mono(mut command: Command, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    command.args(["-ac", "1", "-ar", &onset::SAMPLE_RATE.to_string()]);
    command.args(["-f", "f32le", "-c:a", "pcm_f32le", "pipe:1"]);
    let bytes = ffmpeg::capture(&mut command, cancel, None).map_err(unreadable)?;
    let (samples, remainder) = bytes.as_chunks::<4>();
    if samples.is_empty() || !remainder.is_empty() {
        return Err("音訊檔沒有完整的波形資料".into());
    }
    Ok(samples.iter().copied().map(f32::from_le_bytes).collect())
}

/// 解成播放用的 48 kHz 雙聲道。
pub fn decode_stereo(program: &Path, input: &Path, cancel: &AtomicBool) -> Result<Vec<i16>, String> {
    let mut command = reading(program, input, 0)?;
    command.args(["-af", KEEP_MONO]);
    stereo(command, 0, cancel)
}

/// 整首的秒數。只拆開容器、不解碼，很長的合輯也很快；沒有聲音可讀就失敗。
pub fn duration(program: &Path, input: &Path, cancel: &AtomicBool) -> Result<f64, String> {
    ffmpeg::check(program)?;
    let mut command = ffmpeg::command(program);
    command
        .args(["-v", "error", "-nostdin"])
        .args(ffmpeg::media_input(input)?)
        .args(["-map", "0:a:0", "-c", "copy", "-f", "null", "-nostats", "-progress", "pipe:1", "-"]);
    let output = ffmpeg::capture(&mut command, cancel, None).map_err(unreadable)?;
    let output = String::from_utf8_lossy(&output);
    let time = output.lines().rev().find_map(|line| line.strip_prefix("out_time_us=")?.trim().parse::<f64>().ok());
    match time {
        Some(time) if time > 0.0 => Ok(time / 1e6),
        // 有些檔案沒有寫時間，只好真的解一次。
        _ => Ok(decode(program, input, cancel)?.len() as f64 / f64::from(onset::SAMPLE_RATE)),
    }
}

/// 試聽用，格式同 [`decode_stereo`]。只解開頭的 15 分鐘，長達數小時的合輯才不會佔滿記憶體。
pub fn decode_opening(program: &Path, input: &Path, cancel: &AtomicBool) -> Result<Vec<i16>, String> {
    let mut command = reading(program, input, 0)?;
    command.args(["-t", "900", "-af", KEEP_MONO]);
    stereo(command, 0, cancel)
}

/// 只解開 start 到 end 秒，格式同 [`decode_stereo`]。再長的檔案也只花這一段的時間與記憶體。
///
/// 秒數從檔案開始播放時算起。影片的聲音比畫面晚開始時前面會補靜音，兩者才對得上；檔案比 end 早結束
/// 就只到結尾為止。內容和整首解開時的同一段一模一樣，只有 WebM、Matroska 與 WMA 例外：它們的時間
/// 只記到毫秒，可能差 1 毫秒。
pub fn decode_range(
    program: &Path,
    input: &Path,
    (start, end): (f64, f64),
    cancel: &AtomicBool,
) -> Result<Wave, String> {
    // 前後各多解 1 毫秒。混音時秒數換成格可能差一格，接起來的地方不能剛好少掉那一格。
    const SPARE: u64 = RATE as u64 / 1000;
    check_range((start, end))?;
    let rate = f64::from(RATE);
    let first = ((start * rate) as u64).saturating_sub(SPARE);
    let last = ((end * rate) as u64).saturating_add(SPARE);
    let samples = stereo(cut(program, input, RATE, (first, last))?, last - first, cancel)?;
    Ok(Wave { samples: Arc::new(samples), start: first as f64 / rate })
}

fn check_range((start, end): (f64, f64)) -> Result<(), String> {
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
        return Err("音樂片段的起訖不正確".into());
    }
    Ok(())
}

/// 讀出第 first 格到第 last 格之前，rate 是解出來的取樣率。
fn cut(program: &Path, input: &Path, rate: u32, (first, last): (u64, u64)) -> Result<Command, String> {
    /// MP3、AAC 與 Opus 的每一小段都要靠前面的內容才還原得出來，所以提早幾秒開始解，再丟掉多的。
    const PREROLL: u64 = 2;
    // 從整秒開始，換算取樣率之後的每一格才會和整首解開時落在同樣的位置。
    // 沒有容器的 AC-3 沒有時間可查，FFmpeg 只能照檔案大小估計，只好從頭解。
    let rough = has_extension(input, &["ac3"]);
    let seek = if rough { 0 } else { (first / u64::from(rate)).saturating_sub(PREROLL) };
    let origin = seek * u64::from(rate);
    let mut command = reading(program, input, seek)?;
    command.arg("-af").arg(format!(
        "{KEEP_MONO},aresample={rate}:async=1:first_pts=0,atrim=start_sample={}:end_sample={}",
        first - origin,
        last - origin,
    ));
    Ok(command)
}

/// 讀出檔案裡的第一條聲音，從第 seek 秒開始；還要接上輸出的格式。
fn reading(program: &Path, input: &Path, seek: u64) -> Result<Command, String> {
    ffmpeg::check(program)?;
    let mut command = ffmpeg::command(program);
    command.args(["-v", "error", "-nostdin"]);
    if seek > 0 {
        command.args(["-ss", &seek.to_string()]);
    }
    command.args(ffmpeg::media_input(input)?).args(["-map", "0:a:0", "-vn"]);
    Ok(command)
}

/// 單聲道維持單聲道，其他的都變成雙聲道。直接用 -ac 2 的話，FFmpeg 會把單聲道的音量降低 3 dB。
const KEEP_MONO: &str = "aformat=channel_layouts=mono|stereo";

/// command 要先接好 [`KEEP_MONO`]，單聲道在這裡複製到左右兩邊。
/// frames 是預計有多少格，不知道就填 0。邊收邊轉換，記憶體裡不會同時有兩份。
fn stereo(mut command: Command, frames: u64, cancel: &AtomicBool) -> Result<Vec<i16>, String> {
    const MOST: u64 = 10 * 60 * RATE as u64; // 專案檔寫的長度不一定是真的，先留 10 分鐘，不夠再加。
    const HEADER: u64 = 44; // bitexact 的 WAV 開頭固定這麼長，聲道數寫在第 22 個位元組。
    command.args(["-ar", &RATE.to_string(), "-fflags", "+bitexact", "-f", "wav", "-c:a", "pcm_s16le", "pipe:1"]);
    let take = |mut output: std::process::ChildStdout| -> io::Result<Vec<i16>> {
        let mut samples = Vec::with_capacity(frames.min(MOST) as usize * CHANNELS);
        let mut block = Vec::new();
        output.by_ref().take(HEADER).read_to_end(&mut block)?;
        let copies = if block.get(22) == Some(&1) { CHANNELS } else { 1 };
        block.clear();
        while output.by_ref().take(1 << 20).read_to_end(&mut block)? > 0 {
            let values = block.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes);
            samples.extend(values.flat_map(|value| std::iter::repeat_n(value, copies)));
            block.clear();
        }
        samples.shrink_to_fit();
        Ok(samples)
    };
    ffmpeg::read(&mut command, cancel, None, take).map_err(unreadable)
}

/// 給使用者看的說明。FFmpeg 前面幾行是檔案的完整路徑和記憶體位址，只留最後一行的原因。
fn unreadable(error: String) -> String {
    if error == crate::CANCELLED {
        return error;
    }
    let reason = error.lines().last().unwrap_or_default();
    format!("讀不到聲音，檔案可能已經損壞或沒有聲音（{reason}）")
}

/// 擷取 [start, end) 成 WAV。輸出 PCM，二次壓縮才不會影響拍點分析。
pub fn extract(
    program: &Path,
    input: &Path,
    (start, end): (f64, f64),
    output: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    ffmpeg::check(program)?;
    check_range((start, end))?;
    let mut command = ffmpeg::command(program);
    command
        .args(["-y", "-v", "error", "-nostdin", "-ss", &format!("{start:.3}")])
        .args(ffmpeg::media_input(input)?)
        .args(["-t", &format!("{:.3}", (end - start).max(0.05)), "-map", "0:a:0", "-vn"])
        .args(["-af", KEEP_MONO, "-ar", "44100", "-c:a", "pcm_s16le", "-f", "wav"])
        .arg(output);
    ffmpeg::capture(&mut command, cancel, None)
        .map(|_| ())
        .map_err(|error| if error == crate::CANCELLED { error } else { format!("擷取失敗：{error}") })
}

/// 找出速度與拍點。bpm 用來修正自動估成半速或倍速的歌。
pub fn analyse(samples: &[f32], bpm: Option<f64>) -> Result<Analysis, String> {
    if bpm.is_some_and(|bpm| !(1.0..=1000.0).contains(&bpm)) {
        return Err("BPM 須介於 1 到 1000".into());
    }
    let duration = samples.len() as f64 / f64::from(onset::SAMPLE_RATE);
    let envelope = onset::envelope(samples)?;
    let rate = f64::from(onset::SAMPLE_RATE) / onset::HOP as f64;
    let bpm = match bpm {
        Some(bpm) => bpm,
        None => tempo::estimate(&envelope, rate)?,
    };
    let frames = tempo::track(&envelope, 60.0 * rate / bpm, 100.0)?;
    let beats = frames.into_iter().map(|beat| beat as f64 / rate).collect();
    Ok(Analysis { bpm, duration, beats })
}

/// 淡入加淡出不能超過影片長度，超過就等比縮短。
pub fn fade_lengths((fade_in, fade_out): (f64, f64), total: f64) -> (f64, f64) {
    let (fade_in, fade_out) = (fade_in.max(0.0), fade_out.max(0.0));
    let sum = fade_in + fade_out;
    let scale = if sum > 0.0 { (total / sum).min(1.0) } else { 1.0 };
    (fade_in * scale, fade_out * scale)
}

/// 時間 t 的音量倍率，與輸出時 FFmpeg afade 的直線淡化一致。
pub fn fade_gain(time: f64, fade: (f64, f64), total: f64) -> f64 {
    let (fade_in, fade_out) = fade_lengths(fade, total);
    let mut gain = 1.0_f64;
    if fade_in > 0.0 {
        gain = gain.min(time / fade_in);
    }
    if fade_out > 0.0 {
        gain = gain.min((total - time) / fade_out);
    }
    gain.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_never_exceed_the_video() {
        assert_eq!(fade_lengths((1.0, 2.0), 10.0), (1.0, 2.0));
        assert_eq!(fade_lengths((4.0, 4.0), 4.0), (2.0, 2.0));
        assert_eq!(fade_gain(0.5, (1.0, 2.0), 10.0), 0.5);
        assert_eq!(fade_gain(9.0, (1.0, 2.0), 10.0), 0.5);
        assert_eq!(fade_gain(5.0, (0.0, 0.0), 10.0), 1.0);
    }
}
