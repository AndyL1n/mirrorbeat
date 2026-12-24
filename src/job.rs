//! 專案內容怎麼變成輸出工作。桌面版的預覽與輸出、命令列都用這一份，同一個專案才會得到同一支影片。

use crate::{
    alignment::Circle,
    encode::Quality,
    encoders::Encoder,
    export::{Clip, Job},
    overlay,
    photo::{capture_time, TimeSource},
    planner::{self, Plan, Schedule},
    project::{Audio, Photo, Project, Setup},
};
use chrono::NaiveDateTime;
use rayon::prelude::*;
use std::path::Path;

/// 一張要輸出的照片。
pub struct Shot<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    /// None 是還沒有主體圓。
    pub subject: Option<Circle>,
    pub taken: Option<(NaiveDateTime, TimeSource)>,
    /// 停留拍數；0 是跟著「每張幾拍」。
    pub hold: u32,
}

/// 要配的音樂片段與它的拍點。
#[derive(Clone, Copy)]
pub struct Song<'a> {
    pub path: &'a Path,
    pub duration: f64,
    pub beats: &'a [f64],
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

    /// 疊在畫面上的拍攝日期。只用相機寫進 EXIF 的時間，檔案時間多半不準。
    pub fn date_text(&self, taken: Option<(NaiveDateTime, TimeSource)>) -> String {
        match taken {
            Some((time, TimeSource::Taken)) if self.texts.date.on => {
                overlay::format_time(&self.texts.date_format, time)
            }
            _ => String::new(),
        }
    }

    /// 排出每張照片的時間；holds 是各張的停留拍數。
    pub fn schedule(&self, song: Song, holds: &[u32]) -> Result<Plan, String> {
        let schedule = Schedule {
            duration: song.duration,
            photos: holds.len(),
            beats_per_photo: self.beats_per_photo,
            holds,
            fill_audio: self.fill_audio,
        };
        if self.uniform {
            planner::uniform(&schedule, None, Some(self.step), 0.0)
        } else {
            planner::align_to_beats(&schedule, song.beats, self.offset as isize, self.fit)
        }
        .map_err(str::to_owned)
    }

    /// 節拍效果要踩的拍點。固定節奏時從切點推，才會和換照片的時刻一致。
    pub fn effect_beats(&self, beats: &[f64], total: f64) -> Vec<f64> {
        if !self.uniform {
            return beats.to_vec();
        }
        let step = self.step / f64::from(self.beats_per_photo.max(1));
        (0..=(total / step) as u32).map(|index| f64::from(index) * step).collect()
    }

    /// 組成輸出工作。shots 不含標了「不輸出」的照片；拍點不夠時，排不進去的照片不會出現。
    pub fn job(&self, shots: &[Shot], song: Option<Song>, fast: bool) -> Result<Job, String> {
        if shots.is_empty() {
            return Err("沒有要輸出的照片".into());
        }
        let missing: Vec<&str> = shots.iter().filter(|shot| shot.subject.is_none()).map(|shot| shot.name).collect();
        if !missing.is_empty() {
            return Err(format!("這些照片還沒有主體圓：\n{}", missing[..missing.len().min(10)].join("\n")));
        }
        let song = song.ok_or("請先匯入音樂")?;
        let holds: Vec<u32> = shots.iter().map(|shot| shot.hold).collect();
        let Plan { spans, notice } = self.schedule(song, &holds)?;
        let total = spans.last().map_or(0.0, |span| span.end);
        let clips = shots
            .iter()
            .zip(&spans)
            .filter_map(|(shot, _)| {
                Some(Clip {
                    path: shot.path.into(),
                    subject: shot.subject?,
                    date: self.date_text(shot.taken),
                })
            })
            .collect();
        Ok(Job {
            clips,
            canvas: self.canvas,
            target: Some(self.target_pixels()),
            fill: self.fill,
            fps: self.fps,
            quality: Quality {
                encoder: Encoder::X264,
                crf: self.crf,
                fast,
            },
            audio: Some(song.path.into()),
            fade: if self.fade_on { self.fade } else { (0.0, 0.0) },
            effects: self.effects,
            beats: self.effect_beats(song.beats, total),
            texts: self.texts.clone(),
            spans,
            notice,
        })
    }
}

