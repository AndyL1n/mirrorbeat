//! 影片讀取的測試。素材都由 FFmpeg 或測試自己當場產生。

use super::{color::*, *};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

static GO: AtomicBool = AtomicBool::new(false);
/// 每一格用 10 條直線寫下自己的編號，壓縮、縮放之後仍然讀得出來。
const NUMBERED: Size = Size { width: 160, height: 96 };

struct Bench {
    folder: PathBuf,
    program: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Option<Self> {
        let Some(program) = ffmpeg::find() else {
            eprintln!("略過：找不到 FFmpeg");
            return None;
        };
        let folder = std::env::temp_dir().join(format!("mirrorbeat_video_{}_{name}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Some(Self { folder, program })
    }

    fn run(&self, name: &str, arguments: &[&str]) -> PathBuf {
        let output = self.folder.join(name);
        let mut command = ffmpeg::command(&self.program);
        command.args(["-y", "-v", "error", "-nostdin"]).args(arguments).arg(&output);
        ffmpeg::capture(&mut command, &GO, None).unwrap_or_else(|error| panic!("{name}：{error}"));
        output
    }

    /// 有編號的影片，整段只有一個關鍵畫格。
    fn numbered(&self, name: &str, rate: u32, frames: u32, arguments: &[&str]) -> PathBuf {
        let source = format!(
            "nullsrc=s=160x96:r={rate},trim=end_frame={frames},\
             geq=lum='if(mod(floor(N/pow(2,floor(X/16))),2),235,16)':cb=128:cr=128,format=yuv420p"
        );
        let coded = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-g", "9999", "-bf", "3"];
        self.run(name, &[&["-f", "lavfi", "-i", &source], &coded[..], arguments].concat())
    }

    /// 把一格像素無損存成影片，並標記範圍、矩陣、原色與曲線。
    fn stored(&self, name: &str, format: &str, size: Size, frame: &[u8], colors: [&str; 4]) -> PathBuf {
        let raw = self.write(&format!("{name}.raw"), &frame.repeat(4));
        let size = format!("{}x{}", size.width, size.height);
        let [range, matrix, gamut, curve] = colors;
        let mark = format!("setparams=range={range}:colorspace={matrix}:color_primaries={gamut}:color_trc={curve}");
        let input = ["-f", "rawvideo", "-pix_fmt", format, "-s", &size, "-r", "10", "-i", raw.to_str().unwrap()];
        self.run(&format!("{name}.mkv"), &[&input[..], &["-vf", &mark, "-c:v", "ffv1"]].concat())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn probe(&self, path: &Path) -> Info {
        probe(&self.program, path, &GO).unwrap_or_else(|error| panic!("{}：{error}", path.display()))
    }

    fn open(&self, path: &Path, start: f64, fps: u32, size: Size) -> Reader {
        Reader::open(&self.program, path, &self.probe(path), start, fps, size).unwrap()
    }

    fn numbers(&self, path: &Path, start: f64, fps: u32) -> Vec<u32> {
        let mut reader = self.open(path, start, fps, NUMBERED);
        let (mut buffer, mut numbers) = (Vec::new(), Vec::new());
        while reader.next(&mut buffer).unwrap() {
            numbers.push(number(&buffer, NUMBERED));
        }
        assert!(!reader.next(&mut buffer).unwrap(), "結束之後再問還是結束");
        numbers
    }

    fn frame(&self, path: &Path, time: f64) -> Vec<u8> {
        let info = self.probe(path);
        frame(&self.program, path, &info, time, info.size, &GO).unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.folder).expect("沒有程式還開著測試用的檔案");
    }
}

fn number(bgr: &[u8], size: Size) -> u32 {
    let row = size.height as usize / 2 * size.width as usize;
    let bar = |bit: usize| bgr[(row + (bit * 2 + 1) * size.width as usize / 20) * 3 + 1] > 128;
    (0..10).filter(|&bit| bar(bit)).map(|bit| 1 << bit).sum()
}

#[test]
fn every_moment_has_exactly_one_picture() {
    let Some(bench) = Bench::new("exact") else { return };
    let path = bench.numbered("編號 30.mp4", 30, 90, &[]);
    let info = bench.probe(&path);
    assert_eq!((info.size, info.seconds, info.rate), (NUMBERED, 3.0, 30.0));
    assert!(!info.sound && !info.hdr && info.taken.is_none());

    let all: Vec<u32> = (0..90).collect();
    assert_eq!(bench.numbers(&path, 0.0, 30), all);
    // 從一個很長的 GOP 中間開始，也要剛好是那一格。
    assert_eq!(bench.numbers(&path, 1.0, 30), all[30..]);
    assert_eq!(bench.numbers(&path, 1.2345, 30), all[37..]);
    assert_eq!(bench.numbers(&path, 0.5, 15), (15..90).step_by(2).collect::<Vec<_>>());
    let doubled: Vec<u32> = (0..180).map(|tick| tick / 2).collect();
    assert_eq!(bench.numbers(&path, 0.0, 60), doubled);
    assert_eq!(bench.numbers(&path, 3.5, 30), [0; 0], "超過結尾就沒有畫面");

    // 單獨取的一格、連續讀的一格與預測的編號都要相同。
    for (time, expected) in [(0.0, 0), (0.7, 21), (1.999, 60), (2.02, 60), (2.03, 61), (2.96, 89), (9.0, 89)] {
        let picture = frame(&bench.program, &path, &info, time, info.size, &GO).unwrap();
        assert_eq!(number(&picture, NUMBERED), expected, "{time}");
        assert_eq!(info.frame_at(time.min(info.last_moment())), i64::from(expected), "{time}");
    }

    // 預覽用編號來要，每隔幾格取一格。
    let mut reader = Reader::open_frames(&bench.program, &path, &info, 31, 4, NUMBERED).unwrap();
    let mut buffer = Vec::new();
    for expected in (31..90).step_by(4) {
        assert!(reader.next(&mut buffer).unwrap());
        assert_eq!(number(&buffer, NUMBERED), expected);
    }
    assert!(!reader.next(&mut buffer).unwrap());

    // 時間軸不從零開始的檔案，第 0 秒還是第一格。
    let late = bench.run("晚.mkv", &["-i", path.to_str().unwrap(), "-c", "copy", "-output_ts_offset", "5"]);
    assert!((bench.probe(&late).seconds - 3.0).abs() < 0.01);
    assert_eq!((bench.numbers(&late, 0.0, 30), bench.numbers(&late, 2.0, 30)), (all.clone(), all[60..].to_vec()));

    let old = bench.numbered("舊.avi", 30, 90, &[]);
    assert_eq!(bench.probe(&old).seconds, 3.0, "AVI 沒有寫顯示的時間");

    // 縮放後的大小由呼叫的人決定，不必是偶數。
    let small = Size { width: 81, height: 49 };
    let mut reader = bench.open(&path, 1.5, 30, small);
    for expected in 45..50 {
        assert!(reader.next(&mut buffer).unwrap());
        assert_eq!((buffer.len(), number(&buffer, small)), (81 * 49 * 3, expected));
    }
}

#[test]
fn common_frame_rates_and_uneven_phone_clips_stay_smooth() {
    let Some(bench) = Bench::new("rates") else { return };
    // mkv 只記到毫秒，每一格都差一點點。
    let film = bench.numbered("24.mkv", 24, 48, &[]);
    let numbers = bench.numbers(&film, 0.0, 60);
    let repeats: Vec<usize> = (0..48).map(|frame| numbers.iter().filter(|&&number| number == frame).count()).collect();
    assert_eq!(numbers.len(), 120);
    assert!(repeats.iter().all(|count| (2..=3).contains(count)), "{repeats:?}");
    let video = bench.numbered("30.mkv", 30, 60, &[]);
    assert_eq!(bench.numbers(&video, 0.0, 60), (0..120).map(|tick| tick / 2).collect::<Vec<_>>());

    // 手機：間隔忽長忽短，還掉了幾格。
    let time = |frame: u32| f64::from(frame) / 30.0 + [0.0, 0.0017, -0.0015, 0.0012][frame as usize % 4];
    let kept = |frame: &u32| frame % 11 != 5 && !(40..52).contains(frame);
    let shifts = "N/30/TB+(eq(mod(N,4),1)*0.0017-eq(mod(N,4),2)*0.0015+eq(mod(N,4),3)*0.0012)/TB";
    let uneven = "settb=1/90000,setpts='".to_owned() + shifts + "',select='not(eq(mod(n,11),5)+between(n,40,51))'";
    let source = format!(
        "nullsrc=s=160x96:r=30,trim=end_frame=90,\
         geq=lum='if(mod(floor(N/pow(2,floor(X/16))),2),235,16)':cb=128:cr=128,format=yuv420p,{uneven}"
    );
    let coded = ["-c:v", "libx264", "-g", "9999", "-enc_time_base", "1:90000", "-video_track_timescale", "90000"];
    let input = ["-f", "lavfi", "-i", &source, "-fps_mode", "passthrough"];
    let phone = bench.run("手機.mp4", &[&input[..], &coded].concat());
    let info = bench.probe(&phone);
    assert!((info.seconds - 3.0).abs() < 0.05, "{info:?}");
    let early = info.early();
    for start in [0.0, 1.1] {
        let numbers = bench.numbers(&phone, start, 30);
        let expected = (0..numbers.len()).map(|tick| {
            let now = start + tick as f64 / 30.0 + early;
            (0..90).filter(kept).rfind(|&frame| time(frame) <= now).unwrap()
        });
        assert_eq!(numbers, expected.collect::<Vec<_>>(), "{start}");
        assert!(numbers.len() + 2 >= ((3.0 - start) * 30.0) as usize, "{}", numbers.len());
    }
}

#[test]
fn turned_and_stretched_clips_look_like_in_a_player() {
    let Some(bench) = Bench::new("shape") else { return };
    // 左上角是白色。
    let corner = "color=c=black:s=320x200:r=10:d=1,format=yuv420p,drawbox=w=80:h=50:c=white:t=fill";
    let encode = ["-c:v", "libx264", "-qp", "10"];
    let flat = bench.run("橫.mp4", &[&["-f", "lavfi", "-i", corner], &encode[..]].concat());
    let bright = |bgr: &[u8], size: Size, x: u32, y: u32| bgr[(y * size.width + x) as usize * 3] > 200;
    for (degrees, white) in [("90", (20, 300)), ("180", (300, 180)), ("270", (180, 20))] {
        let turned = bench.run("轉.mov", &["-display_rotation", degrees, "-i", flat.to_str().unwrap(), "-c", "copy"]);
        let info = bench.probe(&turned);
        let expected = if degrees == "180" { (320, 200) } else { (200, 320) };
        assert_eq!((info.size.width, info.size.height), expected, "{degrees}");
        let picture = bench.frame(&turned, 0.3);
        let (right, bottom) = (info.size.width - 20, info.size.height - 20);
        for corner in [(20, 20), (right, 20), (20, bottom), (right, bottom)] {
            assert_eq!(bright(&picture, info.size, corner.0, corner.1), corner == white, "{degrees} {corner:?}");
        }
    }

    // 像素較寬的影片要還原比例：白色仍然佔四分之一寬。
    let wide = format!("{corner},setsar=3/2");
    let wide = bench.run("寬.mp4", &[&["-f", "lavfi", "-i", &wide], &encode[..]].concat());
    let info = bench.probe(&wide);
    assert_eq!(info.size, Size { width: 480, height: 200 });
    let picture = bench.frame(&wide, 0.3);
    assert!(bright(&picture, info.size, 110, 20) && !bright(&picture, info.size, 130, 20));
    let half = Size { width: 240, height: 100 };
    let picture = frame(&bench.program, &wide, &info, 0.3, half, &GO).unwrap();
    assert!(bright(&picture, half, 55, 10) && !bright(&picture, half, 65, 10));
    assert_eq!(info.size_at_height(50), Size { width: 120, height: 50 });

    // 有聲音、尺寸是奇數。
    let both = ["-f", "lavfi", "-i", "color=c=0x406080:s=161x97:r=10:d=2", "-f", "lavfi", "-i", "sine=d=3"];
    let odd = bench.run("奇數.mkv", &[&both[..], &["-c:v", "ffv1", "-pix_fmt", "yuv420p", "-c:a", "aac"]].concat());
    let info = bench.probe(&odd);
    assert_eq!((info.size, info.sound), (Size { width: 161, height: 97 }, true));
    assert!((info.seconds - 2.0).abs() < 1e-6, "聲音比較長，畫面還是只有兩秒：{}", info.seconds);
    assert_eq!(bench.frame(&odd, 1.0).len(), 161 * 97 * 3);
}

/// 由定義反過來算：某個 sRGB 顏色在影片裡應該存成多少。和 `color.rs` 分開寫，錯了才看得出來。
struct Encoding {
    bits: u32,
    full: bool,
    red: f64,
    blue: f64,
    from_709: [[f64; 3]; 3],
    curve: Curve,
}

const SAME: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const TO_2020: [[f64; 3]; 3] =
    [[0.627_404, 0.329_283, 0.043_313], [0.069_097, 0.919_540, 0.011_362], [0.016_391, 0.088_013, 0.895_595]];
const TO_P3: [[f64; 3]; 3] =
    [[0.822_462, 0.177_538, 0.0], [0.033_194, 0.966_806, 0.0], [0.017_083, 0.072_397, 0.910_520]];

impl Encoding {
    /// 螢幕上 color（sRGB）這個顏色；參考白是 203 nit。
    fn signal(&self, color: [u8; 3]) -> [f64; 3] {
        let color = color.map(|value| f64::from(value) / 255.0);
        if self.curve == Curve::Sdr && self.from_709 == SAME {
            return color;
        }
        let light = color.map(|value| if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) });
        let light = self.from_709.map(|row| row[0] * light[0] + row[1] * light[1] + row[2] * light[2]);
        match self.curve {
            Curve::Sdr => light.map(|value| match value {
                ..=0.003_130_8 => value * 12.92,
                _ => 1.055 * value.powf(1.0 / 2.4) - 0.055,
            }),
            Curve::Pq => light.map(|value| pq(value * 203.0)),
            Curve::Hlg => {
                let shown = light.map(|value| value * 0.203);
                let brightness = 0.2627 * shown[0] + 0.678 * shown[1] + 0.0593 * shown[2];
                let scene = shown.map(|value| if value > 0.0 { value * brightness.powf(1.0 / 1.2 - 1.0) } else { 0.0 });
                scene.map(|value| {
                    if value <= 1.0 / 12.0 {
                        (3.0 * value).sqrt()
                    } else {
                        0.178_832_77 * (12.0 * value - 0.284_668_92).ln() + 0.559_910_73
                    }
                })
            }
        }
    }

