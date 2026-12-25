//! 影片的資訊。使用者不一定有 ffprobe，所以讀 FFmpeg 自己的說明，並真的解開第一格。

use super::{
    color::{is_rgb, Colors, Curve, Layout},
    Info, Pixels, HEAVY, MAX_PIXELS, MAX_SECONDS, MAX_SIDE,
};
use crate::{alignment::Size, ffmpeg};
use chrono::{DateTime, Datelike, Local, NaiveDateTime};
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

/// 讀取資訊的時限。正常的檔案不到一秒，壞掉或刻意做壞的檔案不能一直佔著。
const LIMIT: Duration = Duration::from_secs(60);
/// 為了找出結尾最多看這麼多格，60 fps 時約五分鐘。
const LAST_FRAMES: usize = 20_000;
const TOO_LARGE: &str = "影片的畫面太大，最大支援到 8K";

/// 讀取影片資訊，並確認畫面真的解得開。錯誤內容可以直接給使用者看。
pub fn probe(program: &Path, path: &Path, cancel: &AtomicBool) -> Result<Info, String> {
    ffmpeg::check(program)?;
    let mut command = ffmpeg::command(program);
    command
        .args(["-hide_banner", "-nostdin", "-threads", "1", "-max_pixels", &MAX_PIXELS.to_string()])
        .args(ffmpeg::media_input(path)?)
        .args(["-map", "0:V:0", "-frames:v", "1", "-vf", "showinfo", "-f", "null", "-"]);
    let (_, _, message) = ffmpeg::run(&mut command, cancel, Some(LIMIT))?;
    let message = String::from_utf8_lossy(&message);
    let report = Report::read(&message);
    let frame = report.frame.ok_or_else(|| report.problem(&message))?;
    if report.unusual_colors {
        return Err("這支影片是 Dolby Vision 第 5 型，沒有一般播放器能用的顏色，請先轉成 HDR10 或 SDR".into());
    }
    let size = frame.size()?;
    let rate = report.rate.unwrap_or(30.0);
    let seconds = match last_frame(program, path, cancel)? {
        (_, Some(end)) => end - report.start,
        (1.., None) => report.duration.unwrap_or_default(),
        (0, None) => readable(program, path, cancel)?,
    };
    if !seconds.is_finite() || seconds <= 1.5 / rate {
        return Err("這個檔案只有一格畫面，請改用照片".into());
    }
    if seconds > MAX_SECONDS {
        return Err(format!("影片太長，最長 {} 小時", (MAX_SECONDS / 3600.0) as u32));
    }
    // 解出來的畫格最準；它沒有標記時才看容器寫的。
    let names = std::array::from_fn(|index| match frame.colors[index] {
        "" | "unknown" => report.colors[index],
        known => known,
    });
    let colors = Colors::from_names(names, is_rgb(frame.format), size);
    Ok(Info {
        size,
        seconds,
        rate,
        sound: report.sound,
        hdr: colors.curve != Curve::Sdr,
        taken: report.taken,
        pixels: Pixels {
            stored: Size { width: frame.width, height: frame.height },
            native: Layout::native(frame.format),
            scaled: Layout::scaled(frame.format),
            interlaced: frame.interlaced,
            colors,
            heavy: f64::from(frame.width) * f64::from(frame.height) * rate > HEAVY,
        },
    })
}

/// 第一格實際解出來的樣子，已經套用旋轉。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Frame<'a> {
    width: u32,
    height: u32,
    /// 像素的寬高比，沒有標記時其中一個是 0。
    shape: (u32, u32),
    format: &'a str,
    interlaced: bool,
    /// 數值範圍、YUV 定義、原色與轉換曲線。
    colors: [&'a str; 4],
}

impl Frame<'_> {
    /// 還原成正方形像素的大小。只放大短的那一邊，才不會少掉細節。
    fn size(&self) -> Result<Size, String> {
        let ratio = match self.shape {
            (0, _) | (_, 0) => 1.0,
            (across, down) => f64::from(across) / f64::from(down),
        };
        let stretch = |side: u32, by: f64| (f64::from(side) * by.max(1.0)).round() as u32;
        let size = Size { width: stretch(self.width, ratio), height: stretch(self.height, 1.0 / ratio) };
        if !(1.0 / 32.0..=32.0).contains(&ratio) || size.width == 0 || size.height == 0 {
            return Err("影片的尺寸不正確".into());
        }
        if size.width.max(size.height) > MAX_SIDE || u64::from(size.width) * u64::from(size.height) > MAX_PIXELS {
            return Err(TOO_LARGE.into());
        }
        Ok(size)
    }
}

