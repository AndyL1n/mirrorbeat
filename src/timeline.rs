use crate::planner::Span;

pub struct Timeline<'a> {
    spans: &'a [Span],
}

#[derive(Debug, PartialEq)]
pub struct Frame {
    pub time: f64,
    pub photo: usize,
}

impl<'a> Timeline<'a> {
    pub fn new(spans: &'a [Span]) -> Result<Self, &'static str> {
        if spans.first().map(|span| span.start) != Some(0.0)
            || spans
                .iter()
                .any(|span| !span.end.is_finite() || span.end <= span.start)
            || spans.windows(2).any(|pair| pair[0].end != pair[1].start)
        {
            return Err("排程須從零秒起始，且所有段落連續");
        }
        Ok(Self { spans })
    }

    pub fn duration(&self) -> f64 {
        self.spans[self.spans.len() - 1].end
    }

    pub fn photo_at(&self, time: f64) -> usize {
        self.spans
            .partition_point(|span| span.start <= time + 1e-6)
            .saturating_sub(1)
    }

    pub fn frame_count(&self, fps: u32) -> Result<u64, &'static str> {
        if fps == 0 {
            return Err("影格率必須為正數");
        }
        let fps = f64::from(fps);
        // 沿用 Python 逐格輸出的取整，讓預覽與輸出在切點顯示同一張照片。
        let count = (self.duration() * fps).round_ties_even().max(1.0);
        if count >= u64::MAX as f64 {
            return Err("影格總數超出可用範圍");
        }
        Ok(count as u64)
    }

    pub fn frames(&self, fps: u32) -> Result<impl Iterator<Item = Frame> + '_, &'static str> {
        let count = self.frame_count(fps)?;
        let fps = f64::from(fps);
        Ok((0..count).map(move |frame| {
            let time = frame as f64 / fps;
            Frame {
                time,
                photo: self.photo_at(time),
            }
        }))
    }
}
