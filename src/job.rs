//! 專案內容怎麼變成輸出工作。桌面版與命令列都用這一份，同一個專案才會得到同一支影片。

use crate::{
    alignment::Circle,
    encode::Quality,
    encoders::Encoder,
    export::{Clip, Job},
    overlay,
    photo::TimeSource,
    planner::Span,
    project::{Footage, Project, Setup, Shot},
    score::Score,
};
use chrono::NaiveDateTime;
use rayon::prelude::*;
use std::path::PathBuf;

/// 拍攝時間與它的來源。
pub type Taken = (NaiveDateTime, TimeSource);

/// 成品裡的一段聲音。
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub path: PathBuf,
    /// 從檔案的第幾秒開始。
    pub from: f64,
    /// 從影片的第幾秒開始。
    pub at: f64,
    pub length: f64,
    pub volume: f64,
    /// 淡入與淡出的秒數。
    pub fade: (f64, f64),
    /// 音樂軌上的，不是影片的原聲。整支影片的音樂淡入淡出只看它。
    pub music: bool,
}

impl Setup {
    /// 成品中主體的位置與半徑，單位是輸出像素。
    pub fn target_pixels(&self) -> Circle {
        let (width, height) = (f64::from(self.canvas.width), f64::from(self.canvas.height));
        Circle {
            x: self.target.x * width,
            y: self.target.y * height,
            radius: (self.target.radius * width.min(height)).max(4.0),
        }
    }

    /// 疊在畫面上的拍攝日期。只用相機寫進檔案的時間，檔案本身的時間多半不準。
    pub fn date_text(&self, taken: Option<Taken>) -> String {
        match taken {
            Some((time, TimeSource::Taken)) if self.texts.date.on => {
                overlay::format_time(&self.texts.date_format, time)
            }
            _ => String::new(),
        }
    }
}

impl Project {
    /// 主畫面上要輸出的片段，依照順序。
    pub fn active(&self) -> Vec<&Shot> {
        self.shots.iter().filter(|shot| !shot.skip).collect()
    }

    pub fn score(&self) -> Result<Score, String> {
        self.setup.arrange(&self.active(), self.setup.rhythm(&self.sounds).as_ref())
    }

    /// 成品前 total 秒裡的聲音：音樂軌，加上打開原聲的影片。spans 是主畫面的時間。
    pub fn parts(&self, spans: &[Span], total: f64) -> Vec<Part> {
        let own = |path: &PathBuf, footage: Option<Footage>, at: f64, length: f64| {
            let footage = footage?;
            Some(Part {
                path: path.clone(),
                from: footage.start,
                at,
                length: length.min(footage.rest()),
                volume: footage.loudness(),
                fade: (0.0, 0.0),
                music: false,
            })
        };
        let music = self.sounds.iter().filter(|sound| !sound.mute).map(|sound| Part {
            path: sound.path.clone(),
            from: sound.range.0,
            at: sound.at,
            length: sound.seconds(),
            volume: sound.volume,
            fade: sound.fading(),
            music: true,
        });
        let shots = self.active().into_iter().zip(spans);
        let shots = shots.filter_map(|(shot, span)| own(&shot.path, shot.footage, span.start, span.end - span.start));
        let layers = self.layers.iter().filter_map(|layer| own(&layer.path, layer.footage, layer.at, layer.length));
        music.chain(shots).chain(layers).filter(|part| part.volume > 0.0 && part.length > 0.0 && part.at < total).collect()
    }

