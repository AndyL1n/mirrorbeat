//! 音訊解碼、擷取與拍點分析。解碼交給 FFmpeg，任何它認得的影音檔都能用。

use crate::{ffmpeg, onset, tempo};
use std::{path::Path, sync::atomic::AtomicBool};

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
    let rate = onset::SAMPLE_RATE.to_string();
    let bytes = pcm(program, input, &["-ac", "1", "-ar", &rate, "-f", "f32le", "-c:a", "pcm_f32le"], cancel)?;
    let (samples, remainder) = bytes.as_chunks::<4>();
    if samples.is_empty() || !remainder.is_empty() {
        return Err("音訊檔沒有完整的波形資料".into());
    }
    Ok(samples.iter().copied().map(f32::from_le_bytes).collect())
}

/// 解成播放用的 48 kHz 雙聲道。
pub fn decode_stereo(program: &Path, input: &Path, cancel: &AtomicBool) -> Result<Vec<i16>, String> {
    let bytes = pcm(program, input, &["-ac", "2", "-ar", "48000", "-f", "s16le", "-c:a", "pcm_s16le"], cancel)?;
    Ok(bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect())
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
    let format = ["-t", "900", "-ac", "2", "-ar", "48000", "-f", "s16le", "-c:a", "pcm_s16le"];
    let bytes = pcm(program, input, &format, cancel)?;
    Ok(bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect())
}

fn pcm(program: &Path, input: &Path, format: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    ffmpeg::check(program)?;
    let mut command = ffmpeg::command(program);
    command
        .args(["-v", "error", "-nostdin"])
        .args(ffmpeg::media_input(input)?)
        .args(["-map", "0:a:0", "-vn"])
        .args(format)
        .arg("pipe:1");
    ffmpeg::capture(&mut command, cancel, None).map_err(unreadable)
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
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
        return Err("音樂片段的起訖不正確".into());
    }
    let mut command = ffmpeg::command(program);
    command
        .args(["-y", "-v", "error", "-nostdin", "-ss", &format!("{start:.3}")])
        .args(ffmpeg::media_input(input)?)
        .args(["-t", &format!("{:.3}", (end - start).max(0.05)), "-map", "0:a:0", "-vn"])
        .args(["-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le", "-f", "wav"])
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
