//! 影片素材：長度、尺寸、色彩等資訊，以及任何時刻的畫格。
//!
//! 時間一律從檔案的開頭算起，單位是秒。同一個時刻不管是單獨取一格、從中間開始播放還是輸出，
//! 拿到的都是同一格，預覽才會和輸出一致。
//!
//! FFmpeg 只負責解碼與縮放，顏色由 [`color`] 換算。

pub mod color;
mod probe;
#[cfg(test)]
mod tests;

pub use probe::probe;

use crate::{
    alignment::Size,
    ffmpeg::{self, Stopper, Stream},
    photo::has_extension,
    CANCELLED,
};
use chrono::NaiveDateTime;
use color::{Colors, Converter, Layout};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

/// 可匯入的副檔名，檔案對話框、拖放與專案檔檢查共用。
pub const EXTENSIONS: [&str; 6] = ["mp4", "mov", "m4v", "mkv", "webm", "avi"];

/// 8K（8192×4320）再多一點。檔案不可信，更大的不解碼。
const MAX_PIXELS: u64 = 40_000_000;
const MAX_SIDE: u32 = 16_384;
const MAX_SECONDS: f64 = 12.0 * 3600.0;

pub fn is_video(path: &Path) -> bool {
    has_extension(path, &EXTENSIONS)
}

/// 一支影片的資訊，由 [`probe`] 讀取。
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// 看到的大小：已經套用旋轉，像素不是正方形的也已經還原比例。
    pub size: Size,
    /// 畫面的長度；聲音可能更長或更短。
    pub seconds: f64,
    /// 每秒幾格。
    pub rate: f64,
    /// 有沒有聲音。
    pub sound: bool,
    /// 是不是 HDR（HLG 或 PQ）。取出的畫格一律已經轉成 SDR。
    pub hdr: bool,
    /// 拍攝時間，拍攝地或這台電腦的當地時間。
    pub taken: Option<NaiveDateTime>,
    /// 解碼器交出來的像素，取出畫格時需要。
    pub pixels: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixels {
    /// 還原比例之前的大小。
    stored: Size,
    native: Layout,
    scaled: Layout,
    interlaced: bool,
    colors: Colors,
    /// 每秒的像素很多，即時預覽值得用顯示卡解碼。
    heavy: bool,
}

/// 每秒的像素超過這麼多，也就是 4K 30 fps 以上，顯示卡解碼才划算：處理器只需要三分之一的時間。
/// 較小的影片用處理器本來就很快，啟動顯示卡反而讓第一格慢兩三倍。
const HEAVY: f64 = 2e8;
/// 每條解碼執行緒都要留住好幾格，4K 每條大約 50 MB。預覽可能同時開好幾支影片，不能用滿所有核心。
const LIVE_THREADS: usize = 8;

impl Info {
    /// 一格開始之前這麼多秒就算到了。
    ///
    /// 手機的影格間隔會有一兩毫秒的誤差，剛好卡在交界就會一下多一格、一下少一格。
    /// 常見的影格率互相換算時，取樣的時刻落在一格的 1/2、1/4 或 1/5，這個值離它們都有一段距離。
    fn early(&self) -> f64 {
        (0.375 / self.rate.max(1.0)).min(0.012)
    }

    /// 那個時刻看到的是第幾格。預覽用它判斷兩個時刻是不是同一個畫面。
    pub fn frame_at(&self, time: f64) -> i64 {
        ((time + self.early()) * self.rate + 1e-6).floor() as i64
    }

    /// 最後一格開始的時間。
    pub fn last_moment(&self) -> f64 {
        (self.seconds - 1.0 / self.rate.max(1.0)).max(0.0)
    }

    /// 之後不再用顯示卡解碼，回傳本來會不會用。驅動程式有問題時，預覽可以馬上改用處理器再試一次。
    pub fn avoid_graphics(&mut self) -> bool {
        std::mem::take(&mut self.pixels.heavy)
    }

    /// 等比縮放到指定高度，至少兩個像素寬。
    pub fn size_at_height(&self, height: u32) -> Size {
        let width = f64::from(self.size.width) * f64::from(height) / f64::from(self.size.height.max(1));
        Size { width: (width.round() as u32).max(2), height }
    }
}

/// 從某個時刻開始，依固定的間隔取出一格一格的 BGR24。放掉就立刻結束解碼。
pub struct Reader {
    stream: Stream,
    size: Size,
    converter: Converter,
    frames: Receiver<Vec<u8>>,
    /// 用完的記憶體還回去重複使用；一格 4K 有 25 MB，每次重新配置很慢。
    spare: Sender<Vec<u8>>,
    ended: bool,
}

