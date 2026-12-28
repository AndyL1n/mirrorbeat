//! 從波形找出速度與拍點，桌面版、命令列與 C 介面共用。

use crate::{onset, tempo};

/// 分析方法的版本。拍點會存進專案檔與素材庫；結果會不一樣的修改都要加一，存下來的才會自動重新分析。
/// 1 是整首只用一個速度的作法，當時沒有記錄版本。2 開始跟著變速，但會漏掉輕柔段落裡一成左右的變化。
pub const VERSION: u32 = 3;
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
    let envelope = onset::envelope(samples)?;
    let rate = f64::from(onset::SAMPLE_RATE) / onset::HOP as f64;
    let tempo::Tempo { bpm, periods } = tempo::follow(&envelope, rate, bpm)?;
    let frames = tempo::track_varying(&envelope, &periods, TIGHTNESS)?;
    let beats = frames.into_iter().map(|beat| beat as f64 / rate).collect();
    Ok(Analysis { bpm, duration, beats })
}
