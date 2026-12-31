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

/// 整首的代表速度，以及每一格的拍距（以格計）。
#[derive(Clone, Debug, PartialEq)]
pub struct Tempo {
    pub bpm: f64,
    pub periods: Vec<f64>,
}

/// 局部速度的候選範圍，和 [`estimate`] 相同。
const SLOWEST: f64 = 40.0;
const FASTEST: f64 = 240.0;
/// 指定了速度時，局部速度最多差幾倍。不到兩倍，才不會又抓成半速或倍速。
const NEAR: f64 = 1.7;
/// 最快與最慢差在這個比例以內不算變速，單一速度的拍點追蹤就跟得上。
const STEADY: f64 = 1.05;

/// 找出歌曲中途的變速。hint 是使用者指定的速度，用來決定八度。
///
/// 先以整首的速度為準，有明顯的證據才離開它；整首都差不多時就只用那一個速度，結果和不看變速時完全相同。
/// 確定有變速時，整首的估計是好幾種速度混在一起算的，連八度都不可靠，所以改用各段自己的證據重找一次。
pub fn follow(envelope: &[f64], frames_per_second: f64, hint: Option<f64>) -> Result<Tempo, &'static str> {
    let whole = estimate(envelope, frames_per_second)?;
    follow_estimate(envelope, frames_per_second, hint, whole)
}

fn follow_estimate(envelope: &[f64], frames_per_second: f64, hint: Option<f64>, whole: f64) -> Result<Tempo, &'static str> {
    let bpm = hint.unwrap_or(whole);
    if !bpm.is_finite() || bpm <= 0.0 {
        return Err("指定的速度須為有限正數");
    }
    let steady = Tempo { bpm, periods: vec![60.0 * frames_per_second / bpm; envelope.len()] };
    if !(SLOWEST..=FASTEST).contains(&bpm) {
        return Ok(steady); // 候選裡沒有這個速度，比不出它是不是比較好。
    }
    let near = |other: f64| hint.is_none() || (other / bpm).log2().abs() <= NEAR.log2();
    let away = |other: f64| (1.0, 0.3 * (other / bpm).log2().abs());
    let local = Local::new(envelope, frames_per_second, near);
    let rough = local.curve(away);
    let mut curve = local.refine(&rough);
    if is_steady(&curve) {
        return Ok(steady);
    }
    let median = |curve: &[f64]| {
        let mut sorted = curve.to_vec();
        sorted.sort_unstable_by(f64::total_cmp);
        sorted[sorted.len() / 2]
    };
    let mut typical = bpm;
    if hint.is_none() && is_steady(&rough) {
        // 只差一點點，整首的估計沒有混進別的速度，八度可以相信。
        typical = median(&curve);
    } else if hint.is_none() {
        curve = local.refine(&local.curve(|other| ((-0.5 * (other / 120.0).log2().powi(2)).exp(), 0.0)));
        typical = median(&curve);
        // 大鼓、小鼓交替的歌，隔一拍才完全吻合。整首的估計本來就是兩倍、又比較像常見的速度，就不要變成半速。
        let distance = |from: f64| ((typical / from).log2().abs(), (2.0 * typical / from).log2().abs());
        let is_half = [bpm, 120.0].map(distance).iter().all(|(same, double)| double < same);
        if is_half {
            typical *= 2.0;
            curve.iter_mut().for_each(|local| *local *= 2.0);
        }
    }
    Ok(Tempo { bpm: typical, periods: local.periods(&curve, envelope.len()) })
}

pub(crate) struct Accent {
    pub strength: f64,
    pub energy: f64,
    pub brightness: f64,
}

struct Peak {
    frame: f64,
    weight: f64,
    energy: f64,
    brightness: f64,
}

/// 容許同一種敲擊因取樣位置造成的音色指標差異。
const TIMBRE_MARGIN: f64 = 0.18;
/// 起音峰值的位置和原來的正拍時間可以相差約兩格。
const PHASE_MARGIN: f64 = 2.5;

#[derive(Clone, Copy)]
enum Subdivision {
    Unchecked,
    Hint,
    FamiliarTimbre(f64),
}

#[derive(Clone, Copy)]
struct BeatGrid {
    /// 用先前起音的位置估出的絕對相位和拍距，單位是 onset 幀。
    origin: f64,
    period: f64,
    timbre: Option<f64>,
}

type AccentWindow = (f64, f64, Vec<Peak>);

struct PhaseFit {
    offset: f64,
    drift: f64,
    residual: f64,
}