impl Project {
    /// 不經過介面，直接由專案檔的內容組成輸出工作。
    pub fn job(&self, fast: bool) -> Result<Job, String> {
        let active: Vec<&Photo> = self.photos.iter().filter(|photo| !photo.skip).collect();
        let shots: Vec<Shot> = active
            .into_par_iter()
            .map(|photo| Shot {
                path: &photo.path,
                name: &photo.name,
                subject: photo.found.map(|found| found.circle),
                // 讀拍攝時間要打開整個檔案，用不到就不讀。
                taken: self.setup.texts.date.on.then(|| capture_time(&photo.path).ok()).flatten(),
                hold: photo.hold,
            })
            .collect();
        let song = match &self.audio {
            None => None,
            Some(Audio { analysis: None, .. }) => {
                return Err("專案裡沒有存到拍點，請先開啟專案分析拍點，再存檔一次".into());
            }
            Some(Audio { path, analysis: Some(analysis), .. }) => Some(Song {
                path,
                duration: analysis.duration,
                beats: &analysis.beats,
            }),
        };
        self.setup.job(&shots, song, fast)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::Analysis, planner::Span};
    use std::path::PathBuf;

    fn project(photos: usize) -> Project {
        let photo = |index: usize| Photo {
            found: Some(crate::detect::Found {
                circle: Circle { x: 50.0, y: 40.0, radius: 20.0 },
                method: crate::detect::Method::Clicked,
                confidence: 1.0,
            }),
            ..Photo::new(PathBuf::from(format!("{index}.png")))
        };
        Project {
            photos: (0..photos).map(photo).collect(),
            audio: Some(Audio {
                path: "a.wav".into(),
                source: None,
                title: String::new(),
                range: None,
                bpm_hint: 0.0,
                analysis: Some(Analysis {
                    bpm: 120.0,
                    duration: 4.0,
                    beats: (0..8).map(|beat| f64::from(beat) * 0.5).collect(),
                }),
            }),
            ..Project::default()
        }
    }

    #[test]
    fn leaves_out_skipped_photos_and_follows_the_beat() {
        let mut project = project(4);
        project.setup.fit = false;
        project.photos[1].skip = true;
        project.photos[2].hold = 3;
        let job = project.job(true).unwrap();
        let paths: Vec<_> = job.clips.iter().map(|clip| clip.path.to_str().unwrap()).collect();
        assert_eq!(paths, ["0.png", "2.png", "3.png"]);
        let ends: Vec<f64> = job.spans.iter().map(|span: &Span| span.end).collect();
        assert_eq!(ends, [1.0, 2.5, 3.5]);
        assert!(job.quality.fast && job.fade == (0.0, 0.0) && job.beats.len() == 8);
        assert_eq!(job.target.unwrap(), Circle { x: 540.0, y: 960.0, radius: 432.0 });
        // 固定節奏的效果跟著切點，不跟著偵測到的拍點。
        (project.setup.uniform, project.setup.step) = (true, 0.8);
        assert_eq!(project.job(false).unwrap().beats[..3], [0.0, 0.4, 0.8]);
    }

    #[test]
    fn explains_what_is_missing() {
        let fails = |project: &Project| project.job(false).map(|_| ()).unwrap_err();
        let mut broken = project(2);
        broken.photos[1].found = None;
        assert!(fails(&broken).contains("主體圓：\n1.png"));
        broken.photos.iter_mut().for_each(|photo| photo.skip = true);
        assert!(fails(&broken).contains("沒有要輸出的照片"));
        let mut silent = project(2);
        silent.audio.as_mut().unwrap().analysis = None;
        assert!(fails(&silent).contains("拍點"));
        silent.audio = None;
        assert!(fails(&silent).contains("音樂"));
    }
}