impl Reader {
    /// 第 k 格是 start + k ÷ fps 那個時刻的畫面。size 等於 [`Info::size`] 時像素不重新取樣。
    pub fn open(program: &Path, path: &Path, info: &Info, start: f64, fps: u32, size: Size) -> Result<Self, String> {
        Self::start(program, path, info, Request { start, fps: f64::from(fps), size, threads: 0, graphics: false })
    }

    /// 從第 first 格開始，每 step 格取一格，見 [`Info::frame_at`]。即時預覽用這個，才知道哪幾格已經有了。
    ///
    /// 很大的影片會用顯示卡解碼；不支援時 FFmpeg 會自己改用處理器。
    pub fn open_frames(
        program: &Path,
        path: &Path,
        info: &Info,
        first: i64,
        step: u32,
        size: Size,
    ) -> Result<Self, String> {
        let (start, fps) = (first as f64 / info.rate, info.rate / f64::from(step));
        let threads = thread::available_parallelism().map_or(LIVE_THREADS, |cores| cores.get().min(LIVE_THREADS));
        Self::start(program, path, info, Request { start, fps, size, threads, graphics: info.pixels.heavy })
    }

    fn start(program: &Path, path: &Path, info: &Info, request: Request) -> Result<Self, String> {
        ffmpeg::check(program)?;
        let (arguments, layout) = request.arguments(path, info)?;
        let size = request.size;
        let converter = Converter::new(layout, size, info.pixels.colors);
        let (stream, output) = Stream::start(ffmpeg::command(program).args(arguments))?;
        let (sender, frames) = mpsc::sync_channel(1);
        let (spare, returned) = mpsc::channel();
        let bytes = converter.frame_bytes();
        // 轉換顏色的同時繼續讀下一格，解碼器才不用停下來等。
        thread::spawn(move || {
            let mut output: File = output;
            loop {
                let mut raw = returned.try_recv().unwrap_or_else(|_| vec![0; bytes]);
                if output.read_exact(&mut raw).is_err() || sender.send(raw).is_err() {
                    return;
                }
            }
        });
        Ok(Self { stream, size, converter, frames, spare, ended: false })
    }

    /// 取出下一格放進 buffer，長度是寬 × 高 × 3。已經沒有畫面時是 false，buffer 維持原樣。
    pub fn next(&mut self, buffer: &mut Vec<u8>) -> Result<bool, String> {
        self.read(buffer, None)
    }

    /// 同 [`Self::next`]，等待期間可以取消。
    pub fn next_unless(&mut self, buffer: &mut Vec<u8>, cancel: &AtomicBool) -> Result<bool, String> {
        self.read(buffer, Some(cancel))
    }

    /// 從別的執行緒中斷，正在等的 [`Self::next`] 會馬上以「已取消」結束。
    pub fn stopper(&self) -> Stopper {
        self.stream.stopper()
    }

    fn read(&mut self, buffer: &mut Vec<u8>, cancel: Option<&AtomicBool>) -> Result<bool, String> {
        while !self.ended {
            if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
                self.ended = true;
                self.stream.stopper().stop();
                return Err(CANCELLED.into());
            }
            let received = match cancel {
                Some(_) => self.frames.recv_timeout(Duration::from_millis(20)),
                None => self.frames.recv().map_err(RecvTimeoutError::from),
            };
            match received {
                Ok(raw) => {
                    let bytes = self.size.width as usize * self.size.height as usize * 3;
                    if buffer.len() != bytes {
                        *buffer = vec![0; bytes]; // 系統給的記憶體本來就是零，不必像 resize 再寫一遍。
                    }
                    self.converter.run(&raw, buffer);
                    let _ = self.spare.send(raw);
                    return Ok(true);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.ended = true;
                    return self.stream.finish().map(|()| false).map_err(unreadable);
                }
            }
        }
        Ok(false)
    }
}

/// 給使用者看的說明。FFmpeg 前面幾行是檔案的完整路徑和記憶體位址，只留最後一行的原因。
fn unreadable(error: String) -> String {
    if error == CANCELLED {
        return error;
    }
    let reason = error.lines().last().unwrap_or_default();
    format!("讀取影片的畫面時失敗，檔案可能已經損壞（{reason}）")
}