/// 用短窗裡的重拍核對長窗的自相關。保留正拍的段落會削弱拍格外的起音，
/// 讓後續的拍點追蹤也能沿用確認過的相位。
pub(crate) fn follow_accented(
    envelope: &mut [f64],
    accents: &[Accent],
    rate: f64,
    hint: Option<f64>,
) -> Result<(Tempo, bool), &'static str> {
    debug_assert_eq!(envelope.len(), accents.len());
    let whole = estimate(envelope, rate)?;
    let original = follow_estimate(envelope, rate, hint, whole)?;
    if envelope.len() < (4.0 * rate) as usize || hint.is_some_and(|bpm| !(SLOWEST..=FASTEST).contains(&bpm)) {
        return Ok((original, false));
    }

    let local = Local::new(envelope, rate, |_| true);
    let peak_frames: Vec<_> = (0..accents.len()).filter(|&i| {
        let strength = accents[i].strength;
        strength > 0.0
            && (i.saturating_sub(3)..i).all(|j| accents[j].strength < strength)
            && (i + 1..(i + 4).min(accents.len())).all(|j| accents[j].strength <= strength)
    }).collect();
    let peaks_between = |from, to| {
        let start = peak_frames.partition_point(|&frame| frame < from);
        let end = peak_frames.partition_point(|&frame| frame < to);
        let maximum = peak_frames[start..end].iter().map(|&frame| accents[frame].strength).fold(0.0, f64::max);
        peak_frames[start..end].iter().copied()
            .filter(|&frame| accents[frame].strength > 0.04 * maximum)
            .map(|frame| Peak {
                frame: frame as f64,
                weight: (accents[frame].strength / maximum).sqrt(),
                energy: accents[frame].energy,
                brightness: accents[frame].brightness,
            })
            .collect::<Vec<_>>()
    };
    let half = (2.0 * rate) as usize;
    let windows: Vec<_> = (0..accents.len()).step_by(local.hop).map(|center| {
        let from = center.saturating_sub(half);
        let to = (center + half).min(accents.len());
        (from as f64, (to - from) as f64, peaks_between(from, to))
    }).collect();
    let mut evidence: Vec<Vec<f64>> = windows.iter().map(|(from, length, peaks)| {
        local.tempos.iter().map(|bpm| {
            accent_agreement(peaks, *from, *length, local.frames_per_minute / bpm, Subdivision::Unchecked)
        }).collect()
    }).collect();

    // 指定 BPM 提供拍速的參考；只有局部證據足夠時，才越過原先限制的範圍。
    let reference = hint.unwrap_or(whole.clamp(80.0, 160.0));
    let distance = |bpm: f64| (bpm / reference).log2().abs();
    let find_rough = |evidence: &[Vec<f64>]| {
        local.path(evidence, Some(0.36), |_, i, value| value - 0.03 * distance(local.tempos[i]))
    };
    let index = |bpm| local.tempos.partition_point(|v| *v < bpm).min(local.tempos.len() - 1);
    let score_at = |scores: &[f64], bpm| {
        let i = index(bpm);
        scores[i].max(scores[i.saturating_sub(1)])
    };
    let mut rough = find_rough(&evidence);
    let (mut consecutive, mut confirmed, mut adjusted) = (0, None::<BeatGrid>, false);
    let mut preserved = vec![None; windows.len()];
    let mut lost_phase = vec![false; windows.len()];
    let mut displaced = Vec::new();
    let incumbent_at = |i| local.frames_per_minute / original.periods[i * local.hop];
    let competes_with = |i: usize, grid: BeatGrid| {
        let incumbent = incumbent_at(i);
        (incumbent * grid.period / local.frames_per_minute).log2().abs() <= 0.12
            && ((rough[i] / incumbent).log2() - 1.0).abs() <= 0.16
    };
    let mut i = 0;
    while i < windows.len() {
        let center = i * local.hop;
        let incumbent = incumbent_at(i);
        let anchor = hint.unwrap_or(incumbent);
        if let Some(mut grid) = confirmed.filter(|grid| competes_with(i, *grid)) {
            let end = (i + 1..windows.len()).find(|&j| !competes_with(j, grid)).unwrap_or(windows.len());
            let passage = &windows[i..end];
            let mut phases = grid.phases_near(passage, center, local.hop);
            if grid.phase_is_discontinuous(&phases) {
                // 先用確定還在原拍的連續起音重新估拍距，避免前段拍距的一點取樣誤差
                // 延伸到數十秒後，就連真正回到原拍的位置也看成已移相。
                let steady = passage.iter().zip(&phases).take_while(|((_, _, peaks), phase)| {
                    grid.is_supported_by(peaks)
                        && phase.is_some_and(|phase| phase.abs() * grid.period / 2.0 <= PHASE_MARGIN)
                }).count();
                if steady >= 4 {
                    let before = center.saturating_sub(6 * local.hop);
                    let through = center + (steady - 1) * local.hop;
                    if let Some(anchored) = BeatGrid::fit(&peaks_between(before, through), grid.period, Some(&grid)) {
                        grid = anchored;
                        phases = grid.phases_near(passage, center, local.hop);
                    }
                }
            }
            let parts = grid.phase_regions(&phases);
            let phase_changes_locally = parts.len() > 1;
            for part in parts {
                let (start, stop) = (i + part.start, i + part.end);
                let segment = &windows[start..stop];
                // 同一個倍速候選也可能跨越細分和真正的變速，兩段要分開比較。
                let measured = segment.iter().filter(|(_, _, peaks)| peaks.len() >= 3).count();
                let supported = segment.iter().filter(|(_, _, peaks)| grid.is_supported_by(peaks)).count();
                let phase = grid.phase_fit(segment.iter().map(|(_, _, peaks)| grid.phase(peaks)));
                let moved = phase.is_some_and(|fit| {
                    fit.offset.max(fit.drift) > 1.0 + 2.0 * fit.residual
                });
                if supported * 2 <= measured || moved {
                    lost_phase[start..stop].fill(measured > 0);
                    if moved && phase_changes_locally {
                        displaced.push((start..stop, grid));
                    }
                    continue;
                }
                if let Some(subdivision) = hint.map(|_| Subdivision::Hint)
                    .or_else(|| grid.timbre.map(Subdivision::FamiliarTimbre))
                {
                    preserved[start..stop].fill(Some(grid));
                    for (offset, ((from, length, peaks), scores)) in
                        segment.iter().zip(&mut evidence[start..stop]).enumerate()
                    {
                        let old = incumbent_at(start + offset);
                        for (&bpm, score) in local.tempos.iter().zip(scores) {
                            if ((bpm / old).log2() - 1.0).abs() <= 0.12 {
                                *score = accent_agreement(peaks, *from, *length, local.frames_per_minute / bpm, subdivision);
                                adjusted = true;
                            }
                        }
                    }
                }
            }
            consecutive = 0;
            i = end;
            continue;
        }
        if (rough[i] / anchor).log2().abs() <= 0.10 {
            consecutive += 1;
            // 短窗開始比較支持倍速時就停止更新原拍格，混合窗中的新起音會讓原相位漂移。
            if consecutive >= 3 && score_at(&evidence[i], 2.0 * incumbent) < score_at(&evidence[i], incumbent) {
                let previous = peaks_between(center.saturating_sub(6 * local.hop), center);
                let earlier = confirmed.as_ref().filter(|grid| {
                    (incumbent * grid.period / local.frames_per_minute).log2().abs() <= 0.12
                });
                if let Some(grid) = BeatGrid::fit(&previous, local.frames_per_minute / incumbent, earlier) {
                    confirmed = Some(grid);
                }
            }
        } else {
            consecutive = 0;
        }
        i += 1;
    }
    if adjusted {
        rough = find_rough(&evidence);
    }
    let mut reconsidered = false;
    for (part, grid) in &displaced {
        let coherent: Vec<_> = part.clone().filter(|&i| {
            grid.phase_near(&windows[i].2, i * local.hop, local.hop).is_some_and(|phase| {
                phase.abs() * grid.period / 2.0 > 1.0
            })
        }).collect();
        let doubled = coherent.iter().filter(|&&i| ((rough[i] / incumbent_at(i)).log2() - 1.0).abs() <= 0.16).count();
        if doubled * 2 >= coherent.len() {
            continue;
        }
        // 短快段兩側都維持慢拍時，路徑可能略過中間。只在仍有一致位移的窗內，
        // 用實際起音相位補足候選速度的分數，避免把補強用在段落交界處。
        for i in coherent {
            let old = incumbent_at(i);
            for (&bpm, score) in local.tempos.iter().zip(&mut evidence[i]) {
                if ((bpm / old).log2() - 1.0).abs() <= 0.12 {
                    *score += 0.35;
                    reconsidered = true;
                }
            }
        }
    }
    if reconsidered {
        rough = find_rough(&evidence);
    }
    let curve = local.path(&evidence, Some(0.36), |time, i, value| {
        if (local.tempos[i] / rough[time]).log2().abs() <= 0.16 {
            value + 0.12 * local.details[time][i]
        } else {
            -1.0
        }
    });
    let selected = (|| {
        // 局部相位已確認的位置可以加速後回到原速。只扣除貼近實測分界且方向吻合的跳速，
        // 其他來回調整仍要有足夠的起音分數。
        let boundary_slack = half.div_ceil(local.hop);
        let verified: f64 = displaced.iter().flat_map(|(part, _)| [(part.start, 1.0), (part.end, -1.0)]).map(|(at, sign)| {
            let low = at.saturating_sub(boundary_slack + 1);
            let high = (at + boundary_slack).min(curve.len());
            curve[low..high].windows(2).map(|pair| sign * (pair[1] / pair[0]).log2())
                .filter(|jump| (*jump - 1.0).abs() <= 0.16).fold(0.0, f64::max)
        }).sum();
        let mut ranked = curve.clone();
        ranked.sort_unstable_by(f64::total_cmp);
        let last = ranked.len() - 1;
        // 不因歌頭、歌尾或零星幾個弱音，就改掉全曲原本的速度或手動設定。
        if verified == 0.0 && ranked[last * 9 / 10] <= 1.1 * ranked[last / 10] {
            return None;
        }

        let original_curve: Vec<_> = (0..envelope.len()).step_by(local.hop)
            .map(|frame| local.frames_per_minute / original.periods[frame]).collect();
        let mut ratios: Vec<_> = curve.iter().zip(&original_curve).map(|(new, old)| new / old).collect();
        ratios.sort_unstable_by(f64::total_cmp);
        // 兩條曲線按同一個比例變速時，短窗只是重新解讀整首歌的拍速。
        if verified == 0.0 && ratios[last * 9 / 10] <= 1.1 * ratios[last / 10] {
            return None;
        }
        let gain: f64 = evidence.iter().zip(&curve).zip(&original_curve).enumerate().map(|(i, ((scores, &new), &old))| {
            // 原拍格已失去相位時，讓兩個速度按目前的起音比較，避免整首的速度偏好壓掉新拍。
            let prior = if lost_phase[i] && ((new / old).log2() - 1.0).abs() <= 0.16 { 0.0 } else { 0.095 };
            scores[index(new)] - score_at(scores, old) + prior * (distance(old) - distance(new))
        }).sum();
        // 反覆換速常是弱音或切分音造成的錯鎖，需要比一次明確的變速更多證據。
        let reversal = |curve: &[f64]| {
            let movement = curve.windows(2).map(|pair| (pair[1] / pair[0]).log2().abs()).sum::<f64>();
            movement - (curve[curve.len() - 1] / curve[0]).log2().abs()
        };
        let reversal_cost = (reversal(&curve) - reversal(&original_curve) - verified).max(0.0);
        // 已定出分界的局部變速，只需在真的改變拍距的窗累積足夠證據。
        let changed = if verified > 0.0 {
            ratios.iter().filter(|ratio| ratio.log2().abs() > 0.16).count()
        } else {
            curve.len()
        };
        (gain > 0.019 * changed as f64 + reversal_cost).then(|| Tempo {
            bpm: hint.unwrap_or(ranked[ranked.len() / 2]),
            periods: local.periods(&curve, envelope.len()),
        })
    })();
    let abrupt = selected.is_some();
    let tempo = selected.unwrap_or(original);
    for (i, grid) in preserved.into_iter().enumerate().filter_map(|(i, grid)| grid.map(|grid| (i, grid))) {
        let center = i * local.hop;
        let end = (center + local.hop).min(envelope.len());
        for (offset, (onset, period)) in envelope[center..end].iter_mut().zip(&tempo.periods[center..end]).enumerate() {
            if (period / grid.period).log2().abs() <= 0.12 && grid.error((center + offset) as f64) > PHASE_MARGIN {
                // 正拍依然存在時，較亮的細分起音不能把拍點追蹤拉到兩拍之間。
                *onset *= 0.25;
            }
        }
    }
    Ok((tempo, abrupt))
}

