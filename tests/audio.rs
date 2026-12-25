//! 只解開音樂的一段，再混成一條。素材都是當場用 FFmpeg 產生的，找不到 FFmpeg 就略過。

use mirrorbeat::{
    audio::{decode, decode_part, decode_range, decode_stereo, extract},
    ffmpeg,
    mix::{Mix, Part, Wave, RATE},
    onset::SAMPLE_RATE,
    peaks::Peaks,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{atomic::AtomicBool, Arc},
};

static GO: AtomicBool = AtomicBool::new(false);

/// 音高一路往上、帶著雜音的聲音，每一刻都不一樣，差一格都看得出來。
const SOUND: &str = "aevalsrc=exprs='0.4*sin(2*PI*(200+40*t)*t)+0.1*random(0)|0.4*sin(2*PI*(330+20*t)*t)+0.1*random(1)':d=20";
const PICTURE: &str = "testsrc2=size=64x64:rate=30:duration=20";

struct Folder {
    program: PathBuf,
    path: PathBuf,
}

impl Folder {
    fn new(name: &str) -> Option<Self> {
        let Some(program) = ffmpeg::find() else {
            eprintln!("略過：找不到 FFmpeg");
            return None;
        };
        let path = env::temp_dir().join(format!("mirrorbeat_audio_{}_{name}", process::id()));
        fs::create_dir_all(&path).unwrap();
        Some(Self { program, path })
    }

    /// 這份 FFmpeg 沒有需要的編碼器時是 None。
    fn make(&self, name: &str, arguments: &[&str]) -> Option<PathBuf> {
        let path = self.path.join(name);
        let result = Command::new(&self.program)
            .args(["-v", "error", "-nostdin", "-f", "lavfi"])
            .args(arguments)
            .arg(&path)
            .output()
            .unwrap();
        let message = String::from_utf8_lossy(&result.stderr);
        if message.contains("Unknown encoder") {
            eprintln!("略過 {name}：這份 FFmpeg 沒有這種編碼器");
            return None;
        }
        assert!(result.status.success(), "{name}：{message}");
        Some(path)
    }