    fn stored(&self, [red, green, blue]: [f64; 3]) -> [u16; 3] {
        let luma = self.red * red + (1.0 - self.red - self.blue) * green + self.blue * blue;
        let (cb, cr) = ((blue - luma) / (2.0 * (1.0 - self.blue)), (red - luma) / (2.0 * (1.0 - self.red)));
        let step = f64::from(1 << (self.bits - 8));
        let top = f64::from((1 << self.bits) - 1);
        let values = if self.full {
            [luma * top, cb * top + 128.0 * step, cr * top + 128.0 * step]
        } else {
            [(luma * 219.0 + 16.0) * step, (cb * 224.0 + 128.0) * step, (cr * 224.0 + 128.0) * step]
        };
        values.map(|value| value.round() as u16)
    }

    /// 每個顏色一塊 16×16，由左到右排成 4:2:0 的一格。
    fn frame(&self, signals: &[[f64; 3]]) -> (Size, Vec<u8>) {
        let mut frame = Vec::new();
        for (plane, side) in [16, 8, 8].into_iter().enumerate() {
            for _ in 0..side {
                for signal in signals {
                    let value = self.stored(*signal)[plane].to_le_bytes();
                    let value = if self.bits > 8 { &value[..] } else { &value[..1] };
                    frame.extend(value.repeat(side));
                }
            }
        }
        (Size { width: 16 * signals.len() as u32, height: 16 }, frame)
    }
}