impl BeatGrid {
    fn error(&self, frame: f64) -> f64 {
        let beat = (frame - self.origin) / self.period;
        (beat - beat.round()).abs() * self.period
    }

    fn fit(peaks: &[Peak], period: f64, previous: Option<&Self>) -> Option<Self> {
        let continuous = peaks.iter().filter(|peak| previous.is_none_or(|grid| grid.error(peak.frame) <= PHASE_MARGIN));
        let anchor = continuous.clone().max_by(|a, b| a.energy.total_cmp(&b.energy))?;
        let points: Vec<_> = continuous.filter_map(|peak| {
            let pulse = (peak.frame - anchor.frame) / period;
            let beat = pulse.round();
            ((pulse - beat).abs() <= 0.18 && peak.weight >= 0.30).then_some((beat, peak))
        }).collect();
        if points.len() < 3 {
            return None;
        }
        let count = points.len() as f64;
        let mean_beat = points.iter().map(|(beat, _)| beat).sum::<f64>() / count;
        let mean_frame = points.iter().map(|(_, peak)| peak.frame).sum::<f64>() / count;
        let scale = points.iter().map(|(beat, _)| (beat - mean_beat).powi(2)).sum::<f64>();
        // 校正一秒取樣一次的速度候選和 onset 幀造成的誤差，才可以往後推算相位。
        let fitted = points.iter().map(|(beat, peak)| (beat - mean_beat) * (peak.frame - mean_frame)).sum::<f64>() / scale;
        if !fitted.is_finite() || (fitted / period).log2().abs() > 0.10 {
            return None;
        }
        let (low, high) = points.iter().fold((f64::INFINITY, 0.0_f64), |(low, high), (_, peak)| {
            (low.min(peak.brightness), high.max(peak.brightness))
        });
        let timbre = (high - low <= TIMBRE_MARGIN).then_some((low + high) / 2.0);
        Some(Self { origin: mean_frame - fitted * mean_beat, period: fitted, timbre })
    }

