//! 節拍動態效果：依時間算出這一刻要畫什麼，再合成畫面。
//! 即時預覽和正式輸出共用同一份程式，看到的就是輸出的樣子。

use crate::{alignment::Size, planner::Span, timeline::Timeline};

/// 閃光最快每秒 3 次以下，避免對光敏感的觀眾造成不適（WCAG 2.3.1）。
pub const FLASH_GAP: f64 = 0.34;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Beat,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    None,
    Fade,
    Slide,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    /// 放大與閃光的開關。
    pub on: bool,
    /// 放大的百分比。
    pub zoom: f64,
    /// 閃光強度的百分比。
    pub flash: f64,
    pub trigger: Trigger,
    /// 轉場的開關，和放大、閃光分開；關掉時種類與長度都留著。
    pub transition_on: bool,
    pub transition: Transition,
    pub transition_seconds: f64,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            on: false,
            zoom: 4.0,
            flash: 0.0,
            trigger: Trigger::Beat,
            transition_on: false,
            transition: Transition::None,
            transition_seconds: 0.15,
        }
    }
}

impl Effects {
    /// 開關打開而且真的有東西要做，才需要逐格合成。
    pub fn is_active(&self) -> bool {
        self.has_hits() || self.has_transition()
    }

    /// 踩到拍點時會放大或閃光。
    pub fn has_hits(&self) -> bool {
        self.on && (self.zoom > 0.0 || self.flash > 0.0)
    }

    pub fn has_transition(&self) -> bool {
        self.transition_on && self.transition != Transition::None
    }
}

/// 一個時刻的畫面組成。沒有效果時畫面就是照片那格本身，不重新取樣。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub photo: usize,
    /// 轉場中的前一張與進度（0 到 1）。
    pub previous: Option<(usize, f64)>,
    pub zoom: f64,
    pub flash: f64,
}

impl Moment {
    pub fn is_plain(&self) -> bool {
        self.previous.is_none() && self.zoom <= 1.0005 && self.flash <= 0.004
    }
}

pub struct Motion<'a> {
    timeline: Timeline<'a>,
    spans: &'a [Span],
    effects: Effects,
    hits: Vec<f64>,
    flashes: Vec<f64>,
}

impl<'a> Motion<'a> {
    pub fn new(spans: &'a [Span], beats: &[f64], effects: Effects) -> Result<Self, &'static str> {
        let timeline = Timeline::new(spans)?;
        let total = timeline.duration();
        let inside = |time: &f64| (0.0..total).contains(time);
        let hits: Vec<f64> = match effects.trigger {
            Trigger::Cut => spans[1..].iter().map(|span| span.start).filter(inside).collect(),
            Trigger::Beat => beats.iter().copied().filter(inside).collect(),
        };
        let mut flashes: Vec<f64> = Vec::new();
        for &hit in &hits {
            if flashes.last().is_none_or(|last| hit - last >= FLASH_GAP) {
                flashes.push(hit);
            }
        }
        Ok(Self {
            timeline,
            spans,
            effects,
            hits,
            flashes,
        })
    }

    pub fn duration(&self) -> f64 {
        self.timeline.duration()
    }

    pub fn frame_count(&self, fps: u32) -> Result<u64, &'static str> {
        self.timeline.frame_count(fps)
    }

    pub fn at(&self, time: f64) -> Moment {
        let photo = self.timeline.photo_at(time);
        let mut moment = Moment {
            photo,
            previous: None,
            zoom: 1.0,
            flash: 0.0,
        };
        if self.effects.has_transition() && photo > 0 {
            let span = &self.spans[photo];
            let length = self.effects.transition_seconds.min((span.end - span.start) / 2.0);
            if length > 0.0 && time - span.start < length {
                moment.previous = Some((photo - 1, ((time - span.start) / length).max(0.0)));
            }
        }
        if !self.effects.on {
            return moment;
        }
        moment.zoom += self.effects.zoom / 100.0 * decay(&self.hits, time, 0.12);
        moment.flash = self.effects.flash / 100.0 * decay(&self.flashes, time, 0.08);
        moment
    }

