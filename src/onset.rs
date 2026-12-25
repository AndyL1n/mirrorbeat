use std::f64::consts::TAU;

pub const SAMPLE_RATE: u32 = 22_050;
pub const HOP: usize = 512;
const WINDOW: usize = 2048;
const BANDS: usize = 64;

/// 以正向 mel 頻譜差分計算 onset 強度，與既有 Python 分析器使用相同的取樣參數。
pub fn envelope(samples: &[f32]) -> Result<Vec<f64>, &'static str> {
    if samples.is_empty() || samples.iter().any(|sample| !sample.is_finite()) {
        return Err("音訊波形須包含有限樣本");
    }
    let window: Vec<_> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (TAU * i as f64 / WINDOW as f64).cos())
        .collect();
    let roots: Vec<_> = (0..WINDOW / 2)
        .map(|i| {
            let (sine, cosine) = (-TAU * i as f64 / WINDOW as f64).sin_cos();
            (cosine, sine)
        })
        .collect();
    let banks = filter_bank();
    let mut bins = vec![(0.0, 0.0); WINDOW];
    let mut previous = [0.0; BANDS];
    let mut flux = Vec::with_capacity(samples.len() / HOP + 1);
    for center in (0..=samples.len()).step_by(HOP) {
        for (i, weight) in window.iter().enumerate() {
            let offset = center as isize + i as isize - (WINDOW / 2) as isize;
            let index = reflect(offset, samples.len());
            let reversed = i.reverse_bits() >> (usize::BITS - WINDOW.ilog2());
            bins[reversed] = (f64::from(samples[index]) * weight, 0.0);
        }
        spectrum(&mut bins, &roots);
        for bin in &mut bins[..=WINDOW / 2] {
            bin.0 = bin.0.hypot(bin.1);
        }
        let mut sum = 0.0;
        for (band, weights) in banks.iter().enumerate() {
            let energy = weights.iter().map(|(bin, weight)| bins[*bin].0 * weight).sum::<f64>();
            let value = 10.0 * energy.max(1e-10).log10();
            sum += (value - previous[band]).max(0.0);
            previous[band] = value;
        }
        flux.push(if center == 0 { 0.0 } else { sum / BANDS as f64 });
    }

    let mut onset: Vec<_> = (0..flux.len())
        .map(|i| {
            let window = &flux[i.saturating_sub(8)..(i + 8).min(flux.len())];
            (flux[i] - window.iter().sum::<f64>() / 16.0).max(0.0)
        })
        .collect();
    let peak = onset.iter().copied().fold(0.0, f64::max);
    if peak > 0.0 {
        for value in &mut onset {
            *value /= peak;
        }
    }
    Ok(onset)
}

fn reflect(index: isize, length: usize) -> usize {
    if length == 1 {
        return 0;
    }
    let edge = length as isize - 1;
    let wrapped = index.rem_euclid(2 * edge);
    wrapped.min(2 * edge - wrapped) as usize
}

fn spectrum(bins: &mut [(f64, f64)], roots: &[(f64, f64)]) {
    let mut size = 2;
    while size <= WINDOW {
        let half = size / 2;
        for group in bins.chunks_exact_mut(size) {
            let (left, right) = group.split_at_mut(half);
            for (i, (a, b)) in left.iter_mut().zip(right).enumerate() {
                let (c, s) = roots[i * WINDOW / size];
                let (re, im) = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                *b = (a.0 - re, a.1 - im);
                *a = (a.0 + re, a.1 + im);
            }
        }
        size *= 2;
    }
}

fn filter_bank() -> Vec<Vec<(usize, f64)>> {
    let max_mel = 2595.0 * (1.0 + f64::from(SAMPLE_RATE) / 1400.0).log10();
    let edges: Vec<_> = (0..BANDS + 2)
        .map(|i| 700.0 * (10.0_f64.powf(max_mel * i as f64 / (BANDS + 1) as f64 / 2595.0) - 1.0))
        .collect();
    edges
        .windows(3)
        .map(|edges| {
            let (low, center, high) = (edges[0], edges[1], edges[2]);
            (0..=WINDOW / 2).filter_map(|i| {
                let hz = i as f64 * f64::from(SAMPLE_RATE) / WINDOW as f64;
                let weight = ((hz - low) / (center - low)).min((high - hz) / (high - center));
                (weight > 0.0).then(|| (i, weight * 2.0 / (high - low)))
            }).collect()
        })
        .collect()
}