/// 從 FFmpeg 的說明整理出來的內容。
#[derive(Debug, Default)]
struct Report<'a> {
    opened: bool,
    duration: Option<f64>,
    start: f64,
    /// 畫面的編碼；None 是沒有畫面。
    codec: Option<&'a str>,
    rate: Option<f64>,
    colors: [&'a str; 4],
    sound: bool,
    cover: bool,
    unusual_colors: bool,
    taken: Option<NaiveDateTime>,
    frame: Option<Frame<'a>>,
}

impl<'a> Report<'a> {
    fn read(message: &'a str) -> Self {
        let mut report = Self::default();
        let mut created = None;
        let mut input = true;
        // 標題之類由檔案自己寫的內容縮排得更深，不會被當成 FFmpeg 的說明。
        for line in message.lines() {
            if line.starts_with("[Parsed_showinfo") {
                report.showinfo(line);
            } else if line.starts_with("Input #0") {
                report.opened = true;
            } else if line.starts_with("Output #0") {
                input = false; // 後面的 Stream 是輸出的。
            } else if !input {
                continue;
            } else if let Some(times) = line.strip_prefix("  Duration: ") {
                let mut times = times.split(", ");
                report.duration = times.next().and_then(clock);
                let start = times.next().and_then(|text| text.strip_prefix("start: ")?.parse().ok());
                report.start = start.filter(|start: &f64| start.is_finite()).unwrap_or(0.0);
            } else if line.starts_with("  Stream #0:") {
                report.stream(line);
            } else if let Some((key, value)) = line.split_once(':') {
                match key.trim() {
                    // 蘋果的裝置會寫下拍攝當地的時間與時差，出國拍的也正確。
                    "com.apple.quicktime.creationdate" if report.taken.is_none() => report.taken = plain_time(value),
                    "creation_time" if created.is_none() => {
                        created = plain_time(value).map(|time| DateTime::<Local>::from(time.and_utc()).naive_local());
                    }
                    "DOVI configuration record" => report.unusual_colors |= value.contains(" profile: 5,"),
                    _ => {}
                }
            }
        }
        report.taken = report.taken.or(created);
        report
    }

    /// 例如「Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv,
    /// bt2020nc/bt2020/arib-std-b67, progressive), 3840x2160 [SAR 1:1 DAR 16:9], 56179 kb/s, 60 fps, 60 tbr」。
    fn stream(&mut self, line: &'a str) {
        self.sound |= line.contains(": Audio: ");
        let Some((_, video)) = line.split_once(": Video: ") else {
            return;
        };
        if ["(attached pic)", "(timed thumbnails)", "(still image)"].iter().any(|mark| video.contains(mark)) {
            self.cover = true;
            return;
        }
        if self.codec.is_some() {
            return; // 只用第一個畫面；手機的電影模式另外還存了景深。
        }
        self.codec = Some(video.split([' ', ',']).next().unwrap_or_default());
        let number = |unit: &str| {
            let text = video.split(", ").find_map(|part| part.trim().strip_suffix(unit))?;
            let (text, times) = text.strip_suffix('k').map_or((text, 1.0), |text| (text, 1000.0));
            text.parse().ok().map(|value: f64| value * times).filter(|rate| (0.01..=1000.0).contains(rate))
        };
        self.rate = usual_rate(number(" fps"), number(" tbr"));
        // 編碼的說明和括號之間有空格，像素格式的沒有。
        let mut brackets = video.match_indices('(').map(|(place, _)| video.split_at(place));
        let details = brackets.find(|(before, _)| before.ends_with(|letter: char| letter.is_ascii_alphanumeric()));
        let details = details.and_then(|(_, inside)| inside[1..].split(')').next()).unwrap_or_default();
        for part in details.split(", ") {
            if matches!(part, "tv" | "pc") {
                self.colors[0] = part;
            } else if let [matrix, gamut, curve] = part.split('/').collect::<Vec<_>>()[..] {
                self.colors[1..].copy_from_slice(&[matrix, gamut, curve]);
            } else if part.starts_with("bt") || part.starts_with("smpte") {
                self.colors[1..].fill(part); // 三個都一樣時只寫一次。
            }
        }
    }