/// 亮度（nit）對應的 PQ 訊號。
fn pq(nits: f64) -> f64 {
    let root = (nits.max(0.0) / 10_000.0).powf(0.159_301_757_812_5);
    ((0.835_937_5 + 18.851_562_5 * root) / (1.0 + 18.687_5 * root)).powf(78.843_75)
}

/// 每一塊正中間的顏色，紅綠藍。
fn patches(bgr: &[u8], size: Size) -> Vec<[u8; 3]> {
    let row = &bgr[8 * size.width as usize * 3..];
    let pixel = |patch: u32| &row[(patch * 16 + 8) as usize * 3..];
    (0..size.width / 16).map(|patch| [pixel(patch)[2], pixel(patch)[1], pixel(patch)[0]]).collect()
}

fn far_apart(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.into_iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap()
}

#[test]
fn colors_come_back_as_they_were_filmed() {
    let Some(bench) = Bench::new("colors") else { return };
    let (sdr, sd) = (["bt709"; 3], ["smpte170m"; 3]);
    let wide = |curve| ["bt2020nc", "bt2020", curve];
    let known = [
        ("SD", 8, false, (0.299, 0.114), SAME, Curve::Sdr, sd),
        ("HD", 8, false, (0.2126, 0.0722), SAME, Curve::Sdr, sdr),
        ("全範圍", 8, true, (0.2126, 0.0722), SAME, Curve::Sdr, sdr),
        ("240M", 10, false, (0.212, 0.087), SAME, Curve::Sdr, ["smpte240m", "bt709", "bt709"]),
        ("P3", 10, false, (0.2126, 0.0722), TO_P3, Curve::Sdr, ["bt709", "smpte432", "bt709"]),
        ("2020", 10, false, (0.2627, 0.0593), TO_2020, Curve::Sdr, wide("bt2020-10")),
        ("HLG", 10, false, (0.2627, 0.0593), TO_2020, Curve::Hlg, wide("arib-std-b67")),
        ("PQ", 10, false, (0.2627, 0.0593), TO_2020, Curve::Pq, wide("smpte2084")),
        ("PQ 12", 12, true, (0.2627, 0.0593), TO_2020, Curve::Pq, wide("smpte2084")),
    ];
    // 都在收亮度的起點以下，HDR 也應該原樣回來：黑、灰、膚色、三原色附近與暗部。
    let colors = [
        [0, 0, 0],
        [128, 128, 128],
        [184, 142, 118],
        [90, 60, 45],
        [180, 40, 36],
        [40, 150, 60],
        [38, 70, 170],
        [12, 16, 20],
        [180, 180, 30],
    ];
    for (name, bits, full, (red, blue), from_709, curve, [matrix, gamut, transfer]) in known {
        let encoding = Encoding { bits, full, red, blue, from_709, curve };
        let (size, frame) = encoding.frame(&colors.map(|color| encoding.signal(color)));
        let format = ["yuv420p", "yuv420p10le", "yuv420p12le"][(bits as usize - 8) / 2];
        let marks = [if full { "pc" } else { "tv" }, matrix, gamut, transfer];
        let path = bench.stored(name, format, size, &frame, marks);
        let info = bench.probe(&path);
        assert_eq!((info.size, info.hdr), (size, curve != Curve::Sdr), "{name}");
        // 8 位元存不下每一種顏色，會差到 2。
        for (color, shown) in colors.into_iter().zip(patches(&bench.frame(&path, 0.0), size)) {
            assert!(far_apart(color, shown) <= 2, "{name}：{color:?} 變成 {shown:?}");
        }
    }
}