    /// 合成一格。center 是放大的中心（主體圓心），主體才不會跟著跑掉。
    pub fn compose(
        &self,
        moment: &Moment,
        current: &[u8],
        previous: Option<&[u8]>,
        canvas: Size,
        center: (f64, f64),
    ) -> Vec<u8> {
        let mut output = match (moment.previous, previous) {
            (Some((_, mix)), Some(previous)) if mix < 1.0 => {
                if self.effects.transition == Transition::Slide {
                    slide(current, previous, canvas, mix)
                } else {
                    let mix = mix as f32;
                    current
                        .iter()
                        .zip(previous)
                        .map(|(&new, &old)| {
                            (f32::from(new) * mix + f32::from(old) * (1.0 - mix)).round_ties_even() as u8
                        })
                        .collect()
                }
            }
            _ => current.to_vec(),
        };
        if moment.zoom > 1.0005 {
            output = magnify(&output, canvas, moment.zoom, center);
        }
        if moment.flash > 0.004 {
            let table: [u8; 256] = std::array::from_fn(|value| {
                (value as f64 * (1.0 - moment.flash) + 255.0 * moment.flash).round_ties_even() as u8
            });
            for value in &mut output {
                *value = table[usize::from(*value)];
            }
        }
        output
    }
}

fn decay(hits: &[f64], time: f64, tau: f64) -> f64 {
    let next = hits.partition_point(|&hit| hit <= time + 1e-6);
    if next == 0 {
        return 0.0;
    }
    let value = (-(time - hits[next - 1]) / tau).exp();
    if value > 0.02 {
        value
    } else {
        0.0
    }
}

/// 新照片由右側推入，先快後慢。
fn slide(current: &[u8], previous: &[u8], canvas: Size, mix: f64) -> Vec<u8> {
    let width = canvas.width as usize;
    let eased = 1.0 - (1.0 - mix).powi(3);
    let split = ((width as f64 * eased).round_ties_even() as usize).min(width) * 3;
    let stride = width * 3;
    let mut output = Vec::with_capacity(current.len());
    for (new, old) in current.chunks_exact(stride).zip(previous.chunks_exact(stride)) {
        output.extend_from_slice(&old[split..]);
        output.extend_from_slice(&new[..split]);
    }
    output
}

