//! 畫波形用的摘要。一次整理好，之後不論縮放到多大，查一段時間裡最大聲有多大都只要看幾格。

use crate::mix::{Wave, CHANNELS, RATE};
use rayon::prelude::*;

/// 最細的一格涵蓋多少時間：64 個取樣，約 1.3 毫秒。
const BLOCK: usize = 64;
/// 往上一層，一格涵蓋下面幾格。
const STEP: usize = 8;

#[derive(Clone, Debug)]
pub struct Peaks {
    /// 第一格在原始檔裡的秒數。
    start: f64,
    /// 由細到粗，每格是範圍內離零最遠的取樣。
    levels: Vec<Vec<u16>>,
}

impl Peaks {
    pub fn new(wave: &Wave) -> Self {
        let loudest = |block: &[i16]| block.iter().map(|sample| sample.unsigned_abs()).max().unwrap_or_default();
        let mut levels: Vec<Vec<u16>> = vec![wave.samples.par_chunks(BLOCK * CHANNELS).map(loudest).collect()];
        // 一路整理到只剩一格，查詢時才一定有一層能收尾。
        while let Some(finer) = levels.last().filter(|level| level.len() > 1) {
            let loudest = |block: &[u16]| block.iter().copied().max().unwrap_or_default();
            levels.push(finer.chunks(STEP).map(loudest).collect());
        }
        Self { start: wave.start, levels }
    }

    /// 原始檔的 from 到 to 秒之間最大聲有多大，0 到 1；沒有解開的部分是 0。
    pub fn range(&self, from: f64, to: f64) -> f32 {
        let block = |seconds: f64| (seconds - self.start) * f64::from(RATE) / BLOCK as f64;
        let (from, to) = (block(from), block(to));
        if to < 0.0 {
            return 0.0;
        }
        // 畫面放得很大時一條線還不到一格，至少要看它所在的那一格。
        let first = from.floor() as usize;
        let last = (to.ceil() as usize).max(first + 1).min(self.levels[0].len());
        f32::from(self.loudest(first, last)) / 32768.0
    }

    /// 兩端對不齊的幾格在這一層看，中間交給更粗的一層。
    fn loudest(&self, mut first: usize, mut last: usize) -> u16 {
        let mut peak = 0;
        for level in &self.levels {
            while first < last && !first.is_multiple_of(STEP) {
                peak = peak.max(level[first]);
                first += 1;
            }
            while first < last && !last.is_multiple_of(STEP) {
                last -= 1;
                peak = peak.max(level[last]);
            }
            if first >= last {
                break;
            }
            (first, last) = (first / STEP, last / STEP);
        }
        peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn finds_the_loudest_sample_of_any_range() {
        let mut state = 7_u32;
        let mut random = |limit: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as usize % limit
        };
        for frames in [0, 1, 63, 64, 65, 511, 512, 513, 40_000, 300_007] {
            let samples: Vec<i16> = (0..frames * CHANNELS).map(|_| (1 << random(16)) as i16).collect();
            let blocks: Vec<u16> =
                samples.chunks(BLOCK * CHANNELS).map(|block| block.iter().map(|one| one.unsigned_abs()).max().unwrap()).collect();
            let start = 3.5;
            let peaks = Peaks::new(&Wave { samples: Arc::new(samples), start });
            let time = |block: usize| start + (block * BLOCK) as f64 / f64::from(RATE);
            for _ in 0..500 {
                let first = random(blocks.len() + 3);
                let last = first + 1 + random(blocks.len() + 3);
                let known = blocks.iter().take(last).skip(first).copied().max().unwrap_or_default();
                // 往內縮一點點，不讓小數誤差多算到隔壁那格。
                let found = peaks.range(time(first) + 1e-7, time(last) - 1e-7);
                assert_eq!(found, f32::from(known) / 32768.0, "{frames}: {first}..{last}");
            }
            assert_eq!((peaks.range(0.0, 3.0), peaks.range(1e9, 1e10), peaks.range(-9.0, -1.0)), (0.0, 0.0, 0.0));
        }
    }
}