#[test]
fn bright_parts_of_hdr_keep_their_shape() {
    let Some(bench) = Bench::new("bright") else { return };
    let grey = |values: &[f64]| values.iter().map(|&value| [value; 3]).collect::<Vec<_>>();
    // 黑、18% 灰、白紙、峰值；PQ 另外有超過峰值的。
    let hlg = grey(&[0.0, 0.38, 0.75, 1.0]);
    let bright = grey(&[pq(0.0), pq(26.0), pq(203.0), pq(1000.0), pq(4000.0)]);
    for (curve, name, signals) in [(Curve::Hlg, "arib-std-b67", hlg), (Curve::Pq, "smpte2084", bright)] {
        let encoding = Encoding { bits: 10, full: false, red: 0.2627, blue: 0.0593, from_709: TO_2020, curve };
        let (size, frame) = encoding.frame(&signals);
        let path = bench.stored(name, "yuv420p10le", size, &frame, ["tv", "bt2020nc", "bt2020", name]);
        let shown = patches(&bench.frame(&path, 0.0), size);
        assert!(shown.iter().all(|&[red, green, blue]| far_apart([red, green, blue], [green; 3]) <= 1), "{shown:?}");
        let expected = [0, 100, 225, 255, 255];
        for (shown, expected) in shown.iter().zip(expected) {
            assert!(shown[1].abs_diff(expected) <= 3, "{name}：{shown:?} 應該接近 {expected}");
        }
    }

    // 很亮又很鮮豔的顏色要收進來，不能切掉而變了色相：紅、綠、藍的大小順序不變。
    let encoding = Encoding { bits: 10, full: false, red: 0.2627, blue: 0.0593, from_709: TO_2020, curve: Curve::Pq };
    let sunset = TO_2020.map(|row| pq((row[0] * 4.0 + row[1] * 1.6 + row[2] * 0.4) * 203.0));
    let (size, frame) = encoding.frame(&[sunset]);
    let path = bench.stored("夕陽", "yuv420p10le", size, &frame, ["tv", "bt2020nc", "bt2020", "smpte2084"]);
    let [red, green, blue] = patches(&bench.frame(&path, 0.0), size)[0];
    let share = |value: u8| (f64::from(value) / f64::from(red)).powf(2.2);
    assert!(red > 240 && (share(green) - 0.4).abs() < 0.03 && (share(blue) - 0.1).abs() < 0.02);
}