/// 以 center 為中心放大，雙線性取樣、邊緣延伸。
fn magnify(source: &[u8], canvas: Size, zoom: f64, center: (f64, f64)) -> Vec<u8> {
    let axis = |length: u32, center: f64| -> Vec<(usize, usize, u32)> {
        let last = length as i64 - 1;
        (0..length)
            .map(|position| {
                let from = (f64::from(position) - center * (1.0 - zoom)) / zoom;
                let base = from.floor();
                let near = (base as i64).clamp(0, last) as usize;
                let far = (base as i64 + 1).clamp(0, last) as usize;
                (near, far, ((from - base) * 256.0).round() as u32)
            })
            .collect()
    };
    let stride = canvas.width as usize * 3;
    let columns = axis(canvas.width, center.0);
    let rows = axis(canvas.height, center.1);
    let mut output = vec![0; source.len()];
    for (line, (top, bottom, down)) in output.chunks_exact_mut(stride).zip(rows) {
        let top = &source[top * stride..][..stride];
        let bottom = &source[bottom * stride..][..stride];
        for (pixel, &(left, right, across)) in line.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let row = |row: &[u8]| {
                    u32::from(row[left * 3 + channel]) * (256 - across) + u32::from(row[right * 3 + channel]) * across
                };
                *value = ((row(top) * (256 - down) + row(bottom) * down + (1 << 15)) >> 16) as u8;
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(count: usize) -> Vec<Span> {
        (0..count)
            .map(|index| Span {
                start: index as f64,
                end: index as f64 + 1.0,
            })
            .collect()
    }

    #[test]
    fn follows_the_beat_and_limits_flashes() {
        let spans = spans(3);
        let beats: Vec<f64> = (0..12).map(|beat| f64::from(beat) * 0.25).collect();
        let effects = Effects {
            on: true,
            zoom: 10.0,
            flash: 50.0,
            transition_on: true,
            transition: Transition::Fade,
            transition_seconds: 0.2,
            ..Effects::default()
        };
        let motion = Motion::new(&spans, &beats, effects).unwrap();
        assert!(motion.flashes.windows(2).all(|pair| pair[1] - pair[0] >= FLASH_GAP));
        let moment = motion.at(1.1);
        let (previous, mix) = moment.previous.unwrap();
        assert_eq!((moment.photo, previous), (1, 0));
        assert!((mix - 0.5).abs() < 1e-6 && moment.zoom > 1.0 && moment.zoom < 1.1);
        assert!((motion.at(0.5).zoom - 1.10).abs() < 1e-6);
        let still = Motion::new(&spans, &beats, Effects { on: false, transition_on: false, ..effects }).unwrap();
        assert!(still.at(1.0).is_plain());
    }

    #[test]
    fn transitions_and_beat_effects_have_their_own_switches() {
        let (spans, beats) = (spans(3), [0.0, 1.0, 2.0]);
        let both = Effects { on: true, transition_on: true, transition: Transition::Fade, ..Effects::default() };
        let at = |effects: Effects| Motion::new(&spans, &beats, effects).unwrap().at(1.05);
        let only_transition = Effects { on: false, ..both };
        assert!(at(only_transition).previous.is_some() && at(only_transition).zoom == 1.0);
        let only_hits = Effects { transition_on: false, ..both };
        assert!(at(only_hits).previous.is_none() && at(only_hits).zoom > 1.0);
        assert!(only_transition.is_active() && only_hits.is_active());
        assert!(!Effects { on: false, ..only_hits }.is_active());
        assert!(!Effects { zoom: 0.0, ..only_hits }.is_active(), "沒有東西要做就不必逐格合成");
    }

    #[test]
    fn composes_transitions_and_zooms_around_the_subject() {
        let canvas = Size { width: 60, height: 40 };
        let spans = spans(2);
        let build = |transition| {
            Motion::new(&spans, &[], Effects { transition_on: true, transition, ..Effects::default() }).unwrap()
        };
        let (black, gray) = (vec![0_u8; 7200], vec![200_u8; 7200]);
        let moment = |mix| Moment { photo: 1, previous: Some((0, mix)), zoom: 1.0, flash: 0.0 };
        let fade = build(Transition::Fade).compose(&moment(0.5), &gray, Some(&black), canvas, (0.0, 0.0));
        assert_eq!(fade[0], 100);
        let slide = build(Transition::Slide).compose(&moment(0.3), &gray, Some(&black), canvas, (0.0, 0.0));
        assert_eq!((slide[0], slide[59 * 3]), (0, 200));

        let mut dot = black.clone();
        for y in 10..13 {
            for x in 20..23 {
                dot[(y * 60 + x) * 3] = 255;
            }
        }
        let zoomed = Moment { photo: 0, previous: None, zoom: 1.3, flash: 0.0 };
        let frame = build(Transition::None).compose(&zoomed, &dot, None, canvas, (21.0, 11.0));
        let lit: Vec<(usize, usize)> = (0..2400)
            .filter(|&index| frame[index * 3] > 127)
            .map(|index| (index % 60, index / 60))
            .collect();
        let mean = |values: Vec<usize>| values.iter().sum::<usize>() as f64 / values.len() as f64;
        assert!((mean(lit.iter().map(|point| point.0).collect()) - 21.0).abs() < 0.6);
        assert!((mean(lit.iter().map(|point| point.1).collect()) - 11.0).abs() < 0.6);
    }
}