    fn is_supported_by(&self, peaks: &[Peak]) -> bool {
        let (on_beat, total) = peaks.iter().fold((0.0, 0.0), |(on_beat, total), peak| {
            // 分析幀落在起音前後可能有一兩格誤差，超過這個距離就不沿用原拍。
            let matches = self.error(peak.frame) <= PHASE_MARGIN;
            (on_beat + if matches { peak.energy } else { 0.0 }, total + peak.energy)
        });
        peaks.len() >= 3 && on_beat > 0.60 * total
    }

    fn phase(&self, peaks: &[Peak]) -> Option<f64> {
        let half = self.period / 2.0;
        let (sine, cosine, energy) = peaks.iter().fold((0.0_f64, 0.0_f64, 0.0), |(sine, cosine, energy), peak| {
            let cycles = ((peak.frame - self.origin) / half).fract();
            let (s, c) = (cycles * std::f64::consts::TAU).sin_cos();
            (sine + peak.energy * s, cosine + peak.energy * c, energy + peak.energy)
        });
        (peaks.len() >= 3 && sine.hypot(cosine) > 0.60 * energy)
            .then(|| sine.atan2(cosine) / std::f64::consts::TAU)
    }

    fn phase_near(&self, peaks: &[Peak], center: usize, hop: usize) -> Option<f64> {
        let from = center.saturating_sub(hop) as f64;
        let to = (center + hop) as f64;
        let start = peaks.partition_point(|peak| peak.frame < from);
        let end = peaks.partition_point(|peak| peak.frame < to);
        self.phase(&peaks[start..end])
    }

