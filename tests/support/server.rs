//! 測試用的下載伺服器與發行檔。只聽這台電腦的連線，不會連上網路。

use mirrorbeat::tools::{checksum, Checksum, Source};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[derive(Clone)]
pub enum Reply {
    File(Vec<u8>),
    /// 說好要送完整的檔案，卻只送出前面幾個位元組就斷線。
    Broken(Vec<u8>, usize),
    /// 送出前面幾個位元組之後就沒有動靜。
    Stuck(Vec<u8>, usize),
    Status(u16),
    Redirect(&'static str),
}

#[derive(Default)]
struct Shared {
    /// 每個路徑接下來的回應，最後一個會一直重複。
    replies: Mutex<HashMap<String, Vec<Reply>>>,
    requests: Mutex<Vec<String>>,
    closed: AtomicBool,
}

pub struct Server {
    address: SocketAddr,
    shared: Arc<Shared>,
}

fn answer(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    let mut request = String::new();
    let mut lines = BufReader::new(stream.try_clone()?);
    while !request.ends_with("\r\n\r\n") && lines.read_line(&mut request)? > 0 {}
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    shared.requests.lock().unwrap().push(request);
    let reply = match shared.replies.lock().unwrap().get_mut(&path) {
        Some(replies) if replies.len() > 1 => replies.remove(0),
        Some(replies) => replies[0].clone(),
        None => Reply::Status(404),
    };
    let head = |stream: &mut TcpStream, status: u16, more: &str| {
        write!(stream, "HTTP/1.1 {status} Test\r\nConnection: close\r\n{more}\r\n")
    };
    match reply {
        Reply::File(data) => {
            head(&mut stream, 200, &format!("Content-Length: {}\r\n", data.len()))?;
            stream.write_all(&data)
        }
        Reply::Broken(data, count) => {
            head(&mut stream, 200, &format!("Content-Length: {}\r\n", data.len()))?;
            stream.write_all(&data[..count])
        }
        Reply::Stuck(data, count) => {
            head(&mut stream, 200, &format!("Content-Length: {}\r\n", data.len()))?;
            stream.write_all(&data[..count])?;
            while !shared.closed.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(20));
            }
            Ok(())
        }
        Reply::Status(status) => head(&mut stream, status, "Content-Length: 0\r\n"),
        Reply::Redirect(place) => head(&mut stream, 302, &format!("Location: {place}\r\nContent-Length: 0\r\n")),
    }
}

impl Server {
    pub fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let shared = Arc::<Shared>::default();
        let inside = shared.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                if inside.closed.load(Ordering::Relaxed) {
                    return;
                }
                let shared = inside.clone();
                thread::spawn(move || stream.and_then(|stream| answer(stream, &shared)));
            }
        });
        Self { address, shared }
    }

    /// 之後有人要 path 時，依序給這些回應。
    pub fn set(&self, path: &str, replies: impl Into<Vec<Reply>>) {
        self.shared.replies.lock().unwrap().insert(path.into(), replies.into());
    }

    /// 發行新版：檔案與公布的檢查碼一起換掉。
    pub fn publish(&self, path: &str, archive: Vec<u8>) {
        let list = format!("{}  other.zip\n{}  {}\n", checksum(b"other"), checksum(&archive), &path[1..]);
        self.set(&format!("{path}.sums"), [Reply::File(list.into())]);
        self.set(path, [Reply::File(archive)]);
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    /// 檢查碼公布在「檔名.sums」的下載位置。
    pub fn source(&self, path: &str) -> Source {
        Source {
            archive: self.url(path),
            checksum: Checksum::Published(self.url(&format!("{path}.sums"))),
        }
    }

    /// 到目前為止收到的完整請求。
    pub fn requests(&self) -> Vec<String> {
        self.shared.requests.lock().unwrap().clone()
    }

    /// 被要過的路徑，看完就重新開始記。
    pub fn asked(&self) -> Vec<String> {
        let requests = std::mem::take(&mut *self.shared.requests.lock().unwrap());
        requests.iter().map(|request| request.split(' ').nth(1).unwrap_or_default().to_owned()).collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address); // 叫醒等待連線的執行緒，讓它結束。
    }
}

/// 沒有壓縮的 ZIP。
pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let crc = |data: &[u8]| {
        !data.iter().fold(u32::MAX, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg()))
        })
    };
    let (mut data, mut directory) = (Vec::new(), Vec::new());
    for (name, content) in files {
        let place = data.len() as u32;
        let mut fields = [0; 8].to_vec(); // 旗標、壓縮方式、時間與日期都是 0。
        fields.extend(crc(content).to_le_bytes());
        fields.extend([(content.len() as u32).to_le_bytes(); 2].concat());
        fields.extend((name.len() as u32).to_le_bytes()); // 檔名的長度，後面兩個位元組是附加欄位的。
        data.extend(b"PK\x03\x04\x14\0");
        data.extend(&fields);
        data.extend(name.as_bytes());
        data.extend(*content);
        directory.extend(b"PK\x01\x02\x14\0\x14\0");
        directory.extend(&fields);
        directory.extend([0; 10]);
        directory.extend(place.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let start = data.len() as u32;
    data.extend(&directory);
    data.extend(b"PK\x05\x06\0\0\0\0");
    data.extend([(files.len() as u16).to_le_bytes(); 2].concat());
    data.extend((directory.len() as u32).to_le_bytes());
    data.extend(start.to_le_bytes());
    data.extend([0; 2]);
    data
}
