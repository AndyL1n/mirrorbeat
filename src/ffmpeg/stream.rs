//! 一邊執行一邊讀取輸出的 FFmpeg。放掉就立刻結束，不會留下還佔著檔案的程式。

use super::tail;
use std::{
    fs::File,
    io::{self, Read},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// 錯誤訊息只留最後這一段。壞掉的檔案能讓 FFmpeg 抱怨個不停。
const MESSAGE: usize = 16 << 10;
/// 一格 4K 畫面有 12 到 25 MB。系統預設的 pipe 只有幾 KB，兩邊會把時間都花在互相等待。
#[cfg(windows)]
const PIPE: u32 = 4 << 20;

pub struct Stream {
    process: Arc<Process>,
    message: Option<JoinHandle<Vec<u8>>>,
}

struct Process {
    child: Mutex<Child>,
    #[cfg(windows)]
    job: Option<job::Job>,
    ended: AtomicBool,
    stopped: AtomicBool,
}

/// 從別的執行緒結束它。讀取的那一邊會馬上讀到結尾。
#[derive(Clone)]
pub struct Stopper(Arc<Process>);

impl Stopper {
    /// 立刻連同子程序啟動的程式一起結束。Chocolatey 與 Scoop 的 ffmpeg 是轉接程式。
    pub fn stop(&self) {
        let process = &self.0;
        if process.ended.load(Ordering::Acquire) || process.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(windows)]
        if let Some(job) = &process.job {
            job.end();
            return;
        }
        super::kill(&mut process.child());
    }

    pub fn is_stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }
}

impl Process {
    fn child(&self) -> MutexGuard<'_, Child> {
        self.child.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl Stream {
    /// 啟動後交出標準輸出。標準輸入與錯誤訊息都已經接好。
    pub fn start(command: &mut Command) -> Result<(Self, File), String> {
        let failed = |error: io::Error| format!("無法啟動 FFmpeg：{error}");
        let (output, writer) = pipe().map_err(failed)?;
        let child = command.stdin(Stdio::null()).stdout(writer).stderr(Stdio::piped()).spawn();
        // 寫入端只能留在 FFmpeg 手上，它結束時這裡才讀得到結尾。
        command.stdout(Stdio::null());
        let mut child = child.map_err(failed)?;
        let mut errors = child.stderr.take().expect("已設為 pipe");
        let process = Process {
            #[cfg(windows)]
            job: job::Job::holding(&child),
            child: Mutex::new(child),
            ended: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        };
        let message = Some(thread::spawn(move || last_part(&mut errors)));
        Ok((Self { process: Arc::new(process), message }, output))
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.process.clone())
    }

    /// 等它自己結束。失敗時回傳它最後說的話，被中途結束時是 [`crate::CANCELLED`]。
    pub fn finish(&mut self) -> Result<(), String> {
        let status = loop {
            // 每次只借用一下，別的執行緒才能隨時把它結束。
            if let Some(status) = self.process.child().try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            thread::sleep(Duration::from_millis(1));
        };
        self.process.ended.store(true, Ordering::Release);
        let message = self.message.take().and_then(|message| message.join().ok()).unwrap_or_default();
        if self.process.stopped.load(Ordering::Acquire) {
            Err(crate::CANCELLED.into())
        } else if status.success() {
            Ok(())
        } else {
            Err(tail(&message))
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if !self.process.ended.load(Ordering::Acquire) {
            self.stopper().stop();
            // 等它放開檔案，之後才能刪除或覆蓋。
            let _ = self.process.child().wait();
            self.process.ended.store(true, Ordering::Release);
        }
    }
}

fn last_part(input: &mut impl Read) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut block = [0; 4096];
    while let Ok(count @ 1..) = input.read(&mut block) {
        kept.extend_from_slice(&block[..count]);
        if kept.len() > 2 * MESSAGE {
            kept.drain(..kept.len() - MESSAGE);
        }
    }
    kept
}

#[cfg(windows)]
fn pipe() -> io::Result<(File, Stdio)> {
    use std::{
        ffi::c_void,
        os::windows::io::{FromRawHandle, OwnedHandle, RawHandle},
        ptr,
    };
    unsafe extern "system" {
        fn CreatePipe(read: *mut RawHandle, write: *mut RawHandle, attributes: *const c_void, size: u32) -> i32;
    }
    let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: 兩個位置都有效；成功時拿到的 handle 歸這裡所有，各交給一個擁有者。
    unsafe {
        if CreatePipe(&mut read, &mut write, ptr::null(), PIPE) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((File::from_raw_handle(read), OwnedHandle::from_raw_handle(write).into()))
    }
}