    fn phases_near(&self, windows: &[AccentWindow], first_center: usize, hop: usize) -> Vec<Option<f64>> {
        windows.iter().enumerate().map(|(i, (_, _, peaks))| {
            // 用兩秒的起音找分界，免得四秒的速度窗把分界兩邊混在一起。
            self.phase_near(peaks, first_center + i * hop, hop)
        }).collect()
    }

    fn phase_is_discontinuous(&self, phases: &[Option<f64>]) -> bool {
        // 相位能用一條連續曲線解釋時，掠過原拍只表示兩個拍格暫時相遇。
        // 相位曲線的平均誤差超過半個分析幀時，再找能分開解釋的區間。
        self.phase_fit(phases.iter().copied()).is_some_and(|fit| fit.residual > 0.5)
    }

    /// 粗估選到同一倍速時，已連續支持原拍的區間要獨立判斷。
    /// 正拍短暫變弱仍可用共同的半拍相位連接，避免從一個弱窗切斷。
    fn phase_regions(&self, phases: &[Option<f64>]) -> Vec<std::ops::Range<usize>> {
        if !self.phase_is_discontinuous(phases) {
            return std::iter::once(0..phases.len()).collect();
        }
        let mut boundaries = vec![0];
        let mut start = 0;
        for end in 0..=phases.len() {
            if phases.get(end).copied().flatten().is_some_and(|phase| phase.abs() * self.period / 2.0 <= 1.0) {
                continue;
            }
            if end - start >= 4 {
                if start > *boundaries.last().unwrap() {
                    boundaries.push(start);
                }
                boundaries.push(end);
            }
            start = end + 1;
        }
        if *boundaries.last().unwrap() < phases.len() {
            boundaries.push(phases.len());
        }
        boundaries.windows(2).map(|pair| pair[0]..pair[1]).collect()
    }

    /// 用半拍的相位比較。正拍變弱會改變兩組起音的音量，相位卻一樣；
    /// 移相或變速時，兩組起音會一起偏離原拍格。
    fn phase_fit(&self, phases: impl Iterator<Item = Option<f64>>) -> Option<PhaseFit> {
        let half = self.period / 2.0;
        let mut unwrapped_phases: Vec<(f64, f64)> = Vec::new();
        for (i, phase) in phases.enumerate() {
            if let Some(cycle) = phase {
                let unwrapped = unwrapped_phases.last().map_or(cycle, |&(_, last)| cycle + (last - cycle).round());
                unwrapped_phases.push((i as f64, unwrapped));
            }
        }
        let phases = unwrapped_phases;
        if phases.len() < 4 {
            return None;
        }
        let count = phases.len() as f64;
        let mean_time = phases.iter().map(|(time, _)| time).sum::<f64>() / count;
        let mean_phase = phases.iter().map(|(_, phase)| phase).sum::<f64>() / count;
        let time_variance = phases.iter().map(|(time, _)| (time - mean_time).powi(2)).sum::<f64>();
        let mean_square = time_variance / count;
        let skew = phases.iter().map(|(time, _)| (time - mean_time).powi(3)).sum::<f64>() / time_variance;
        // 速度逐步變快時，相位的偏離也會逐步變大。先把二次項對齊，
        // 才不會把平滑的加速曲線當成起音抖動。
        let square = |time: f64| {
            let x = time - mean_time;
            x * x - mean_square - skew * x
        };
        let slope = phases.iter().map(|(time, phase)| (time - mean_time) * (phase - mean_phase)).sum::<f64>()
            / time_variance;
        let bend = phases.iter().map(|(time, phase)| square(*time) * (phase - mean_phase)).sum::<f64>()
            / phases.iter().map(|(time, _)| square(*time).powi(2)).sum::<f64>();
        let predict = |time| mean_phase + slope * (time - mean_time) + bend * square(time);
        let noise = (phases.iter().map(|(time, phase)| {
            (phase - predict(*time)).powi(2)
        }).sum::<f64>() / count).sqrt();
        let (low, high) = phases.iter().map(|(time, _)| predict(*time)).fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(low, high), phase| (low.min(phase), high.max(phase)),
        );
        Some(PhaseFit {
            offset: (mean_phase - mean_phase.round()).abs() * half,
            drift: (high - low) * half,
            residual: noise * half,
        })
    }
}

