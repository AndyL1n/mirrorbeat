//! 從波形找出速度與拍點，桌面版、命令列與 C 介面共用。

use crate::{onset, tempo};

/// 分析方法的版本。拍點會存進專案檔與素材庫；結果會不一樣的修改都要加一，存下來的才會自動重新分析。
/// 1 使用單一速度，2 開始跟著變速，3 改善弱前奏，4 用短窗內的重拍與拍距驗證變速。
pub const VERSION: u32 = 4;
/// 間隔偏離拍距時扣多少分。
const TIGHTNESS: f64 = 100.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    /// 整首的代表速度；有指定就是指定的那個。歌曲變速時，每一拍的間隔以 beats 為準。
    pub bpm: f64,
    pub duration: f64,
    pub beats: Vec<f64>,
}

/// 找出速度與拍點。bpm 是速度的參考，用來修正自動估成半速或倍速的歌；歌曲中途變速時仍然會跟著變。
pub fn analyse(samples: &[f32], bpm: Option<f64>) -> Result<Analysis, &'static str> {
    if bpm.is_some_and(|bpm| !(1.0..=1000.0).contains(&bpm)) {
        return Err("BPM 須介於 1 到 1000");
    }
    let duration = samples.len() as f64 / f64::from(onset::SAMPLE_RATE);
    let mut envelope = onset::envelope(samples)?;
    let rate = f64::from(onset::SAMPLE_RATE) / onset::HOP as f64;
    let accents = accents(samples, &envelope);
    let (tempo::Tempo { bpm, periods }, abrupt) = tempo::follow_accented(&mut envelope, &accents, rate, bpm)?;
    let frames = tempo::track_periods(&envelope, &periods, TIGHTNESS, abrupt)?;
    let beats = frames.into_iter().map(|beat| beat as f64 / rate).collect();
    Ok(Analysis { bpm, duration, beats })
}

/// 用起音後的音量區分主拍與較輕的細分拍。頻譜差分用的是對數，
/// 輕的踩鈸和重的鼓點在原本的起音序列裡可能一樣強。
fn accents(samples: &[f32], envelope: &[f64]) -> Vec<tempo::Accent> {
    let levels: Vec<_> = samples.chunks(onset::HOP).map(|chunk| {
        let energy = chunk.iter().map(|&sample| f64::from(sample).powi(2)).sum::<f64>();
        let difference = chunk.windows(2).map(|pair| (f64::from(pair[1]) - f64::from(pair[0])).powi(2)).sum::<f64>();
        (energy / chunk.len() as f64, difference / chunk.len() as f64)
    }).collect();
    envelope.iter().enumerate().map(|(frame, onset)| {
        // 起音幀的中心可能比聲音早一格，往後看幾格才量得到敲擊的音量。
        let after = levels.get(frame..(frame + 4).min(levels.len())).unwrap_or_default();
        let energy = after.iter().map(|&(energy, _)| energy).sum::<f64>();
        let difference = after.iter().map(|&(_, difference)| difference).sum::<f64>();
        tempo::Accent {
            strength: onset.powi(2) * after.iter().map(|&(energy, _)| energy).fold(0.0, f64::max).sqrt(),
            // 比較交替的敲擊時，也要分辨短促的裝飾音和延續較久的正拍。
            energy,
            // 短時間內的波形變化量可粗略區分低音敲擊與較亮的裝飾音。
            brightness: (difference / (energy + f64::EPSILON)).sqrt(),
        }
    }).collect()
}