#[cfg(not(windows))]
fn pipe() -> io::Result<(File, Stdio)> {
    let (read, write) = io::pipe()?;
    Ok((std::os::fd::OwnedFd::from(read).into(), write.into()))
}

/// 工作物件：結束時整個程序樹一起結束，連這個程式當掉時也一樣。
/// 拉動播放頭時一秒可能要換好幾次位置，每次另外啟動 taskkill 太慢。
#[cfg(windows)]
mod job {
    use std::{
        ffi::c_void,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
        process::Child,
        ptr,
    };

    const EXTENDED_LIMITS: i32 = 9;
    const KILL_ON_CLOSE: u32 = 0x2000;

    /// JOBOBJECT_EXTENDED_LIMIT_INFORMATION。只用到 flags，其他欄位維持零。
    #[repr(C)]
    #[derive(Default)]
    struct Limits {
        times: [i64; 2],
        flags: u32,
        working_set: [usize; 2],
        processes: u32,
        affinity: usize,
        classes: [u32; 2],
        counters: [u64; 6],
        memory: [usize; 4],
    }

    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> RawHandle;
        fn SetInformationJobObject(job: RawHandle, class: i32, information: *const c_void, length: u32) -> i32;
        fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
        fn TerminateJobObject(job: RawHandle, code: u32) -> i32;
    }

    pub struct Job(OwnedHandle);

    impl Job {
        /// 系統不讓程式加入工作物件時是 None，改用原本的方式結束。
        pub fn holding(child: &Child) -> Option<Self> {
            let limits = Limits { flags: KILL_ON_CLOSE, ..Default::default() };
            // SAFETY: 結構與長度和 Windows 的定義相同，handle 在使用期間都有效。
            unsafe {
                let job = CreateJobObjectW(ptr::null(), ptr::null());
                if job.is_null() {
                    return None;
                }
                let job = Self(OwnedHandle::from_raw_handle(job));
                let (handle, length) = (job.0.as_raw_handle(), size_of::<Limits>() as u32);
                let ready = SetInformationJobObject(handle, EXTENDED_LIMITS, (&raw const limits).cast(), length) != 0
                    && AssignProcessToJobObject(handle, child.as_raw_handle()) != 0;
                ready.then_some(job)
            }
        }

        pub fn end(&self) {
            // SAFETY: handle 有效。
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }
    }

    #[cfg(all(test, target_pointer_width = "64"))]
    #[test]
    fn limits_have_the_layout_windows_expects() {
        assert_eq!(size_of::<Limits>(), 144);
        assert_eq!(std::mem::offset_of!(Limits, flags), 16);
        assert_eq!(std::mem::offset_of!(Limits, counters), 64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_of_endless_complaints_is_kept() {
        let mut text = vec![b'x'; 200 << 10];
        text.extend(b"\nthe reason");
        let kept = last_part(&mut text.as_slice());
        assert!(kept.len() <= 2 * MESSAGE && kept.ends_with(b"the reason"), "{}", kept.len());
    }

    #[test]
    #[cfg(windows)]
    fn programs_started_by_the_child_end_with_it() {
        use std::time::Instant;
        let folder = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let mut shell = super::super::command(&folder.join("cmd.exe"));
        // 後面的 rem 讓 cmd 留下來等 ping，才會真的有兩層。
        shell.args(["/d", "/c"]).arg(folder.join("PING.EXE")).args(["-n", "60", "127.0.0.1", "&", "rem"]);
        for by_dropping in [false, true] {
            let (mut stream, mut output) = Stream::start(&mut shell).unwrap();
            output.read_exact(&mut [0; 1]).unwrap();
            let started = Instant::now();
            if by_dropping {
                drop(stream);
            } else {
                stream.stopper().stop();
                assert_eq!(stream.finish(), Err(crate::CANCELLED.into()));
            }
            // 只要還有任何一個程式握著寫入端，就讀不到結尾。
            output.read_to_end(&mut Vec::new()).unwrap();
            assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        }
        assert!(Stream::start(&mut Command::new(folder.join("沒有這個程式.exe"))).is_err());
    }
}