/// 試每個起音當拍點，找出同時對得上重拍、且空拍最少的速度。
fn accent_agreement(peaks: &[Peak], from: f64, length: f64, period: f64, subdivision: Subdivision) -> f64 {
    if peaks.len() < 3 {
        return 0.0;
    }
    let pulses = length / period;
    let total = peaks.iter().map(|peak| peak.weight).sum::<f64>();
    let mut occupied = vec![0.0_f64; pulses.ceil() as usize + 2];
    let check_subdivision = !matches!(subdivision, Subdivision::Unchecked);
    let mut attacks = if check_subdivision { vec![(0.0_f64, 0.0_f64); occupied.len()] } else { Vec::new() };
    peaks.iter().map(|anchor| {
        occupied.fill(0.0);
        attacks.fill((0.0, 0.0));
        let phase = ((anchor.frame - from) / period).fract();
        for peak in peaks {
            let pulse = (peak.frame - from) / period + 1.0 - phase;
            let index = pulse.round();
            let close = (1.0 - (pulse - index).abs() / 0.18).max(0.0);
            occupied[index as usize] = occupied[index as usize].max(peak.weight * close);
            if check_subdivision {
                let attack = &mut attacks[index as usize];
                let energy = peak.energy * close;
                if energy > attack.0 {
                    *attack = (energy, energy * peak.brightness);
                }
            }
        }
        let matched: f64 = occupied.iter().sum();
        // 去掉窗邊可能被裁到的拍，再比較交替的兩組。固定出現在同一組的弱起音較像細分拍。
        let imbalance = subdivision_imbalance(&attacks, subdivision);
        0.58 * matched / total + 0.42 * (matched / pulses).min(1.0) - 0.35 * imbalance
    }).fold(0.0, f64::max)
}

fn subdivision_imbalance(attacks: &[(f64, f64)], subdivision: Subdivision) -> f64 {
    if matches!(subdivision, Subdivision::Unchecked) {
        return 0.0;
    }
    let (pairs, _) = attacks[1..attacks.len() - 1].as_chunks::<2>();
    let ([even, odd], [even_timbre, odd_timbre]) = pairs.iter().fold(
        ([0.0, 0.0], [0.0, 0.0]),
        |([even, odd], [even_timbre, odd_timbre]), [first, second]| {
            ([even + first.0, odd + second.0], [even_timbre + first.1, odd_timbre + second.1])
        },
    );
    if let Subdivision::FamiliarTimbre(earlier) = subdivision {
        let strong = if even >= odd {
            even_timbre / (even + f64::EPSILON)
        } else {
            odd_timbre / (odd + f64::EPSILON)
        };
        if (strong - earlier).abs() > TIMBRE_MARGIN {
            return 0.0;
        }
    }
    (even - odd).abs() / (even + odd + f64::EPSILON)
}

fn is_steady(curve: &[f64]) -> bool {
    let slowest = curve.iter().copied().fold(f64::INFINITY, f64::min);
    curve.iter().all(|bpm| *bpm <= slowest * STEADY)
}

/// 抵銷歌曲的大小聲：每一格除以前後共 4 秒的平均強度。
///
/// 前奏只有輕輕的鋼琴、之後鼓才進來的歌，前奏的起音不到後面的五分之一，不處理就幾乎沒有份量。
fn level(envelope: &[f64], frames_per_second: f64) -> Vec<f64> {
    let half = ((2.0 * frames_per_second) as usize).max(1);
    let peak = envelope.iter().copied().fold(0.0, f64::max);
    let mut sums = vec![0.0; envelope.len() + 1];
    for (i, value) in envelope.iter().enumerate() {
        sums[i + 1] = sums[i] + value * value;
    }
    let strength = |i: usize| {
        let (from, to) = (i.saturating_sub(half), (i + half).min(envelope.len()));
        ((sums[to] - sums[from]).max(0.0) / (to - from) as f64).sqrt()
    };
    // 幾乎無聲的地方只有雜訊，不能放大到和音樂一樣。
    envelope.iter().enumerate().map(|(i, value)| value / (strength(i) + 0.01 * peak + 1e-12)).collect()
}