    /// 輸出工作。taken 查出拍攝時間，要顯示日期才會用到。音樂不夠長時，排不進去的片段不會出現。
    pub fn job(&self, fast: bool, taken: &(dyn Fn(&Shot) -> Option<Taken> + Sync)) -> Result<Job, String> {
        let setup = &self.setup;
        let shots = self.active();
        if shots.is_empty() {
            return Err("主畫面還沒有要輸出的照片或影片".into());
        }
        let missing: Vec<&str> =
            shots.iter().filter(|shot| !shot.whole && shot.found.is_none()).map(|shot| &*shot.name).collect();
        if !missing.is_empty() {
            return Err(format!("這些照片還沒有主體圓：\n{}", missing[..missing.len().min(10)].join("\n")));
        }
        if self.sounds.iter().any(|sound| sound.seconds() <= 0.0 || (setup.guides(sound) && sound.pulse.is_none())) {
            return Err("專案裡沒有存到拍點，請先開啟專案，等拍點分析完再存檔一次".into());
        }
        let score = self.score()?;
        let used = &shots[..score.spans.len()];
        let clips = used.par_iter().map(|shot| Clip {
            path: shot.path.clone(),
            subject: shot.found.map(|found| found.circle).filter(|_| !shot.whole),
            // 讀拍攝時間要打開整個檔案，用不到就不讀。
            date: if setup.texts.date.on { setup.date_text(taken(shot)) } else { String::new() },
            footage: shot.footage,
        });
        let mut layers: Vec<_> = self.layers.iter().collect();
        layers.sort_by_key(|layer| layer.track);
        Ok(Job {
            clips: clips.collect(),
            layers: layers.into_iter().cloned().collect(),
            canvas: setup.canvas,
            target: Some(setup.target_pixels()),
            fill: setup.fill,
            fps: setup.fps,
            quality: Quality {
                encoder: Encoder::X264,
                crf: setup.crf,
                fast,
            },
            parts: self.parts(&score.spans, score.total()),
            fade: if setup.fade_on { setup.fade } else { (0.0, 0.0) },
            effects: setup.effects,
            beats: score.beats,
            texts: setup.texts.clone(),
            spans: score.spans,
            notice: score.notice,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        detect::{Found, Method},
        project::{Layer, Pulse, Sound},
    };
    use std::sync::Arc;

    fn project(shots: usize) -> Project {
        let shot = |index: usize| Shot {
            found: Some(Found {
                circle: Circle { x: 50.0, y: 40.0, radius: 20.0 },
                method: Method::Clicked,
                confidence: 1.0,
            }),
            ..Shot::new(format!("{index}.png").into())
        };
        let beats = (0..8).map(|beat| f64::from(beat) * 0.5).collect();
        Project {
            shots: (0..shots).map(shot).collect(),
            sounds: vec![Sound {
                pulse: Some(Pulse { bpm: 120.0, beats: Arc::new(beats), covers: (0.0, 4.0), version: crate::beats::VERSION }),
                ..Sound::new("歌".into(), "a.wav".into(), (0.0, 4.0))
            }],
            ..Project::default()
        }
    }

    fn job(project: &Project) -> Result<Job, String> {
        project.job(true, &|_| None)
    }

    #[test]
    fn leaves_out_skipped_photos_and_follows_the_beat() {
        let mut project = project(4);
        project.setup.fit = false;
        project.shots[1].skip = true;
        project.shots[2].hold = 3;
        let made = job(&project).unwrap();
        let paths: Vec<_> = made.clips.iter().map(|clip| clip.path.to_str().unwrap()).collect();
        assert_eq!(paths, ["0.png", "2.png", "3.png"]);
        let ends: Vec<f64> = made.spans.iter().map(|span| span.end).collect();
        assert_eq!(ends, [1.0, 2.5, 3.5]);
        assert!(made.quality.fast && made.fade == (0.0, 0.0) && made.beats.len() == 8);
        assert_eq!(made.target.unwrap(), Circle { x: 540.0, y: 960.0, radius: 432.0 });
        // 固定節奏的效果跟著切點，不跟著偵測到的拍點。
        (project.setup.uniform, project.setup.step) = (true, 0.8);
        assert_eq!(job(&project).unwrap().beats[..3], [0.0, 0.4, 0.8]);
    }

    #[test]
    fn explains_what_is_missing() {
        let fails = |project: &Project| job(project).map(|_| ()).unwrap_err();
        let mut broken = project(2);
        broken.shots[1].found = None;
        assert!(fails(&broken).contains("主體圓：\n1.png"));
        // 不對齊主體的那張不需要圓。
        broken.shots[1].whole = true;
        assert!(job(&broken).unwrap().clips[1].subject.is_none());
        broken.shots.iter_mut().for_each(|shot| shot.skip = true);
        assert!(fails(&broken).contains("還沒有要輸出的"));
        let mut silent = project(2);
        silent.sounds[0].pulse = None;
        assert!(fails(&silent).contains("拍點"));
        // 沒有音樂也能輸出，每張停固定的秒數。
        silent.sounds.clear();
        silent.setup.step = 1.5;
        let made = job(&silent).unwrap();
        assert!(made.parts.is_empty() && made.spans[1].end == 3.0);
    }

    #[test]
    fn the_video_uses_the_beats_of_the_chosen_track() {
        let mut project = project(3);
        project.setup.fit = false;
        let mut second = Sound { track: 1, ..project.sounds[0].clone() };
        let beats = (0..5).map(|beat| f64::from(beat) * 0.75).collect();
        second.pulse = Some(Pulse { bpm: 80.0, beats: Arc::new(beats), covers: (0.0, 4.0), version: crate::beats::VERSION });
        project.sounds.push(second);
        let ends = |project: &Project| job(project).unwrap().spans.iter().map(|span| span.end).collect::<Vec<_>>();
        assert_eq!(ends(&project), [1.0, 2.0, 3.0]);
        project.setup.beat_track = Some(1);
        assert_eq!(ends(&project), [1.5, 3.0]);
        let made = job(&project).unwrap();
        assert_eq!((&made.beats[..3], made.parts.len()), (&[0.0, 0.75, 1.5][..], 2), "只換節拍，兩首都還聽得到");
        // 用不到的那一軌還沒分析，不必等它。
        project.sounds[0].pulse = None;
        assert_eq!(ends(&project), [1.5, 3.0]);
        project.setup.beat_track = None;
        assert!(job(&project).is_err());
    }

    #[test]
    fn uses_every_sound_that_can_be_heard() {
        let mut project = project(2);
        project.setup.fit = false;
        let footage = |volume| Some(Footage { start: 1.0, volume, mute: false, ..Footage::new(1.6) });
        project.shots[1].footage = footage(0.5);
        project.shots[1].hold = 1;
        let layer = |volume, at, track| Layer {
            path: "b.mp4".into(),
            name: "b.mp4".into(),
            footage: footage(volume),
            track,
            at,
            length: 5.0,
            x: 0.5,
            y: 0.5,
            width: 0.5,
            origin: None,
        };
        // 靜音的與影片結束之後才開始的都不算。
        project.layers = vec![layer(1.0, 0.25, 1), layer(0.0, 0.25, 0), layer(1.0, 1.5, 0)];
        let mut second = Sound::new("音效".into(), "b.wav".into(), (2.0, 3.0));
        (second.at, second.volume, second.fade, second.leads) = (1.0, 0.25, (0.1, 0.2), false);
        second.fade_on = true;
        project.sounds.push(second);
        let made = job(&project).unwrap();
        let part = |path: &str, from, at, length, volume, fade| Part {
            path: path.into(),
            from,
            at,
            length,
            volume,
            fade,
            music: path.ends_with(".wav"),
        };
        let none = (0.0, 0.0);
        let expected = [
            part("a.wav", 0.0, 0.0, 4.0, 1.0, none),
            part("b.wav", 2.0, 1.0, 1.0, 0.25, (0.1, 0.2)),
            part("1.png", 1.0, 1.0, 0.5, 0.5, none),
            part("b.mp4", 1.0, 0.25, 0.6, 1.0, none),
        ];
        let rounded = |part: &Part| Part { length: (part.length * 1e6).round() / 1e6, ..part.clone() };
        assert_eq!(made.parts.iter().map(rounded).collect::<Vec<_>>(), expected);
        project.sounds[1].fade_on = false;
        assert_eq!(job(&project).unwrap().parts[1].fade, none, "關閉之後秒數留著，但不淡化");
        // 軌道數字大的疊在上面，所以排在後面。
        assert_eq!(made.layers.iter().map(|layer| layer.track).collect::<Vec<_>>(), [0, 0, 1]);
    }
}