#[test]
fn clips_without_color_information_follow_the_usual_convention() {
    let Some(bench) = Bench::new("untagged") else { return };
    let (sd, hd) = ((0.299, 0.114), (0.2126, 0.0722));
    for (width, height, (red, blue)) in [(320, 240, sd), (720, 576, sd), (1280, 720, hd)] {
        let encoding = Encoding { bits: 8, full: false, red, blue, from_709: SAME, curve: Curve::Sdr };
        let [y, u, v] = encoding.stored([0.75, 0.25, 0.125]);
        let source = format!("nullsrc=s={width}x{height}:r=10:d=0.5,geq=lum={y}:cb={u}:cr={v},format=yuv420p");
        let path = bench.run("無標記.mkv", &["-f", "lavfi", "-i", &source, "-c:v", "ffv1"]);
        let color = patches(&bench.frame(&path, 0.0), Size { width, height })[2];
        assert!(far_apart(color, [191, 64, 32]) <= 2, "{width}×{height}：{color:?}");
    }
    // 本來就存成 RGB 的（螢幕錄影）一點都不能變。
    let picture: Vec<u8> = (0..64 * 32 * 3).map(|index| (index * 7 % 251) as u8).collect();
    let size = Size { width: 64, height: 32 };
    let raw = bench.write("rgb.raw", &picture.repeat(3));
    let input = ["-f", "rawvideo", "-pix_fmt", "bgr24", "-s", "64x32", "-r", "10", "-i", raw.to_str().unwrap()];
    let path = bench.run("rgb.mkv", &[&input[..], &["-c:v", "ffv1", "-pix_fmt", "bgr0"]].concat());
    let info = bench.probe(&path);
    assert_eq!((info.size, bench.frame(&path, 0.1) == picture), (size, true));
}