    /// 例如「n: 0 pts: 0 … fmt:yuv420p cl:left sar:1/1 s:320x240 i:P …」，後面另有一行
    /// 「color_range:tv color_space:bt709 color_primaries:bt709 color_trc:bt709」。
    fn showinfo(&mut self, line: &'a str) {
        let word = |name: &str| line.split_whitespace().find_map(|word| word.strip_prefix(name));
        let pair = |text: &str, mark: char| {
            let (first, second) = text.split_once(mark)?;
            Some((first.parse().ok()?, second.parse().ok()?))
        };
        let size = word("s:").and_then(|size| pair(size, 'x'));
        match (&mut self.frame, word("fmt:"), size, word("color_range:")) {
            (None, Some(format), Some((width, height)), _) => {
                self.frame = Some(Frame {
                    width,
                    height,
                    shape: word("sar:").and_then(|shape| pair(shape, '/')).unwrap_or_default(),
                    format,
                    interlaced: matches!(word("i:"), Some("T" | "B")),
                    colors: [""; 4],
                });
            }
            (Some(frame), _, _, Some(range)) if frame.colors[0].is_empty() => {
                let known = |name| word(name).unwrap_or_default();
                frame.colors = [range, known("color_space:"), known("color_primaries:"), known("color_trc:")];
            }
            _ => {}
        }
    }

    /// 沒有解出畫面的原因。
    fn problem(&self, message: &str) -> String {
        // 最後一行才是原因；前面有檔案的完整路徑和記憶體位址。
        let reason = message.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or_default();
        match self.codec {
            _ if !self.opened => format!("讀不出這個檔案，可能已經損壞或不是影片（{reason}）"),
            None if self.cover => "這個檔案只有聲音，畫面是封面圖".into(),
            None if self.sound => "這個檔案只有聲音，沒有畫面".into(),
            None => "這個檔案沒有畫面".into(),
            Some(_) if message.contains("exceeds specified max pixel count") => TOO_LARGE.into(),
            Some(codec) if message.contains("no decoder found") || message.contains("not found for input stream") => {
                format!("這個版本的 FFmpeg 不支援這支影片的格式（{codec}）")
            }
            Some(_) => format!("影片的畫面讀不出來，檔案可能已經損壞（{reason}）"),
        }
    }
}

/// 手機的影格間隔會有些微變動，平均是 29.98 之類的數字。接近標稱值就用標稱值，並還原 NTSC 的分數。
fn usual_rate(average: Option<f64>, nominal: Option<f64>) -> Option<f64> {
    let rate = match (average, nominal) {
        (Some(average), Some(nominal)) if (nominal - average).abs() < average * 0.02 => nominal,
        _ => average.or(nominal)?,
    };
    let mut fractions = [24.0, 30.0, 48.0, 60.0, 120.0, 240.0].into_iter().map(|rate: f64| rate / 1.001);
    Some(fractions.find(|exact| (exact - rate).abs() < 0.006).unwrap_or(rate))
}

