#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub spans: Vec<Span>,
    pub notice: Option<String>,
}

pub struct Schedule<'a> {
    pub duration: f64,
    pub photos: usize,
    pub beats_per_photo: u32,
    /// 空陣列或值為 0 時，採用每張的預設拍數。
    pub holds: &'a [u32],
    pub fill_audio: bool,
}

impl Schedule<'_> {
    fn validate(&self) -> Result<(), &'static str> {
        if self.photos == 0 {
            return Err("沒有照片");
        }
        if !self.duration.is_finite() || self.duration <= 0.0 {
            return Err("音樂長度必須是有限的正數");
        }
        if !self.holds.is_empty() && self.holds.len() != self.photos {
            return Err("個別拍數的數量必須等於照片張數");
        }
        Ok(())
    }

    fn holds(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.photos).map(|index| match self.holds.get(index) {
            Some(&hold) if hold > 0 => hold,
            _ => self.beats_per_photo.max(1),
        })
    }

    fn finish(&self, mut spans: Vec<Span>, notice: Option<String>) -> Result<Plan, &'static str> {
        spans[0].start = 0.0; // 保留前奏，第一張從零秒顯示。
        let last = spans.last_mut().expect("排程至少有一張照片");
        if self.fill_audio || last.end > self.duration {
            last.end = self.duration;
        }
        if spans
            .iter()
            .any(|span| !span.end.is_finite() || span.end <= span.start)
        {
            return Err("切點超出音樂長度，或畫面長度不足");
        }
        Ok(Plan { spans, notice })
    }
}

pub fn align_to_beats(
    schedule: &Schedule<'_>,
    beats: &[f64],
    offset: isize,
    fit: bool,
) -> Result<Plan, &'static str> {
    schedule.validate()?;
    let start = if offset < 0 {
        beats.len().saturating_sub(offset.unsigned_abs())
    } else {
        (offset as usize).min(beats.len())
    };
    let grid = &beats[start..];
    if grid.len() < 2 {
        return Err("偵測不到足夠的拍點");
    }
    if grid.iter().any(|beat| !beat.is_finite() || *beat < 0.0)
        || grid.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err("拍點須為非負有限數字，並依時間遞增");
    }

    let last = grid.len() - 1;
    let indices: Vec<usize> = if fit && schedule.photos > last {
        (0..=last).collect()
    } else if fit {
        proportional_cuts(schedule, last)
    } else {
        std::iter::once(0)
            .chain(schedule.holds().scan(0_u128, |total, hold| {
                *total += u128::from(hold);
                (*total <= last as u128).then_some(*total as usize)
            }))
            .collect()
    };
    if indices.len() < 2 {
        return Err("拍點太少，連一張照片都放不下。請減少「每張幾拍」或「略過前幾拍」");
    }
    let count = indices.len() - 1;
    let notice = (count < schedule.photos).then(|| {
        // 已經鋪滿的話，每張早就只剩一拍了。
        let advice = if fit { "把音樂拉長或減少照片" } else { "減少「每張幾拍」或勾選「鋪滿整首」" };
        format!("警告: 拍點只夠切 {count} 段，但有 {} 張照片。請{advice}", schedule.photos)
    });
    let spans = indices
        .windows(2)
        .map(|pair| Span {
            start: grid[pair[0]],
            end: grid[pair[1]],
        })
        .collect();
    schedule.finish(spans, notice)
}

fn proportional_cuts(schedule: &Schedule<'_>, last: usize) -> Vec<usize> {
    let total: u128 = schedule.holds().map(u128::from).sum();
    let mut accumulated = 0_u128;
    let mut cuts = vec![0];
    for hold in schedule.holds() {
        accumulated += u128::from(hold);
        // 與現行 Python 一樣，正好半拍時取最近的偶數拍。
        let index = ((accumulated * last as u128) as f64 / total as f64).round_ties_even() as usize;
        cuts.push(index.max(cuts[cuts.len() - 1] + 1));
    }
    // 一前一後各走一次，每張至少留一拍，最後一個切點仍是最後一拍。
    for (index, cut) in cuts.iter_mut().enumerate().rev() {
        *cut = (*cut).min(last - (schedule.photos - index));
    }
    cuts
}

pub fn uniform(
    schedule: &Schedule<'_>,
    bpm: Option<f64>,
    step: Option<f64>,
    offset: f64,
) -> Result<Plan, &'static str> {
    schedule.validate()?;
    let base = f64::from(schedule.beats_per_photo.max(1));
    let step = match step {
        Some(value) if value.is_finite() => value.max(0.05),
        Some(_) => return Err("每張秒數必須是有限的數字"),
        None => {
            let bpm = bpm
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or("需要正數 BPM 或每張秒數")?;
            (60.0 / bpm * base).max(0.05)
        }
    };
    if !offset.is_finite() {
        return Err("略過秒數必須是有限的數字");
    }
    let offset = offset.max(0.0);
    let mut spans = Vec::new();
    spans
        .try_reserve_exact(schedule.photos)
        .map_err(|_| "照片張數過多")?;
    let mut accumulated = 0.0;
    let mut start = offset;
    for hold in schedule.holds() {
        accumulated += f64::from(hold) / base;
        let end = offset + accumulated * step;
        spans.push(Span { start, end });
        start = end;
    }
    let total = start;
    let duration = schedule.duration;
    let photos = schedule.photos;
    let notice = if total < duration - 0.05 && !schedule.fill_audio {
        Some(format!(
            "提示: {photos} 張共 {total:.2} 秒，音樂有 {duration:.2} 秒"
        ))
    } else if total > duration + 0.05 {
        Some(format!(
            "警告: {photos} 張共 {total:.2} 秒，超過音樂長度 {duration:.2} 秒"
        ))
    } else {
        None
    };
    schedule.finish(spans, notice)
}
