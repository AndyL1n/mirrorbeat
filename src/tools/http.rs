//! 下載檔案。連線交給 Windows 內建的 WinHTTP：代理伺服器、加密與憑證都照系統的設定，
//! 安全更新也跟著 Windows 走，不必為了三個檔案多帶一整套網路套件。

use crate::CANCELLED;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

/// 失敗的說明，直接給使用者看。
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub text: String,
    /// 可能只是一時的，馬上再試一次就會好。
    pub again: bool,
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self { text, again: false }
    }
}

/// 收下一塊內容；一起給的是伺服器說的總量，不一定有。
type Receive<'a> = dyn FnMut(&[u8], Option<u64>) -> Result<(), String> + 'a;

#[cfg_attr(not(windows), allow(dead_code))]
enum Event {
    /// 伺服器說的大小；不一定有。
    Size(Option<u64>),
    Data(Vec<u8>),
    End(Result<(), Problem>),
}

#[cfg_attr(not(windows), allow(dead_code))]
struct Address {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse(address: &str) -> Option<Address> {
    let (scheme, rest) = address.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let (host, port) = host.split_once(':').unwrap_or((host, "443"));
    // 沒有加密的連線只留給測試，伺服器就在同一台電腦上。
    let secure = scheme == "https";
    (secure || (scheme == "http" && host == "127.0.0.1")).then_some(Address {
        secure,
        host: host.into(),
        port: port.parse().ok()?,
        path: format!("/{path}"),
    })
}

/// 下載 address，一塊一塊交給 receive。超過 limit 個位元組就停下來。
///
/// 連線在另一個執行緒等待，所以網路卡住時取消也會馬上回來；被留下的執行緒等到逾時就自己結束。
pub fn get(address: &str, limit: u64, cancel: &AtomicBool, receive: &mut Receive) -> Result<(), Problem> {
    let address = parse(address).ok_or_else(|| "下載網址不正確".to_owned())?;
    let too_large = || Problem::from("要下載的檔案比預期大得多，已經停止。".to_owned());
    let (sender, events) = sync_channel(8);
    thread::spawn(move || {
        let result = request(&address, &sender);
        let _ = sender.send(Event::End(result));
    });
    let (mut done, mut total) = (0, None);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.to_owned().into());
        }
        match events.recv_timeout(Duration::from_millis(50)) {
            Ok(Event::Size(size)) => {
                if size.is_some_and(|size| size > limit) {
                    return Err(too_large());
                }
                total = size;
            }
            Ok(Event::Data(data)) => {
                done += data.len() as u64;
                if done > limit {
                    return Err(too_large());
                }
                receive(&data, total)?;
            }
            Ok(Event::End(result)) => {
                result?;
                // 中途斷線時，WinHTTP 不一定會回報錯誤。
                if total.is_some_and(|total| total != done) {
                    return Err(Problem { text: "下載到一半就斷線了，請再試一次。".into(), again: true });
                }
                return Ok(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("下載時發生未預期的錯誤。".to_owned().into()),
        }
    }
}

#[cfg(not(windows))]
fn request(_: &Address, _: &std::sync::mpsc::SyncSender<Event>) -> Result<(), Problem> {
    Err("一鍵安裝目前只支援 Windows，請自行安裝。".to_owned().into())
}

#[cfg(windows)]
use system::request;

#[cfg(windows)]
mod system {
    use super::{Address, Event, Problem};
    use std::{ffi::c_void, io, ptr::null, ptr::null_mut, sync::mpsc::SyncSender};
    use windows_sys::Win32::Networking::WinHttp::*;

    /// 各階段最多等多久（毫秒）：查名稱、連線、送出、收到下一塊。
    const TIMEOUTS: [i32; 4] = [20_000, 20_000, 30_000, 30_000];

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn explain() -> Problem {
        let code = io::Error::last_os_error().raw_os_error().unwrap_or_default() as u32;
        let text = match code {
            ERROR_WINHTTP_SECURE_FAILURE
            | ERROR_WINHTTP_SECURE_CHANNEL_ERROR
            | ERROR_WINHTTP_SECURE_CERT_DATE_INVALID
            | ERROR_WINHTTP_SECURE_CERT_CN_INVALID
            | ERROR_WINHTTP_SECURE_INVALID_CA
            | ERROR_WINHTTP_SECURE_INVALID_CERT
            | ERROR_WINHTTP_SECURE_CERT_REVOKED
            | ERROR_WINHTTP_SECURE_CERT_REV_FAILED
            | ERROR_WINHTTP_SECURE_CERT_WRONG_USAGE => {
                "無法確認下載網站的安全憑證，可能是防毒軟體或公司網路攔截了連線。也請確認電腦的日期與時間正確。"
            }
            ERROR_WINHTTP_CONNECTION_ERROR | ERROR_WINHTTP_INVALID_SERVER_RESPONSE => "下載時斷線了，請檢查網路後再試一次。",
            _ => "連不上下載網站，請檢查網路、防火牆或 VPN。",
        };
        Problem {
            text: format!("{text}（錯誤代碼 {code}）"),
            again: code == ERROR_WINHTTP_CONNECTION_ERROR,
        }
    }