    fn whole(&self, path: &Path) -> Vec<i16> {
        decode_stereo(&self.program, path, &GO).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn index(seconds: f64) -> usize {
    (seconds * f64::from(RATE)) as usize * 2
}

/// 原始檔的 from 到 to 秒；解開的部分會比要求的多一點，不能從頭數。
fn slice(wave: &Wave, from: f64, to: f64) -> &[i16] {
    let place = |seconds: f64| ((seconds - wave.start) * f64::from(RATE)).round() as usize * 2;
    &wave.samples[place(from)..place(to)]
}

#[test]
fn a_part_of_a_song_is_the_same_as_in_the_whole_song() {
    let Some(folder) = Folder::new("range") else { return };
    // aac 指定 twoloop 是避開 FFmpeg 9.1 的無限迴圈；關掉 pns 是因為它每次解出來的雜音都不同。
    let aac = ["-c:a", "aac", "-aac_coder", "twoloop", "-aac_pns", "0"];
    let sound = format!("{SOUND}:s=44100");
    let mut checked = Vec::new();
    for (name, options) in [
        ("song.wav", &["-c:a", "pcm_s16le"][..]),
        ("low.wav", &["-ar", "11025", "-ac", "1"]),
        ("high.flac", &["-ar", "96000"]),
        ("song.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"]),
        ("changing.mp3", &["-c:a", "libmp3lame", "-q:a", "5"]),
        ("song.m4a", &aac),
        ("song.aac", &aac),
        ("song.opus", &["-c:a", "libopus"]),
        ("song.ogg", &["-c:a", "libvorbis"]),
        ("song.ac3", &["-c:a", "ac3"]),
        ("song.mp4", &[&["-f", "lavfi", "-i", PICTURE, "-c:v", "libx264", "-preset", "ultrafast"][..], &aac].concat()),
        ("song.webm", &["-c:a", "libopus"]),
    ] {
        let Some(path) = folder.make(name, &[&["-i", &sound], options].concat()) else { continue };
        let whole = folder.whole(&path);
        let ending = whole.len() as f64 / 2.0 / f64::from(RATE);
        assert!(ending > 19.9, "{name}");
        // WebM 的時間只記到毫秒，其他的一格都不能差。
        let most = if name.ends_with("webm") { 48 } else { 0 };
        for (start, end) in [(0.0, 1.0), (0.4, 2.2), (7.123_456, 9.5), (13.999_99, 14.000_01), (16.2, 90.0)] {
            let part = decode_range(&folder.program, &path, (start, end), &GO).unwrap();
            let range = format!("{name} {start} 到 {end}：{} 到 {}", part.start, part.end());
            assert!(part.start <= start && start - part.start < 0.002, "{range}");
            assert!((part.end() - end.min(ending)).abs() < 0.0025 && (part.end() >= end || end > ending), "{range}");
            let first = (part.start * f64::from(RATE)).round() as isize;
            let same = |shift: isize| {
                let known = &whole[(first + shift).max(0) as usize * 2..];
                let length = part.samples.len().min(known.len());
                part.samples.len() - length <= most as usize * 2 && known[..length] == part.samples[..length]
            };
            assert!((-most..=most).any(same), "{range}");
        }
        // 整段都在結尾後面：什麼都沒有，但不是壞掉的檔案。
        assert!(decode_range(&folder.program, &path, (60.0, 61.0), &GO).unwrap().samples.is_empty(), "{name}");
        checked.push(name);
    }
    for name in ["song.wav", "high.flac", "song.m4a"] {
        assert!(checked.contains(&name), "{name} 的編碼器是 FFmpeg 內建的");
    }
}

#[test]
fn a_song_with_one_channel_keeps_its_volume_on_both_sides() {
    let Some(folder) = Folder::new("mono") else { return };
    let song = folder.make("mono.wav", &["-i", "aevalsrc=0.8*sin(2*PI*440*t):d=3:s=48000"]).unwrap();
    let piece = folder.path.join("piece.wav");
    extract(&folder.program, &song, (0.0, 2.0), &piece, &GO).unwrap();
    let part = decode_range(&folder.program, &song, (1.0, 2.0), &GO).unwrap();
    for samples in [&folder.whole(&song), &folder.whole(&piece), &*part.samples] {
        assert!(samples.as_chunks::<2>().0.iter().all(|[left, right]| left == right));
        let peak = f64::from(*samples.iter().max().unwrap()) / 32767.0;
        assert!((peak - 0.8).abs() < 0.01, "{peak}");
    }
}

#[test]
fn a_part_for_the_analysis_is_the_same_as_in_the_whole_song() {
    let Some(folder) = Folder::new("analysis") else { return };
    let sound = format!("{SOUND}:s=44100");
    for (name, options) in [("song.wav", &["-c:a", "pcm_s16le"][..]), ("song.mp3", &["-c:a", "libmp3lame"])] {
        let Some(path) = folder.make(name, &[&["-i", &sound], options].concat()) else { continue };
        let whole = decode(&folder.program, &path, &GO).unwrap();
        for (start, end) in [(0.0, 3.0), (6.4, 9.1), (15.3, 90.0)] {
            let part = decode_part(&folder.program, &path, (start, end), &GO).unwrap();
            let place = |seconds: f64| ((seconds * f64::from(SAMPLE_RATE)).round() as usize).min(whole.len());
            let known = &whole[place(start)..place(end)];
            let furthest = part.iter().zip(known).map(|(one, two)| (one - two).abs()).fold(0.0, f32::max);
            assert!(part.len() == known.len() && furthest < 1e-3, "{name} {start} 到 {end}：{furthest}");
        }
    }
}

#[test]
fn the_sound_of_a_video_keeps_its_place_beside_the_picture() {
    let Some(folder) = Folder::new("late") else { return };
    let sound = format!("{SOUND}:s=48000");
    let song = folder.whole(&folder.make("song.wav", &["-i", &sound]).unwrap());
    // 聲音比畫面晚半秒開始。
    let late = ["-i", PICTURE, "-itsoffset", "0.5", "-f", "lavfi", "-i", &sound, "-map", "0:v", "-map", "1:a"];
    let codecs = ["-c:v", "mpeg4", "-c:a", "pcm_s16le"];
    let video = folder.make("late.mov", &[&late[..], &codecs].concat()).unwrap();
    let start = decode_range(&folder.program, &video, (0.0, 3.0), &GO).unwrap();
    let silent = start.samples.iter().take_while(|&&sample| sample == 0).count();
    assert!(silent.abs_diff(index(0.5)) < 8, "{silent}");
    assert!(*slice(&start, 0.6, 3.0) == song[index(0.1)..index(2.5)]);
    let middle = decode_range(&folder.program, &video, (6.25, 8.0), &GO).unwrap();
    assert!(*slice(&middle, 6.25, 8.0) == song[index(5.75)..index(7.5)]);
}

#[test]
fn explains_what_cannot_be_read() {
    let Some(folder) = Folder::new("broken") else { return };
    let song = folder.make("song.wav", &["-i", &format!("{SOUND}:s=44100")]).unwrap();
    for range in [(3.0, 3.0), (4.0, 3.0), (-1.0, 3.0), (f64::NAN, 3.0), (0.0, f64::INFINITY)] {
        assert!(decode_range(&folder.program, &song, range, &GO).unwrap_err().contains("起訖"), "{range:?}");
        assert!(decode_part(&folder.program, &song, range, &GO).unwrap_err().contains("起訖"), "{range:?}");
    }
    let silent = folder.make("silent.mov", &["-i", PICTURE, "-c:v", "mpeg4"]).unwrap();
    assert!(decode_range(&folder.program, &silent, (0.0, 1.0), &GO).unwrap_err().contains("讀不到聲音"));
    let stopped = decode_range(&folder.program, &song, (0.0, 1.0), &AtomicBool::new(true));
    assert_eq!(stopped.unwrap_err(), mirrorbeat::CANCELLED);
}

#[test]
fn the_mixed_file_is_read_back_unchanged() {
    let Some(folder) = Folder::new("mixed") else { return };
    let song = folder.make("song.wav", &["-i", &format!("{SOUND}:s=44100")]).unwrap();
    let wave = decode_range(&folder.program, &song, (4.0, 9.0), &GO).unwrap();
    let part = |from, at, length| Part { wave: wave.clone(), from, at, length, volume: 0.9, fade: (0.1, 0.5), music: true };
    let mix = Mix::new(vec![part(4.5, 0.2, 3.0), part(5.0, 2.0, 3.5)], 5.0, (0.0, 1.0));
    let path = folder.path.join("mix.wav");
    mix.write_wav(&path, &GO).unwrap();
    let mut expected = vec![0.0; index(5.0)];
    mix.read(0, &mut expected);
    let expected: Vec<i16> = expected.iter().map(|value| (value * 32768.0).round() as i16).collect();
    assert!(folder.whole(&path) == expected);
}

#[test]
fn the_exported_sound_is_the_one_heard_in_the_preview() {
    let Some(folder) = Folder::new("same") else { return };
    let song = folder.make("song.flac", &["-i", &format!("{SOUND}:s=44100")]).unwrap();
    let decode = |range| decode_range(&folder.program, &song, range, &GO).unwrap();
    // 前兩段是從中間切開的，第三段另外疊上去，最後一段超出歌的長度。
    let parts = [(1.234_567, 0.7, 2.345_678), (3.580_245, 3.045_678, 3.0), (12.0, 2.5, 1.5), (18.5, 6.5, 4.0)];
    let sound = |wave: &dyn Fn((f64, f64)) -> Wave| {
        let part = |(from, at, length)| {
            Part { wave: wave((from, from + length)), from, at, length, volume: 1.0, fade: (0.0, 0.0), music: true }
        };
        let mut out = vec![0.0; index(10.0)];
        Mix::new(parts.map(part).to_vec(), 10.0, (0.5, 0.0)).read(0, &mut out);
        out
    };
    // 預覽時整首只解一次，輸出時每一段只解開自己用到的部分。
    let whole = decode((0.0, 20.0));
    assert!(sound(&|_| whole.clone()) == sound(&decode));
}

#[test]
#[ignore = "手動量測 release 版混音與整理波形的耗時"]
fn benchmark_sound() {
    use std::{hint::black_box, time::Instant};

    let time = |what: &str, work: &mut dyn FnMut()| {
        let mut elapsed = [0.0; 5].map(|_: f64| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1000.0
        });
        elapsed.sort_by(f64::total_cmp);
        println!("{what}: {:.2} ms", elapsed[2]);
    };
    // 每一格都是最大聲的雜音，全程都要壓低音量，是最花時間的情況。
    let song = |minutes: usize, seed: u32| {
        let mut state = seed;
        let sample = |_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as i16
        };
        let samples = (0..minutes * 60 * RATE as usize * 2).map(sample).collect();
        Wave { samples: Arc::new(samples), start: 0.0 }
    };
    let part = |seed| Part {
        wave: song(5, seed),
        from: 0.0,
        at: 0.0,
        length: 300.0,
        volume: 1.0,
        fade: (2.0, 2.0),
        music: true,
    };
    let mix = Mix::new([1, 2, 3, 4].map(part).to_vec(), 300.0, (1.0, 1.0));
    let mut block = [0.0; 960];
    time("play 5 minutes of 4 overlapping songs, 10 ms at a time", &mut || {
        for start in (0..300 * u64::from(RATE)).step_by(480) {
            mix.read(start, &mut block);
            black_box(&block);
        }
    });
    let path = env::temp_dir().join(format!("mirrorbeat_benchmark_{}.wav", process::id()));
    time("write the same mix as a WAV file", &mut || {
        mix.write_wav(&path, &GO).unwrap();
        fs::remove_file(&path).unwrap();
    });
    for minutes in [5, 60] {
        let song = song(minutes, 5);
        time(&format!("summarise the waveform of {minutes} minutes"), &mut || {
            black_box(Peaks::new(&song));
        });
        let (peaks, step) = (Peaks::new(&song), song.end() / 2000.0);
        time("draw it 2000 pixels wide", &mut || {
            for pixel in 0..2000 {
                black_box(peaks.range(f64::from(pixel) * step, f64::from(pixel + 1) * step));
            }
        });
    }
}