/// 每一秒前後共 8 秒的自相關，換算成各種速度的吻合程度。
struct Local {
    frames_per_minute: f64,
    /// 相鄰兩個時刻隔幾格。
    hop: usize,
    /// 候選的速度，由慢到快，照 log 等距排列。
    tempos: Vec<f64>,
    /// 每個時刻各種速度的吻合程度，完全吻合是 1。
    matches: Vec<Vec<f64>>,
    /// 同上，但先抵銷大小聲，並且連續幾拍都要吻合。差一點點的速度分得比較清楚，卻看不出八度。
    details: Vec<Vec<f64>>,
}

impl Local {
    /// 一個八度分成幾種速度。一格約 1.5%，遠小於拍點追蹤容許的誤差。
    const STEPS: f64 = 48.0;

    fn new(envelope: &[f64], frames_per_second: f64, wanted: impl Fn(f64) -> bool) -> Self {
        const HALF: f64 = 4.0;
        let frames_per_minute = frames_per_second * 60.0;
        let count = ((FASTEST / SLOWEST).log2() * Self::STEPS) as i32;
        let tempos = (0..=count).map(|step| SLOWEST * (f64::from(step) / Self::STEPS).exp2());
        let tempos: Vec<f64> = tempos.filter(|bpm| wanted(*bpm)).collect();
        let half = (HALF * frames_per_second) as usize;
        let hop = (frames_per_second.round() as usize).max(1);
        let measure = |envelope: &[f64], beats: usize| -> Vec<Vec<f64>> {
            // 拍距很少剛好是整數格，先抹開一點，鼓點才不會落在兩格之間而看起來對不上。
            let at = |i: usize, offset: isize| i.checked_add_signed(offset).and_then(|i| envelope.get(i)).unwrap_or(&0.0);
            let smooth: Vec<f64> = (0..envelope.len())
                .map(|i| at(i, -2) + at(i, 2) + 2.0 * (at(i, -1) + at(i, 1)) + 3.0 * at(i, 0))
                .collect();
            let farthest = tempos.first().map_or(0, |bpm| (beats as f64 * frames_per_minute / bpm).ceil() as usize + 1);
            let centers = (0..envelope.len()).step_by(hop);
            centers.map(|center| {
                let known = correlation(&smooth[center.saturating_sub(half)..(center + half).min(smooth.len())], farthest);
                let at = |lag: f64| {
                    let (low, part) = (lag as usize, lag.fract());
                    known[low] * (1.0 - part) + known[low + 1] * part
                };
                let average = |bpm: &f64| {
                    (1..=beats).map(|beat| at(beat as f64 * frames_per_minute / bpm)).sum::<f64>() / beats as f64
                };
                tempos.iter().map(average).collect()
            }).collect()
        };
        let matches = measure(envelope, 1);
        let details = measure(&level(envelope, frames_per_second), 4);
        Self { frames_per_minute, hop, matches, details, tempos }
    }

    /// 用動態規劃選出整條速度曲線，每個時刻一個 BPM。改變越多扣越多分，
    /// 零星幾秒的雜訊或切分音因此不會讓速度跳來跳去。prior 是各種速度的倍率與扣分。
    fn curve(&self, prior: impl Fn(f64) -> (f64, f64)) -> Vec<f64> {
        let priors: Vec<_> = self.tempos.iter().map(|bpm| prior(*bpm)).collect();
        self.path(&self.matches, None, |_, i, value| value * priors[i].0 - priors[i].1)
    }

    /// 在 rough 附近重新找一次，八度維持不變。
    fn refine(&self, rough: &[f64]) -> Vec<f64> {
        /// 最多離 rough 幾個八度，遠小於會誤認成別種節奏的 1.5 倍。
        const REACH: f64 = 0.25;
        self.path(&self.details, None, |time, i, value| {
            if (self.tempos[i] / rough[time]).log2().abs() <= REACH { value } else { -1.0 }
        })
    }