    fn open(handle: *mut c_void) -> Result<Handle, Problem> {
        if handle.is_null() { Err(explain()) } else { Ok(Handle(handle)) }
    }

    fn check(result: i32) -> Result<(), Problem> {
        if result == 0 { Err(explain()) } else { Ok(()) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// 回應標頭裡的數字；沒有這個標頭就是 None。
    fn number(request: &Handle, header: u32) -> Option<u32> {
        let (mut value, mut size) = (0_u32, size_of::<u32>() as u32);
        let kind = header | WINHTTP_QUERY_FLAG_NUMBER;
        let found = unsafe {
            WinHttpQueryHeaders(request.0, kind, null(), (&raw mut value).cast(), &mut size, null_mut())
        };
        (found != 0).then_some(value)
    }

    pub fn request(address: &Address, events: &SyncSender<Event>) -> Result<(), Problem> {
        // 只報上程式名稱，不帶任何和使用者有關的資料。
        let (agent, host) = (wide("MirrorBeat"), wide(&address.host));
        let (method, path) = (wide("GET"), wide(&address.path));
        // 同一台電腦上的測試伺服器不必問代理伺服器，才不會為了找它而連上網路。
        let (access, secure) = if address.secure {
            (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE)
        } else {
            (WINHTTP_ACCESS_TYPE_NO_PROXY, 0)
        };
        let session = open(unsafe { WinHttpOpen(agent.as_ptr(), access, null(), null(), 0) })?;
        let [resolve, connect, send, receive] = TIMEOUTS;
        check(unsafe { WinHttpSetTimeouts(session.0, resolve, connect, send, receive) })?;
        let connection = open(unsafe { WinHttpConnect(session.0, host.as_ptr(), address.port, 0) })?;
        // 預設會跟著轉址，但不會從加密的連線轉到沒有加密的。
        let request = open(unsafe {
            WinHttpOpenRequest(connection.0, method.as_ptr(), path.as_ptr(), null(), null(), null(), secure)
        })?;
        check(unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) })?;
        check(unsafe { WinHttpReceiveResponse(request.0, null_mut()) })?;
        match number(&request, WINHTTP_QUERY_STATUS_CODE) {
            Some(200) => {}
            Some(407) => return Err("這個網路的代理伺服器要求登入，沒有辦法自動下載。".to_owned().into()),
            status => {
                let status = status.unwrap_or_default();
                return Err(Problem {
                    text: format!("下載網站現在不提供這個檔案，請過一會兒再試。（HTTP {status}）"),
                    again: status >= 500,
                });
            }
        }
        let size = number(&request, WINHTTP_QUERY_CONTENT_LENGTH).map(u64::from);
        // 送不出去就是另一邊已經取消或放棄了。
        let mut wanted = events.send(Event::Size(size)).is_ok();
        while wanted {
            let mut data = vec![0_u8; 1 << 16];
            let mut count = 0;
            check(unsafe {
                WinHttpReadData(request.0, data.as_mut_ptr().cast(), data.len() as u32, &mut count)
            })?;
            if count == 0 {
                break;
            }
            data.truncate(count as usize);
            wanted = events.send(Event::Data(data)).is_ok();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encrypted_addresses_and_this_computer_are_accepted() {
        let address = parse("https://github.com/owner/name?x=1").unwrap();
        assert_eq!((address.secure, &*address.host, address.port, &*address.path), (true, "github.com", 443, "/owner/name?x=1"));
        let address = parse("http://127.0.0.1:8080/file.zip").unwrap();
        assert_eq!((address.secure, &*address.host, address.port, &*address.path), (false, "127.0.0.1", 8080, "/file.zip"));
        for text in [
            "", "github.com/file", "http://github.com/file", "http://127.0.0.1.example/file", "ftp://127.0.0.1/file",
            "file:///C:/file", "https://github.com", "https://github.com:port/file",
        ] {
            assert!(parse(text).is_none(), "{text}");
            let result = get(text, 1, &AtomicBool::new(false), &mut |_, _| Ok(()));
            assert_eq!(result.unwrap_err().text, "下載網址不正確");
        }
    }
}