/// 和 FFmpeg 自己最仔細的換算比較；它慢很多，但可以確認色度的位置與捨入都正確。
#[test]
fn colors_agree_with_the_careful_conversion_of_ffmpeg() {
    let Some(bench) = Bench::new("reference") else { return };
    let source = "testsrc2=s=322x182:r=10:d=0.5,gblur=sigma=4,format=yuv420p,setparams=range=tv:colorspace=bt709\
                  :color_primaries=bt709:color_trc=bt709:chroma_location=left";
    let path = bench.run("柔和.mkv", &["-f", "lavfi", "-i", source, "-c:v", "ffv1"]);
    let filters = "setparams=chroma_location=left,scale=in_color_matrix=bt709:in_range=tv:out_range=pc\
                   :flags=bicubic+accurate_rnd+full_chroma_int+full_chroma_inp,format=bgr24";
    let input = ["-i", path.to_str().unwrap(), "-frames:v", "1", "-vf", filters, "-f", "rawvideo"];
    let expected = fs::read(bench.run("對照.raw", &input)).unwrap();
    let ours = bench.frame(&path, 0.0);
    assert_eq!(ours.len(), expected.len());
    let far: Vec<u8> = ours.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).collect();
    let average = far.iter().map(|&far| f64::from(far)).sum::<f64>() / far.len() as f64;
    let most = far.iter().max().unwrap();
    assert!(average < 0.6 && *most <= 4, "平均差 {average}，最多差 {most}");
}