    /// 分數總和最高的一條曲線。score 由時刻、第幾種速度與吻合程度算出分數。
    fn path(&self, matches: &[Vec<f64>], jump_cost: Option<f64>, score: impl Fn(usize, usize, f64) -> f64) -> Vec<f64> {
        /// 速度改變一個八度扣的分數；每個時刻完全吻合是 1 分。
        const CHANGE: f64 = 2.5;
        let cost = CHANGE / Self::STEPS;
        let count = self.tempos.len();
        if count == 0 {
            return Vec::new();
        }
        let mut totals = vec![0.0_f64; count];
        let mut origins: Vec<Vec<usize>> = Vec::with_capacity(matches.len());
        for (time, matches) in matches.iter().enumerate() {
            // 短窗有重拍佐證時，可以直接換速，代價不必比逐步加速還高。
            let jump = jump_cost.and_then(|cost| {
                totals.iter().copied().enumerate().max_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(index, score)| (index, score - cost))
            });
            // 扣分和距離成正比，往兩個方向各掃一次就能找出每種速度最好的來源。
            let mut from: Vec<usize> = (0..count).collect();
            let mut pass = |to: usize, other: usize| {
                if totals[other] - cost > totals[to] {
                    (totals[to], from[to]) = (totals[other] - cost, from[other]);
                }
            };
            (1..count).for_each(|i| pass(i, i - 1));
            (1..count).rev().for_each(|i| pass(i - 1, i));
            for (i, (total, value)) in totals.iter_mut().zip(matches).enumerate() {
                if let Some((index, score)) = jump.filter(|(_, score)| score > total) {
                    (*total, from[i]) = (score, index);
                }
                *total += score(time, i, *value);
            }
            origins.push(from);
        }
        let mut place = (0..count).max_by(|&a, &b| totals[a].total_cmp(&totals[b])).unwrap_or(0);
        let mut curve = vec![0.0; origins.len()];
        for (bpm, from) in curve.iter_mut().zip(&origins).rev() {
            *bpm = self.tempos[place];
            place = from[place];
        }
        curve
    }

    /// 速度曲線換成每一格的拍距，兩個時刻之間平順過渡。
    fn periods(&self, curve: &[f64], length: usize) -> Vec<f64> {
        let period = |i: usize| {
            let (index, part) = (i / self.hop, (i % self.hop) as f64 / self.hop as f64);
            let next = curve.get(index + 1).unwrap_or(&curve[index]);
            self.frames_per_minute / (curve[index] * (1.0 - part) + next * part)
        };
        (0..length).map(period).collect()
    }
}

/// 0 到 farthest 格的自相關，完全吻合是 1。重疊的部分越短加權越多，慢的速度才不吃虧。
fn correlation(window: &[f64], farthest: usize) -> Vec<f64> {
    let mean = window.iter().sum::<f64>() / window.len() as f64;
    let centered: Vec<f64> = window.iter().map(|value| value - mean).collect();
    let energy = centered.iter().map(|value| value * value).sum::<f64>();
    (0..=farthest)
        .map(|lag| {
            if energy <= 0.0 || lag * 2 > centered.len() {
                return 0.0;
            }
            let sum = centered.iter().zip(&centered[lag..]).map(|(left, right)| left * right).sum::<f64>();
            sum / energy * centered.len() as f64 / (centered.len() - lag) as f64
        })
        .collect()
}

/// 以相鄰拍點距離為轉移成本，在 onset 強度序列中追蹤拍點索引。整首都用同一個拍距。
pub fn track(envelope: &[f64], period: f64, tightness: f64) -> Result<Vec<usize>, &'static str> {
    if !period.is_finite() || period < 2.0 {
        return Err("拍點追蹤需要有效的拍距與緊密度");
    }
    track_varying(envelope, &vec![period; envelope.len()], tightness)
}

/// 同 [`track`]，但每一格用自己的拍距（見 [`follow`]）。
pub fn track_varying(envelope: &[f64], periods: &[f64], tightness: f64) -> Result<Vec<usize>, &'static str> {
    track_periods(envelope, periods, tightness, false)
}

pub(crate) fn track_periods(
    envelope: &[f64],
    periods: &[f64],
    tightness: f64,
    abrupt: bool,
) -> Result<Vec<usize>, &'static str> {
    let valid = |period: &f64| period.is_finite() && *period >= 2.0;
    if periods.len() != envelope.len() || !periods.iter().all(valid) || !tightness.is_finite() || tightness < 0.0 {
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
    let mut known = (0.0, 0.0);
    let (mut nearest, mut farthest, mut penalties) = (0, 0, Vec::new());

    let mut scores = Vec::with_capacity(envelope.len());
    let mut previous = vec![None; envelope.len()];
    for (i, value) in envelope.iter().enumerate() {
        let local = (value / peak) / divisor;
        let mut best = f64::NEG_INFINITY;
        let period = periods[i];
        // 換速前跨過來的一拍可能還在舊速度上。只在拍距於一拍內變動很大時，
        // 才讓追蹤器同時接受新舊拍距，避免過渡處加拍或漏拍。
        let incoming = if abrupt {
            let earlier = periods[i.saturating_sub(period.round() as usize)];
            if period.max(earlier) > 1.15 * period.min(earlier) { earlier } else { period }
        } else {
            period
        };
        if (period, incoming) != known {
            // 速度沒變就沿用上一格算好的扣分。
            known = (period, incoming);
            nearest = (period.min(incoming) / 2.0).round_ties_even() as usize;
            farthest = (2.0 * period.max(incoming)).round_ties_even() as usize;
            penalties.clear();
            let lags = nearest..=farthest.min(envelope.len() - 1);
            penalties.extend(lags.map(|lag| {
                let current = (lag as f64 / period).ln().powi(2);
                let error = if incoming == period { current } else { current.min((lag as f64 / incoming).ln().powi(2)) };
                -tightness * error
            }));
        }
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

    let start = periods[0].round_ties_even() as usize;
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