#[derive(Clone, Copy)]
struct Request {
    start: f64,
    fps: f64,
    size: Size,
    /// 解碼的執行緒數，0 是由 FFmpeg 決定。
    threads: usize,
    /// 能用的話以顯示卡解碼。
    graphics: bool,
}

impl Request {
    fn check(&self) -> Result<(), String> {
        let Size { width, height } = self.size;
        let fits = width > 0 && height > 0 && width.max(height) <= MAX_SIDE;
        if !fits || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err("要求的畫面大小不正確".into());
        }
        if !(0.0..=MAX_SECONDS).contains(&self.start) || !(1e-6..=1000.0).contains(&self.fps) {
            return Err("要求的時間或影格率不正確".into());
        }
        Ok(())
    }

    fn arguments(&self, path: &Path, info: &Info) -> Result<(Vec<OsString>, Layout), String> {
        self.check()?;
        let mut arguments: Vec<OsString> = ["-hide_banner", "-v", "error", "-nostdin"].map(Into::into).into();
        let mut add = |values: &[&str]| arguments.extend(values.iter().map(OsString::from));
        add(&["-threads", &self.threads.to_string()]);
        if self.graphics {
            add(&["-hwaccel", "auto"]);
        }
        // 時間軸的零點移到第一格要看的時刻。從它前面的關鍵畫格開始解，並全部留著：
        // 那一刻看到的畫格通常在零點之前就開始了，FFmpeg 預設會把它丟掉。
        let zero = self.start + info.early();
        if self.start > 0.0 {
            add(&["-noaccurate_seek", "-ss", &format!("{zero:.6}")]);
        } else {
            add(&["-itsoffset", &format!("-{zero:.6}")]);
        }
        add(&["-max_pixels", &MAX_PIXELS.to_string()]);
        arguments.extend(ffmpeg::media_input(path)?);
        let (scale, layout) = scaling(info, self.size);
        // 交錯的畫面要先處理：重複的畫格會讓它以為沒有東西在動。
        let first = if info.pixels.interlaced { "yadif=deint=interlaced," } else { "" };
        // 進位到下一個輸出時刻，等於「那一刻之前最後開始的畫格」。
        let filters = format!("{first}fps=fps={:.9}:start_time=0:round=up,{scale}", self.fps);
        let output = ["-map", "0:V:0", "-vf", &filters, "-f", "rawvideo", "pipe:1"];
        arguments.extend(output.iter().map(OsString::from));
        Ok((arguments, layout))
    }
}

/// 縮放到指定大小的濾鏡，與輸出的像素怎麼排列。
fn scaling(info: &Info, size: Size) -> (String, Layout) {
    let Pixels { stored, native, scaled, colors, .. } = info.pixels;
    let layout = if size == stored { native } else { scaled };
    let area = |size: Size| u64::from(size.width) * u64::from(size.height);
    let kernel = if area(size) < area(stored) { "area" } else { "lanczos" };
    // 範圍與矩陣前後相同，FFmpeg 才不會自己先換算一次顏色。尺寸相同時像素原樣通過；
    // 仍然要寫，因為有些影片會在中途改變大小。
    let range = if colors.full { "pc" } else { "tv" };
    let filters = format!(
        "scale={}:{}:flags={kernel}+accurate_rnd+full_chroma_inp:in_range={range}:out_range={range}\
         :in_color_matrix=bt709:out_color_matrix=bt709,format={}",
        size.width, size.height, layout.name
    );
    (filters, layout)
}

/// 那個時刻的畫面，BGR24。超過結尾就是最後一格。
pub fn frame(
    program: &Path,
    path: &Path,
    info: &Info,
    time: f64,
    size: Size,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let time = time.clamp(0.0, info.last_moment());
    let mut buffer = Vec::new();
    // 長度不準的檔案可能在那之前就沒有畫面了，往前找最後一格。
    for back in [0.0, 0.5, 5.0] {
        let start = (time - back).max(0.0);
        // 第一格是關鍵畫格，一條執行緒最快，也只要四分之一的記憶體；同時匯入很多影片時很重要。
        let threads = if start > 0.0 { 4 } else { 1 };
        let request = Request { start, fps: info.rate.max(1.0), size, threads, graphics: false };
        let mut reader = Reader::start(program, path, info, request)?;
        let found = reader.next_unless(&mut buffer, cancel)?;
        if found && back == 0.0 {
            return Ok(buffer);
        }
        let mut more = found;
        while more {
            // 後面壞掉也沒關係，要的是還看得到的最後一格。
            more = match reader.next_unless(&mut buffer, cancel) {
                Err(error) if error == CANCELLED => return Err(error),
                result => result == Ok(true),
            };
        }
        if found {
            return Ok(buffer);
        }
    }
    Err("影片裡沒有可以使用的畫面".into())
}