#[test]
fn damaged_and_disguised_files_are_explained() {
    let Some(bench) = Bench::new("damaged") else { return };
    let refuse = |path: &Path, reason: &str| {
        let error = probe(&bench.program, path, &GO).unwrap_err();
        assert!(error.contains(reason), "{}：{error}", path.display());
    };
    // 沒有下載完的檔案，前面的部分仍然能用。
    let whole = bench.numbered("完整.mp4", 30, 90, &["-movflags", "+faststart"]);
    let bytes = fs::read(&whole).unwrap();
    let half = bench.write("一半.mp4", &bytes[..bytes.len() * 6 / 10]);
    let info = bench.probe(&half);
    assert!((0.5..2.9).contains(&info.seconds), "{}", info.seconds);
    let numbers = bench.numbers(&half, 0.0, 30);
    assert!((numbers.len() as f64 / 30.0 - info.seconds).abs() < 0.2, "{} 格，{} 秒", numbers.len(), info.seconds);
    assert!(numbers.starts_with(&(0..10).collect::<Vec<_>>()));
    assert!(!frame(&bench.program, &half, &info, 9.0, info.size, &GO).unwrap().is_empty());

    // 檔案說的比實際的長：要最後一格時往前找。
    let boast = Info { seconds: 6.0, ..bench.probe(&whole) };
    let last = frame(&bench.program, &whole, &boast, 9.0, boast.size, &GO).unwrap();
    assert_eq!(number(&last, NUMBERED), 89);

    let slow = bench.numbered("檔尾.mp4", 30, 90, &[]);
    let bytes = fs::read(&slow).unwrap();
    refuse(&bench.write("沒有檔尾.mp4", &bytes[..bytes.len() / 2]), "可能已經損壞");
    let noise: Vec<u8> = (0..50_000_u32).map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    refuse(&bench.write("亂碼.mp4", &noise), "可能已經損壞");
    refuse(&bench.write("空的.mp4", b""), "可能已經損壞");
    // 偽裝成影片的清單能讓 FFmpeg 去讀別的檔案或連網，必須在開檔時就拒絕。
    let target = whole.display();
    let list = format!("#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,\n{target}\n#EXT-X-ENDLIST\n");
    refuse(&bench.write("清單.mp4", list.as_bytes()), "可能已經損壞");
    let list = format!("ffconcat version 1.0\nfile '{}'\n", target.to_string().replace('\\', "/"));
    refuse(&bench.write("串接.mov", list.as_bytes()), "可能已經損壞");
    refuse(&bench.folder.join("不存在.mp4"), "找不到檔案");

    // 沒有畫面、只有封面、只有一格。
    let sound = ["-f", "lavfi", "-i", "sine=d=1"];
    refuse(&bench.run("聲音.mp4", &[&sound[..], &["-c:a", "aac"]].concat()), "沒有畫面");
    let cover = ["-f", "lavfi", "-i", "color=s=64x64:d=1", "-frames:v", "1", "-map", "0", "-map", "1"];
    let cover = [&sound[..], &cover, &["-c:a", "aac", "-c:v", "mjpeg", "-disposition:v", "attached_pic"]].concat();
    refuse(&bench.run("封面.mp4", &cover), "封面");
    refuse(&bench.numbered("一格.mp4", 30, 1, &[]), "只有一格");
    let error = probe(Path::new("ffmpeg"), &whole, &GO).unwrap_err();
    assert!(error.contains("絕對路徑"), "{error}");
}

