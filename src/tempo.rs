/// 從 onset envelope 估算速度，沿用 40 到 240 BPM 的搜尋範圍與原有先驗。
pub fn estimate(envelope: &[f64], frames_per_second: f64) -> Result<f64, &'static str> {
    const PRIOR: f64 = 120.0;
    if envelope.is_empty() || !frames_per_second.is_finite() || frames_per_second <= 0.0 {
        return Err("缺少有效的 onset 幀與取樣速率");
    }
    if envelope.iter().any(|value| !value.is_finite() || *value < 0.0) {
        return Err("onset 強度須為有限非負數");
    }
    let frames_per_minute = frames_per_second * 60.0;
    if !frames_per_minute.is_finite() {
        return Err("onset 取樣速率過大");
    }
    let first = ((frames_per_minute / 240.0).ceil() as usize).max(1);
    let last = ((frames_per_minute / 40.0).floor() as usize).min(envelope.len() - 1);
    if first > last {
        return Ok(PRIOR);
    }
    let peak = envelope.iter().copied().fold(0.0, f64::max);
    if peak == 0.0 {
        return Ok(PRIOR);
    }
    let mean = envelope.iter().map(|value| value / peak).sum::<f64>() / envelope.len() as f64;
    let centered: Vec<_> = envelope.iter().map(|value| value / peak - mean).collect();
    let energy = centered.iter().map(|value| value * value).sum::<f64>();
    if energy == 0.0 {
        return Ok(PRIOR);
    }

    // 只計算可能落在 BPM 範圍內的延遲，無須建立整段自相關陣列。
    let scores: Vec<_> = (first..=last)
        .map(|lag| {
            let bpm = frames_per_minute / lag as f64;
            let prior = (-0.5 * (bpm / PRIOR).log2().powi(2)).exp();
            centered
                .iter()
                .zip(&centered[lag..])
                .map(|(left, right)| left * right)
                .sum::<f64>()
                / energy
                * prior
        })
        .collect();
    let mut best = 0;
    for (i, score) in scores.iter().enumerate().skip(1) {
        if *score > scores[best] {
            best = i;
        }
    }

    let mut lag = (first + best) as f64;
    if best > 0 && best + 1 < scores.len() {
        let left = scores[best - 1];
        let middle = scores[best];
        let right = scores[best + 1];
        let curvature = left - 2.0 * middle + right;
        if curvature.abs() > 1e-12 {
            let adjustment = 0.5 * (left - right) / curvature;
            if adjustment.abs() < 1.0 {
                lag += adjustment;
            }
        }
    }
    Ok(frames_per_minute / lag)
}

/// 以相鄰拍點距離為轉移成本，在 onset 強度序列中追蹤拍點索引。
pub fn track(envelope: &[f64], period: f64, tightness: f64) -> Result<Vec<usize>, &'static str> {
    if !period.is_finite() || period < 2.0 || !tightness.is_finite() || tightness < 0.0 {
        return Err("拍點追蹤需要有效的拍距與緊密度");
    }
    if envelope.iter().any(|value| !value.is_finite() || *value < 0.0) {
        return Err("onset 強度須為有限非負數");
    }
    let peak = envelope.iter().copied().fold(0.0, f64::max);
    if envelope.len() < 2 || peak == 0.0 {
        return Ok(Vec::new());
    }
    let mean = envelope.iter().map(|value| value / peak).sum::<f64>() / envelope.len() as f64;
    let variance = envelope
        .iter()
        .map(|value| (value / peak - mean).powi(2))
        .sum::<f64>()
        / (envelope.len() - 1) as f64;
    let divisor = variance.sqrt() + 1e-9 / peak;
    let farthest = (2.0 * period).round_ties_even() as usize;
    let nearest = (period / 2.0).round_ties_even() as usize;
    let penalties: Vec<_> = (nearest..=farthest.min(envelope.len() - 1))
        .map(|lag| -tightness * (lag as f64 / period).ln().powi(2))
        .collect();

    let mut scores = Vec::with_capacity(envelope.len());
    let mut previous = vec![None; envelope.len()];
    for (i, value) in envelope.iter().enumerate() {
        let local = (value / peak) / divisor;
        let mut best = f64::NEG_INFINITY;
        if i >= farthest {
            // 與原版相同，分數相同時優先保留較遠的前一拍。
            for (offset, penalty) in penalties.iter().enumerate().rev() {
                let candidate = i - (nearest + offset);
                let score = scores[candidate] + penalty;
                if score > best {
                    previous[i] = Some(candidate);
                    best = score;
                }
            }
        }
        scores.push(local + if previous[i].is_some() { best } else { 0.0 });
    }

    let start = period.round_ties_even() as usize;
    let mut tail: Vec<_> = scores
        .get(start..)
        .filter(|tail| !tail.is_empty())
        .unwrap_or(&scores)
        .iter()
        .copied()
        .filter(|score| *score > 0.0)
        .collect();
    tail.sort_unstable_by(f64::total_cmp);
    let middle = tail.len() / 2;
    let threshold = if tail.is_empty() {
        0.0
    } else {
        (tail[middle] + tail[(tail.len() - 1) / 2]) * 0.25
    };
    let Some(mut index) = scores.iter().rposition(|score| *score > threshold) else {
        return Ok(Vec::new());
    };
    let mut beats = vec![index];
    while let Some(prior) = previous[index] {
        index = prior;
        beats.push(index);
    }
    beats.reverse();
    Ok(beats)
}
