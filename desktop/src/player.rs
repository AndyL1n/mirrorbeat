//! 播放音樂片段，並回報目前播到哪裡，畫面才能跟著走。

use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, SampleRate, Source};
use std::{sync::Arc, time::Duration};

const CHANNELS: usize = 2;
const RATE: u32 = 48_000;

/// 共用同一份解碼好的波形，換位置播放不必複製。
struct Track {
    samples: Arc<Vec<i16>>,
    position: usize,
    end: usize,
}

impl Iterator for Track {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.position >= self.end {
            return None;
        }
        let sample = self.samples[self.position];
        self.position += 1;
        Some(f32::from(sample) / 32768.0)
    }
}

impl Source for Track {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.end - self.position)
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(CHANNELS as u16).expect("固定為雙聲道")
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).expect("固定的取樣率")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Playing {
    // 先停止播放再關閉裝置，所以放在前面。
    player: rodio::Player,
    _device: Option<MixerDeviceSink>,
}

#[derive(Default)]
pub struct Player {
    samples: Option<Arc<Vec<i16>>>,
    playing: Option<Playing>,
    start: f64,
    /// 暫停的位置；None 是還沒開始或已停止。
    paused: Option<f64>,
}

impl Player {
    pub fn load(&mut self, samples: Option<Arc<Vec<i16>>>) {
        self.stop();
        self.samples = samples;
    }

    pub fn is_ready(&self) -> bool {
        self.samples.is_some()
    }

    pub fn is_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|playing| !playing.player.empty())
    }

    pub fn is_open(&self) -> bool {
        self.is_playing() || self.paused.is_some()
    }

    pub fn position(&self) -> f64 {
        match &self.playing {
            Some(playing) => self.start + playing.player.get_pos().as_secs_f64(),
            None => self.paused.unwrap_or(0.0),
        }
    }

    pub fn toggle(&mut self) -> Result<(), String> {
        if self.is_playing() {
            self.paused = Some(self.position());
            self.playing = None;
            Ok(())
        } else {
            self.play(self.paused.unwrap_or(0.0), None)
        }
    }

    pub fn play(&mut self, start: f64, end: Option<f64>) -> Result<(), String> {
        let samples = self.samples.clone().ok_or("還沒有可以播放的音樂")?;
        let index = |time: f64| ((time * f64::from(RATE)) as usize * CHANNELS).min(samples.len());
        let track = Track {
            position: index(start),
            end: end.map_or(samples.len(), index),
            samples: samples.clone(),
        };
        self.playing = None;
        let (player, device) = if cfg!(test) {
            (rodio::Player::new().0, None) // 測試不能出聲；位置停在起點不動。
        } else {
            let mut device =
                DeviceSinkBuilder::open_default_sink().map_err(|error| format!("無法開啟喇叭：{error}"))?;
            device.log_on_drop(false);
            (rodio::Player::connect_new(device.mixer()), Some(device))
        };
        player.append(track);
        self.playing = Some(Playing {
            player,
            _device: device,
        });
        self.start = start;
        self.paused = None;
        Ok(())
    }

    pub fn stop(&mut self) {
        self.playing = None;
        self.paused = None;
    }

    /// 播完時收掉裝置並回到開頭；回傳是不是剛好播完。
    pub fn settle(&mut self) -> bool {
        let ended = self.playing.is_some() && !self.is_playing();
        if ended {
            self.stop();
        }
        ended
    }

    pub fn set_gain(&self, gain: f64) {
        if let Some(playing) = &self.playing {
            playing.player.set_volume(gain as f32);
        }
    }
}