/// 00:01:02.34
fn clock(text: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in text.trim().split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// 2026-01-31T12:34:56 開頭的時間，後面的次秒與時差不看。
fn plain_time(text: &str) -> Option<NaiveDateTime> {
    let text = text.trim().get(..19)?.replace('T', " ");
    let time = NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S").ok()?;
    // 沒有設定時間的裝置會寫 1904 或 1970 年。
    (1990..=2200).contains(&time.year()).then_some(time)
}

/// 看最後一段的封包，得到畫面真正結束的時間；檔頭寫的長度可能是聲音的，也可能根本沒有下載完。
/// 回傳讀到幾格與結束的時間，格數多到不確定是不是真的結尾時沒有時間。
fn last_frame(program: &Path, path: &Path, cancel: &AtomicBool) -> Result<(usize, Option<f64>), String> {
    let mut command = ffmpeg::command(program);
    command
        .args(["-v", "error", "-nostdin", "-sseof", "-0.5", "-copyts"])
        .args(ffmpeg::media_input(path)?)
        .args(["-map", "0:V:0", "-c", "copy", "-frames:v", &LAST_FRAMES.to_string(), "-f", "framecrc", "-"]);
    let (_, output, _) = ffmpeg::run(&mut command, cancel, Some(LIMIT))?;
    Ok(end_of_packets(&String::from_utf8_lossy(&output)))
}

/// 每一行是「串流, dts, pts, 長度, 位元組數, 檢查碼[, F=旗標]」，時間的單位寫在開頭的 #tb。
fn end_of_packets(text: &str) -> (usize, Option<f64>) {
    let unit = text.lines().find_map(|line| {
        let (above, below) = line.strip_prefix("#tb 0:")?.split_once('/')?;
        Some(above.trim().parse::<f64>().ok()? / below.trim().parse::<f64>().ok()?)
    });
    let (mut count, mut end) = (0, i64::MIN);
    for line in text.lines().filter(|line| line.starts_with("0,")) {
        let mut times = line.split(',').skip(1).map(|field| field.trim().parse::<i64>().ok());
        let (Some(Some(decoded)), Some(Some(shown)), Some(Some(length))) = (times.next(), times.next(), times.next()) else {
            continue;
        };
        // AVI 只有解碼的順序，沒有顯示的時間，FFmpeg 以最小的整數表示。
        let start = if shown == i64::MIN { decoded } else { shown };
        let flags = line.rsplit_once("F=0x").and_then(|(_, flags)| u32::from_str_radix(flags.trim(), 16).ok());
        if flags.is_some_and(|flags| flags & 4 != 0) {
            continue; // 剪掉的部分還留在檔案裡，但播放時看不到。
        }
        count += 1;
        end = end.max(start.saturating_add(length.max(0)));
    }
    let end = unit.map(|unit| end as f64 * unit).filter(|end| end.is_finite() && (1..LAST_FRAMES).contains(&count));
    (count, end)
}

/// 從頭讀到讀不下去為止，得到真正能播的長度。檔案沒有寫長度，或沒有下載完整時才需要。
fn readable(program: &Path, path: &Path, cancel: &AtomicBool) -> Result<f64, String> {
    let mut command = ffmpeg::command(program);
    command
        .args(["-v", "error", "-nostdin"])
        .args(ffmpeg::media_input(path)?)
        .args(["-map", "0:V:0", "-c", "copy", "-f", "null", "-nostats", "-progress", "pipe:1", "-"]);
    let (_, output, _) = ffmpeg::run(&mut command, cancel, None)?;
    let output = String::from_utf8_lossy(&output);
    let time = output.lines().rev().find_map(|line| line.strip_prefix("out_time_us=")?.trim().parse::<f64>().ok());
    time.map(|time| time / 1e6)
        .filter(|time| *time > 0.0)
        .ok_or_else(|| "影片的內容讀不出來，檔案可能已經損壞".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'file:C:\\a.mov':
  Metadata:
    title           : x
                    : creation_time: 2001-01-01T00:00:00Z
    creation_time   : 2026-05-05T03:21:00.000000Z
    com.apple.quicktime.creationdate: 2026-05-05T12:21:07+0900
  Duration: 00:01:05.07, start: 0.040000, bitrate: 1234 kb/s
  Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67), 3840x2160, 52000 kb/s, 59.98 fps, 60 tbr, 600 tbn (default)
    Metadata:
      creation_time   : 2026-05-05T03:21:00.000000Z
    Side data:
      DOVI configuration record: version: 1.0, profile: 8, level: 5, rpu flag: 1, el flag: 0, bl flag: 1, compatibility id: 4, compression: 0
      displaymatrix: rotation of -90.00 degrees
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 191 kb/s (default)
  Stream #0:2[0x3](und): Video: hevc (Main) (hvc1 / 0x31637668), gray(pc), 320x180, 24 fps, 24 tbr, 600 tbn
[Parsed_showinfo_0 @ 0000] config in time_base: 1/600, frame_rate: 60/1
[Parsed_showinfo_0 @ 0000] n:   0 pts:      0 pts_time:0       duration:     10 duration_time:0.0166667 fmt:yuv420p10le cl:left sar:0/1 s:2160x3840 i:P iskey:1 type:I checksum:3D67E47F
[Parsed_showinfo_0 @ 0000] color_range:tv color_space:bt2020nc color_primaries:unknown color_trc:arib-std-b67
Output #0, null, to 'pipe:':
  Stream #0:0(und): Video: wrapped_avframe, yuv420p(pc), 16x16, 200 kb/s, 30 fps, 30 tbn (default)
";

    #[test]
    fn reads_what_ffmpeg_says_about_a_phone_clip() {
        let report = Report::read(PHONE);
        assert!(report.opened && report.sound && !report.cover && !report.unusual_colors);
        assert_eq!((report.duration, report.start, report.rate), (Some(65.07), 0.04, Some(60.0)));
        assert_eq!((report.codec, report.colors), (Some("hevc"), ["tv", "bt2020nc", "bt2020", "arib-std-b67"]));
        assert_eq!(report.taken.unwrap().to_string(), "2026-05-05 12:21:07", "拍攝地的時間優先");
        let frame = report.frame.unwrap();
        assert_eq!((frame.width, frame.height, frame.format), (2160, 3840, "yuv420p10le"));
        assert_eq!(frame.colors, ["tv", "bt2020nc", "unknown", "arib-std-b67"]);
        assert_eq!(frame.size().unwrap(), Size { width: 2160, height: 3840 });

        let without = PHONE.replace("com.apple.quicktime.creationdate", "something.else");
        let expected = plain_time("2026-05-05 03:21:00").unwrap().and_utc();
        let taken = Report::read(&without).taken.unwrap();
        assert_eq!(taken, DateTime::<Local>::from(expected).naive_local(), "世界時間要換成當地時間");
        let without = without.replace("2026-05-05T03", "1904-01-01T00");
        assert_eq!(Report::read(&without).taken, None, "沒有設定的時間不算");
        assert!(Report::read(&PHONE.replace("profile: 8,", "profile: 5,")).unusual_colors);
        let single = PHONE.replace("bt2020nc/bt2020/arib-std-b67), 3", "bt709, progressive), 3");
        assert_eq!(Report::read(&single).colors, ["tv", "bt709", "bt709", "bt709"]);
    }

    #[test]
    fn explains_why_there_is_no_picture() {
        let explain = |text: &str| Report::read(text).problem(text);
        let head = "Input #0, mov, from 'x':\n  Duration: 00:00:02.00, start: 0.000000, bitrate: 1 kb/s\n";
        let sound = "  Stream #0:0: Audio: aac, 44100 Hz\n";
        let cover = "  Stream #0:1: Video: mjpeg (Baseline), yuvj420p(pc), 200x200, 90k tbr, 90k tbn (attached pic)\n";
        let video = "  Stream #0:0: Video: av1 (libdav1d), yuv420p(tv), 64x64, 30 fps, 30 tbr, 15360 tbn\n";
        assert!(explain("moov atom not found\nInvalid data\n").contains("讀不出這個檔案"));
        assert!(explain(&format!("{head}{sound}")).contains("只有聲音，沒有畫面"));
        assert!(explain(&format!("{head}{sound}{cover}")).contains("封面圖"));
        assert!(explain(head).contains("沒有畫面"));
        assert!(explain(&format!("{head}{video}Invalid data\n")).contains("可能已經損壞"));
        let missing = "Decoding requested, but no decoder found for: av1\n";
        assert!(explain(&format!("{head}{video}{missing}")).contains("不支援這支影片的格式（av1）"));
        let huge = "[IMGUTILS] Picture size 30000x30000 exceeds specified max pixel count 40000000\n";
        assert_eq!(explain(&format!("{head}{video}{huge}")), TOO_LARGE);
    }

    #[test]
    fn finds_the_end_and_the_usual_rate() {
        let packets = "#software: x\n#tb 0: 1/600\n#media_type 0: video\n0, 40, 60, 20, 9, 0x1\n\
                       0, 60, 100, 20, 9, 0x1, F=0x0\n0, 80, 80, 20, 9, 0x1, F=0x10\n0, 100, 160, 20, 9, 0x1, F=0x4\n";
        assert_eq!(end_of_packets(packets), (3, Some(0.2)), "剪掉的封包不算");
        let avi = "#tb 0: 1/30\n0, 88, -9223372036854775808, 1, 9, 0x1\n0, 89, -9223372036854775808, 1, 9, 0x1\n";
        assert_eq!(end_of_packets(avi), (2, Some(3.0)), "沒有顯示時間時看解碼的順序");
        assert_eq!(end_of_packets("#tb 0: 1/600\n"), (0, None));
        assert_eq!(end_of_packets(""), (0, None));
        assert_eq!(usual_rate(Some(29.98), Some(30.0)), Some(30.0));
        assert_eq!(usual_rate(Some(29.97), Some(29.97)), Some(30.0 / 1.001));
        assert_eq!(usual_rate(Some(23.98), Some(23.98)), Some(24.0 / 1.001));
        assert_eq!(usual_rate(Some(21.5), Some(120.0)), Some(21.5));
        assert_eq!(usual_rate(None, Some(25.0)), Some(25.0));
        assert_eq!(usual_rate(None, None), None);
        assert_eq!((clock("N/A"), clock("01:02:03.50")), (None, Some(3723.5)));
    }

    #[test]
    fn pixels_become_square_without_losing_detail() {
        let size = |shape| Frame { width: 1440, height: 1080, shape, ..Default::default() }.size();
        assert_eq!(size((4, 3)).unwrap(), Size { width: 1920, height: 1080 });
        assert_eq!(size((8, 9)).unwrap(), Size { width: 1440, height: 1215 });
        assert_eq!(size((1, 1)).unwrap(), Size { width: 1440, height: 1080 });
        assert_eq!(size((0, 1)).unwrap(), Size { width: 1440, height: 1080 });
        assert!(size((1000, 1)).is_err());
        assert!(Frame { width: 16_000, height: 16_000, ..Default::default() }.size().is_err());
    }
}