/// 這麼多像素以內直接從頭解到尾，大約不到一秒。
const QUICK: f64 = 6e8;
/// 較長的影片同時取幾張。
const STRIP_WORKERS: usize = 3;

/// 把整支影片平均分成 count 段，依序或不依序交出每一段開頭的小圖：第幾張、時刻、大小與 BGR24。
///
/// 較長或較大的影片只解關鍵畫格，小圖最多早幾秒，但 4K 的長片也能很快填滿時間軸。
pub fn strip(
    program: &Path,
    path: &Path,
    info: &Info,
    count: usize,
    height: u32,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(usize, f64, Size, Vec<u8>),
) -> Result<(), String> {
    let size = info.size_at_height(height);
    let step = info.seconds / count.max(1) as f64;
    if count == 0 || !step.is_finite() || step <= 0.0 {
        return Err("小圖的張數不正確".into());
    }
    let area = f64::from(info.size.width) * f64::from(info.size.height);
    if area * info.rate * info.seconds > QUICK {
        return strip_of_key_pictures(program, path, info, (count, step), size, cancel, sink);
    }
    let request = Request { start: 0.0, fps: 1.0 / step, size, threads: LIVE_THREADS, graphics: false };
    let mut reader = Reader::start(program, path, info, request)?;
    for index in 0..count {
        let mut picture = Vec::new();
        if !reader.next_unless(&mut picture, cancel)? {
            break;
        }
        sink(index, index as f64 * step, size, picture);
    }
    Ok(())
}

fn strip_of_key_pictures(
    program: &Path,
    path: &Path,
    info: &Info,
    (count, step): (usize, f64),
    size: Size,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(usize, f64, Size, Vec<u8>),
) -> Result<(), String> {
    // 先稀疏再補密，還沒取完時整條也已經有畫面。
    let mut order: Vec<usize> = Vec::with_capacity(count);
    for gap in [8, 4, 2, 1] {
        order.extend((0..count).filter(|index| index % gap == 0 && (gap == 8 || index % (gap * 2) != 0)));
    }
    let (next, order) = (AtomicUsize::new(0), &order);
    let (sender, pictures) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..STRIP_WORKERS.min(count) {
            let (sender, next) = (sender.clone(), &next);
            scope.spawn(move || {
                while let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let time = index as f64 * step;
                    let result = key_picture(program, path, info, time, size, cancel);
                    if sender.send((index, time, result)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(sender);
        let mut failure = None;
        let mut done = 0;
        for (index, time, result) in pictures {
            match result {
                Ok(picture) => {
                    done += 1;
                    sink(index, time, size, picture);
                }
                Err(error) if error == CANCELLED => return Err(error),
                Err(error) => failure = Some(error),
            }
        }
        // 有些位置壞掉時，其他的小圖還是有用。
        failure.filter(|_| done == 0).map_or(Ok(()), Err)
    })
}

/// 那個時刻之前最近的關鍵畫格。
fn key_picture(
    program: &Path,
    path: &Path,
    info: &Info,
    time: f64,
    size: Size,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let (scale, layout) = scaling(info, size);
    // 關鍵畫格在指定的時刻之前，不把時間歸零就會被當成太早的畫格丟掉。
    let filters = format!("setpts=0,{scale}");
    let mut command = ffmpeg::command(program);
    command
        .args(["-v", "error", "-nostdin", "-threads", "1", "-skip_frame", "nokey", "-noaccurate_seek"])
        .args(["-ss", &format!("{time:.6}"), "-max_pixels", &MAX_PIXELS.to_string()])
        .args(ffmpeg::media_input(path)?)
        .args(["-map", "0:V:0", "-frames:v", "1", "-vf", &filters, "-f", "rawvideo", "pipe:1"]);
    let raw = ffmpeg::capture(&mut command, cancel, None).map_err(unreadable)?;
    let converter = Converter::new(layout, size, info.pixels.colors);
    if raw.len() != converter.frame_bytes() {
        return Err("這個位置沒有畫面".into());
    }
    let mut picture = vec![0; size.width as usize * size.height as usize * 3];
    converter.run(&raw, &mut picture);
    Ok(picture)
}