#[test]
fn the_date_and_sound_of_a_clip_are_known() {
    let Some(bench) = Bench::new("facts") else { return };
    let input = ["-f", "lavfi", "-i", "color=s=64x64:r=25:d=1", "-f", "lavfi", "-i", "sine=d=1"];
    let output = ["-c:v", "libx264", "-c:a", "aac", "-metadata", "creation_time=2026-05-05T03:21:00Z"];
    let info = bench.probe(&bench.run("日期.mp4", &[&input[..], &output].concat()));
    let taken = NaiveDateTime::parse_from_str("2026-05-05 03:21:00", "%Y-%m-%d %H:%M:%S").unwrap().and_utc();
    assert_eq!(info.taken, Some(chrono::DateTime::<chrono::Local>::from(taken).naive_local()));
    assert_eq!((info.sound, info.rate, info.hdr), (true, 25.0, false));
}

#[test]
fn reading_ends_at_once_when_told() {
    let Some(bench) = Bench::new("cancel") else { return };
    let path = bench.numbered("長.mp4", 30, 300, &[]);
    let info = bench.probe(&path);
    // 放大到 4K，每一格都要花一點時間，讀到一半時解碼器一定還在忙。
    let large = Size { width: 4096, height: 2458 };
    let open = || Reader::open(&bench.program, &path, &info, 0.0, 30, large).unwrap();
    let mut buffer = Vec::new();

    let cancel = AtomicBool::new(false);
    let mut reader = open();
    assert!(reader.next_unless(&mut buffer, &cancel).unwrap());
    cancel.store(true, Ordering::Relaxed);
    let started = Instant::now();
    assert_eq!(reader.next_unless(&mut buffer, &cancel), Err(CANCELLED.into()));
    assert_eq!(reader.next(&mut buffer), Ok(false), "取消之後就結束了");
    drop(reader);

    let mut reader = open();
    let stopper = reader.stopper();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(200));
            stopper.stop();
        });
        let result = loop {
            match reader.next(&mut buffer) {
                Ok(true) => {}
                result => break result,
            }
        };
        assert_eq!(result, Err(CANCELLED.into()));
    });
    assert!(stopper.is_stopped());

    // 還在輸出時就放掉；接著馬上可以刪除檔案。
    let mut reader = open();
    assert!(reader.next(&mut buffer).unwrap());
    drop(reader);
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    fs::remove_file(&path).unwrap();

    let cancel = AtomicBool::new(true);
    let path = bench.numbered("短.mp4", 30, 30, &[]);
    let info = bench.probe(&path);
    let nothing = |_: usize, _: f64, _: Size, _: Vec<u8>| panic!("已經取消了");
    assert_eq!(strip(&bench.program, &path, &info, 5, 48, &cancel, &mut { nothing }), Err(CANCELLED.into()));
    assert_eq!(frame(&bench.program, &path, &info, 0.5, info.size, &cancel), Err(CANCELLED.into()));
    assert_eq!(probe(&bench.program, &path, &cancel), Err(CANCELLED.into()));
}

#[test]
fn small_pictures_cover_the_whole_clip() {
    let Some(bench) = Bench::new("strip") else { return };
    let path = bench.numbered("一.mp4", 30, 90, &["-g", "30", "-sc_threshold", "0"]);
    let info = bench.probe(&path);
    let small = Size { width: 80, height: 48 };
    let collect = |by_key: bool| {
        let mut found = Vec::new();
        let mut sink = |index: usize, time: f64, size: Size, picture: Vec<u8>| {
            assert_eq!((size, picture.len()), (small, 80 * 48 * 3));
            found.push((index, time, number(&picture, size)));
        };
        if by_key {
            strip_of_key_pictures(&bench.program, &path, &info, (6, 0.5), small, &GO, &mut sink).unwrap();
        } else {
            strip(&bench.program, &path, &info, 6, 48, &GO, &mut sink).unwrap();
        }
        found.sort_by_key(|found| found.0);
        found
    };
    let expected = |numbers: [u32; 6]| -> Vec<_> {
        (0..6).zip(numbers).map(|(index, number)| (index, index as f64 * 0.5, number)).collect()
    };
    assert_eq!(collect(false), expected([0, 15, 30, 45, 60, 75]));
    assert_eq!(collect(true), expected([0, 0, 30, 30, 60, 60]), "較長的影片用之前最近的關鍵畫格");
    assert!(strip(&bench.program, &path, &info, 0, 48, &GO, &mut |_, _, _, _| {}).is_err());
}
