//! 音樂素材庫：每首歌保存完整的原始檔，底下可以有很多個剪好的片段，跨專案重複使用。
//!
//! ```text
//! <素材庫>/<歌曲代號>/track.json      曲名、來源、各片段的起訖點與分析好的拍點
//!                   /source.mp3      原始檔，不轉檔
//!                   /clip_xxxx.wav   剪好的片段；不見了可以從原始檔重新剪出來
//! ```
//!
//! 每首歌各有自己的 track.json：一個檔案壞掉只影響那一首，不會整個素材庫都打不開。
//! 格式與鎖檔都和 Python 版相同，兩個版本可以共用同一個素材庫。

use crate::{
    audio::{self, Analysis},
    ffmpeg, files,
    lock::Lock,
    photo::has_extension,
    project::{analysis, bpm_hint, number, second, text, whole, Pulse, MAX_FILE},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const VERSION: u32 = 1;
const INDEX: &str = "track.json";
/// 只留聲音，不把整支影片搬進來。
const VIDEOS: [&str; 5] = ["mp4", "mov", "mkv", "webm", "avi"];
/// 起訖點相差不到這個秒數就算同一段。
const SAME: f64 = 0.005;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: String,
    pub name: String,
    /// 在整首歌裡的起訖秒數。
    pub range: (f64, f64),
    /// 指定的 BPM；0 是自動。
    pub bpm_hint: f64,
    /// 分析過就記著，再次使用不必重新分析。
    pub analysis: Option<Analysis>,
    /// 剪好的檔案；空的代表要重新剪。
    file: String,
    added: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    /// YouTube 影片代號；其他來源是空的。
    pub youtube: String,
    pub duration: f64,
    pub clips: Vec<Clip>,
    /// 整首的拍點，與當時指定的 BPM（0 是自動）。分析過一次就記著。
    pub pulse: Option<Pulse>,
    pub bpm_hint: f64,
    file: String,
    added: f64,
}

#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|letter| matches!(letter, b'0'..=b'9' | b'a'..=b'f'))
}

/// 內容或影片代號的雜湊。通過檢查的代號不可能是別的路徑。
fn is_track_id(text: &str) -> bool {
    text.strip_prefix("f_").or_else(|| text.strip_prefix("yt_")).is_some_and(|digest| is_hex(digest, 24))
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
}

fn is_source_file(name: &str) -> bool {
    name.strip_prefix("source.").is_some_and(|extension| extension.len() <= 5 && is_word(extension))
}

fn is_clip_file(name: &str) -> bool {
    name.strip_prefix("clip_").and_then(|rest| rest.strip_suffix(".wav")).is_some_and(|id| is_hex(id, 8))
}

/// 這個檔案是不是素材庫自己命名的。使用者可能在裡面放了自己的東西。
fn is_ours(name: &str) -> bool {
    let partial = name.strip_prefix("source.").and_then(|rest| rest.strip_suffix(".tmp")).is_some_and(is_word);
    name == INDEX || name.strip_suffix(".tmp") == Some(INDEX) || partial || is_source_file(name) || is_clip_file(name)
}

/// 不會重複的短代號。
fn random(length: usize) -> String {
    let number = RandomState::new().build_hasher().finish();
    format!("{number:016x}")[..length].to_owned()
}

pub(crate) fn hexadecimal(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn youtube_id(video: &str) -> String {
    format!("yt_{}", &hexadecimal(&Sha256::digest(video.as_bytes()))[..24])
}

fn content_id(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let describe = |error: io::Error| format!("無法讀取 {}：{error}", path.display());
    let mut file = File::open(path).map_err(describe)?;
    let mut buffer = vec![0; 1 << 20];
    let mut hasher = Sha256::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::CANCELLED.into());
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(describe(error)),
        }
    }
    Ok(format!("f_{}", &hexadecimal(&hasher.finalize())[..24]))
}

/// 去掉多餘的空白並限制長度。
fn tidy(name: &str, limit: usize) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    name.chars().take(limit).collect::<String>().trim_end().to_owned()
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |time| time.as_secs_f64())
}

fn is_same(first: (f64, f64), second: (f64, f64)) -> bool {
    (first.0 - second.0).abs() < SAME && (first.1 - second.1).abs() < SAME
}

/// 真正的資料夾；捷徑（符號連結、junction）可能指到別處。
fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// 影片只取出音軌，原樣搬過來不重新壓縮。
fn take_sound(program: &Path, input: &Path, output: &Path, cancel: &AtomicBool) -> Result<(), String> {
    ffmpeg::check(program)?;
    let mut command = ffmpeg::command(program);
    command
        .args(["-y", "-v", "error", "-nostdin"])
        .args(ffmpeg::media_input(input)?)
        .args(["-map", "0:a:0", "-vn", "-c:a", "copy", "-f", "matroska"])
        .arg(output);
    ffmpeg::capture(&mut command, cancel, None).map(|_| ()).map_err(|error| {
        if error == crate::CANCELLED {
            error
        } else {
            format!("這支影片沒有可用的聲音：{error}")
        }
    })
}

impl Clip {
    /// 是不是整首歌的這一段。
    pub fn is_at(&self, range: (f64, f64)) -> bool {
        is_same(self.range, range)
    }

    fn read(value: &Value) -> Option<Self> {
        let range = (second(&value["start"])?, second(&value["end"])?);
        let id = value["id"].as_str().filter(|id| is_hex(id, 8) && range.0 < range.1)?;
        Some(Self {
            id: id.into(),
            name: text(&value["name"], 200).filter(|name| !name.is_empty()).unwrap_or_else(|| "片段".into()),
            range,
            bpm_hint: bpm_hint(value),
            analysis: analysis(value),
            file: value["file"].as_str().filter(|file| is_clip_file(file)).unwrap_or_default().into(),
            added: number(&value["added"], 0.0, 1e12).unwrap_or(0.0),
        })
    }

    pub fn describe(&self) -> Value {
        let analysis = self.analysis.as_ref();
        json!({
            "id": self.id,
            "name": self.name,
            "start": self.range.0,
            "end": self.range.1,
            "file": self.file,
            "added": self.added,
            "bpm": analysis.map(|analysis| analysis.bpm),
            "bpm_hint": self.bpm_hint,
            "beats": analysis.map_or(&[][..], |analysis| &analysis.beats),
            "duration": analysis.map_or(0.0, |analysis| analysis.duration),
        })
    }
}

impl Track {
    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.clips.iter().find(|clip| clip.id == id)
    }

    pub fn describe(&self) -> Value {
        let mut value = json!({
            "version": VERSION,
            "id": self.id,
            "title": self.title,
            "file": self.file,
            "yt": self.youtube,
            "added": self.added,
            "duration": self.duration,
            "clips": self.clips.iter().map(Clip::describe).collect::<Vec<_>>(),
        });
        if self.pulse.is_some() {
            value["bpm_hint"] = json!(self.bpm_hint);
            Pulse::describe(self.pulse.as_ref(), &mut value);
        }
        value
    }
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    // ------------------------------------------------------------ 讀寫

    fn folder(&self, id: &str) -> Result<PathBuf, String> {
        if is_track_id(id) {
            Ok(self.root.join(id))
        } else {
            Err("素材庫的歌曲代號不正確".into())
        }
    }

    /// 一首歌；檔案壞掉、來源檔不見或由更新的版本寫成就是 None。
    pub fn track(&self, id: &str) -> Option<Track> {
        let folder = self.folder(id).ok()?;
        let index = folder.join(INDEX);
        if fs::metadata(&index).ok()?.len() > MAX_FILE {
            return None;
        }
        let data: Value = serde_json::from_slice(&fs::read(index).ok()?).ok()?;
        if !data.is_object() || whole(&data["version"], 0, u32::MAX).unwrap_or(0) > VERSION {
            return None;
        }
        let file = data["file"].as_str().filter(|file| is_source_file(file) && folder.join(file).is_file())?;
        Some(Track {
            id: id.into(),
            title: text(&data["title"], 300).filter(|title| !title.is_empty()).unwrap_or_else(|| "未命名".into()),
            file: file.into(),
            youtube: text(&data["yt"], 20).unwrap_or_default(),
            added: number(&data["added"], 0.0, 1e12).unwrap_or(0.0),
            duration: second(&data["duration"]).unwrap_or(0.0),
            clips: data["clips"].as_array().into_iter().flatten().filter_map(Clip::read).collect(),
            pulse: Pulse::read(&data),
            bpm_hint: bpm_hint(&data),
        })
    }

    fn existing(&self, id: &str) -> Result<Track, String> {
        self.track(id).ok_or_else(|| "這首歌已經不在素材庫裡".into())
    }

    fn write(&self, track: &Track) -> Result<(), String> {
        files::replace(&self.folder(&track.id)?.join(INDEX), format!("{:#}", track.describe()).as_bytes())
            .map_err(|error| format!("無法寫入音樂素材庫：{error}"))
    }

    /// 同時開兩個程式時，避免互相蓋掉對方剛存的片段。
    fn lock(&self) -> Result<Lock, String> {
        fs::create_dir_all(&self.root).map_err(|error| format!("無法建立音樂素材庫：{error}"))?;
        Lock::wait(&self.root.join("library.lock"), Duration::from_secs(5))
            .ok_or_else(|| "音樂素材庫正由另一個視窗使用，請稍後再試".into())
    }

    fn edit<T>(&self, id: &str, change: impl FnOnce(&mut Track) -> Result<T, String>) -> Result<T, String> {
        self.folder(id)?;
        let _lock = self.lock()?;
        let mut track = self.existing(id)?;
        let result = change(&mut track)?;
        self.write(&track)?;
        Ok(result)
    }

    // ------------------------------------------------------------ 查詢

    /// 全部歌曲，新加入的在前面。
    pub fn tracks(&self) -> Vec<Track> {
        let entries = fs::read_dir(&self.root).into_iter().flatten().flatten();
        let mut tracks: Vec<Track> = entries.filter_map(|entry| self.track(entry.file_name().to_str()?)).collect();
        tracks.sort_by(|first, second| second.added.total_cmp(&first.added));
        tracks
    }

    /// 素材庫的資料夾；第一次加入音樂時才會建立。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 原始音源的位置。
    pub fn source(&self, track: &Track) -> PathBuf {
        self.root.join(&track.id).join(&track.file)
    }

    /// 之前下載過的 YouTube 影片。
    pub fn find_youtube(&self, video: &str) -> Option<Track> {
        self.track(&youtube_id(video)).filter(|_| !video.is_empty())
    }

    /// 這個檔案屬於素材庫的哪一首；不在素材庫裡就是 None。
    pub fn owner(&self, path: &Path) -> Option<String> {
        let (path, root) = (path.canonicalize().ok()?, self.root.canonicalize().ok()?);
        let inside: Vec<_> = path.strip_prefix(root).ok()?.iter().collect();
        match inside[..] {
            [folder, _] => folder.to_str().filter(|id| is_track_id(id)).map(str::to_owned),
            _ => None,
        }
    }

    /// 內容和這個檔案一樣的歌。專案有自己的一份副本，代號又不一定由內容算出來（例如 YouTube 的），
    /// 只能比對內容；大小不同的不必讀，所以很快。
    pub fn find_copy(&self, path: &Path, cancel: &AtomicBool) -> Option<Track> {
        if let Some(id) = self.owner(path) {
            return self.track(&id);
        }
        self.tracks().into_iter().find(|track| files::same_content(&self.source(track), path, cancel))
    }

    /// 歌曲數、片段數與佔用的位元組。
    pub fn stats(&self) -> (usize, usize, u64) {
        let tracks = self.tracks();
        let size = |track: &Track| -> u64 {
            let entries = fs::read_dir(self.root.join(&track.id)).into_iter().flatten().flatten();
            entries.filter_map(|entry| entry.metadata().ok()).filter(fs::Metadata::is_file).map(|file| file.len()).sum()
        };
        let clips = tracks.iter().map(|track| track.clips.len()).sum();
        (tracks.len(), clips, tracks.iter().map(size).sum())
    }

    // ------------------------------------------------------------ 歌曲

    /// 把完整的音樂檔複製進素材庫。同一首（內容相同或同一支 YouTube 影片）只留一份，
    /// 已經有了就直接回傳原本那首。title 沒給就用檔名；youtube 是影片代號。
    pub fn add(
        &self,
        path: &Path,
        program: &Path,
        title: Option<&str>,
        youtube: Option<&str>,
        cancel: &AtomicBool,
        report: &dyn Fn(&str),
    ) -> Result<Track, String> {
        if !has_extension(path, &audio::EXTENSIONS) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!("不支援的音樂格式：{name}"));
        }
        if let Some(track) = self.owner(path).and_then(|id| self.track(&id)) {
            return Ok(track);
        }
        report("讀取音樂檔…");
        let id = match youtube.filter(|video| !video.is_empty()) {
            Some(video) => youtube_id(video),
            None => content_id(path, cancel)?,
        };
        if let Some(track) = self.track(&id) {
            return Ok(track);
        }
        report("加入音樂素材庫…");
        let folder = self.folder(&id)?;
        fs::create_dir_all(&folder).map_err(|error| format!("無法建立音樂素材庫：{error}"))?;
        let partial = folder.join(format!("source.{}.tmp", random(5)));
        let work = || {
            // 複製大檔案時不佔著鎖，另一個視窗才能同時存別首歌的片段。
            let video = has_extension(path, &VIDEOS);
            if video {
                take_sound(program, path, &partial, cancel)?;
            } else {
                files::copy(path, &partial, cancel)?;
            }
            let duration = audio::duration(program, &partial, cancel)?;
            let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let title = title.map(|title| tidy(title, 300)).filter(|title| !title.is_empty());
            let track = Track {
                id: id.clone(),
                title: title.unwrap_or_else(|| tidy(&stem, 300)),
                file: format!("source.{}", if video { "mka" } else { &extension }),
                youtube: youtube.unwrap_or_default().into(),
                added: now(),
                duration,
                clips: Vec::new(),
                pulse: None,
                bpm_hint: 0.0,
            };
            let _lock = self.lock()?;
            if let Some(track) = self.track(&id) {
                let _ = fs::remove_file(&partial); // 另一個視窗剛好先加好了。
                return Ok(track);
            }
            let source = self.source(&track);
            fs::rename(&partial, source).map_err(|error| format!("無法寫入音樂素材庫：{error}"))?;
            self.write(&track)?;
            self.existing(&id)
        };
        let result = work();
        if result.is_err() {
            let _ = fs::remove_file(&partial);
            let _ = fs::remove_dir(&folder); // 還是空的才刪得掉。
        }
        result
    }

    /// 修改曲名；有給 clip 就是修改那個片段的名稱。空的名稱不會寫入。
    pub fn rename(&self, id: &str, clip: Option<&str>, name: &str) -> Result<(), String> {
        let name = tidy(name, 200);
        if name.is_empty() {
            return Ok(());
        }
        self.edit(id, |track| {
            match clip {
                Some(clip) => find(track, clip)?.name = name,
                None => track.title = name,
            }
            Ok(())
        })
    }

    /// 刪掉整首歌，包含所有片段。只刪自己命名的檔案，也不跟著連結跑到別處。
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        let _lock = self.lock()?;
        if !is_real_folder(&folder) {
            return Ok(());
        }
        let work = || -> io::Result<()> {
            let mut names = Vec::new();
            for entry in fs::read_dir(&folder)? {
                names.extend(entry?.file_name().into_string().ok().filter(|name| is_ours(name)));
            }
            // 改成同一個名稱什麼都不會變，但檔案正被別的程式開著時會失敗；
            // 先全部試過再刪，這首歌才不會只剩下一半。
            names.iter().try_for_each(|name| fs::rename(folder.join(name), folder.join(name)))?;
            names.sort_by_key(|name| (name == INDEX, !name.starts_with("source")));
            names.iter().try_for_each(|name| fs::remove_file(folder.join(name)))
        };
        // 防毒軟體或剛取消的解碼可能還開著檔案，多試一會兒。
        let started = Instant::now();
        let mut result = work();
        while result.is_err() && started.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(50));
            result = work();
        }
        result.map_err(|error| format!("檔案可能正在使用中，請稍後再試：{error}"))?;
        let _ = fs::remove_dir(&folder); // 裡面有使用者自己放的東西就留著。
        Ok(())
    }

    // ------------------------------------------------------------ 片段

    /// 存一個片段，wav 是剪好的檔案，複製一份進素材庫。replace 是要覆蓋的片段；
    /// 沒有指定時，起訖點一樣的已經有了就不重複存，除非取了別的名字：那是另一個片段，不能改掉原本的名稱。
    /// name 可以留空。
    pub fn save_clip(
        &self,
        id: &str,
        (start, end): (f64, f64),
        wav: &Path,
        name: &str,
        replace: Option<&str>,
    ) -> Result<Clip, String> {
        let round = |time: f64| (time * 1000.0).round() / 1000.0;
        let range = (round(start), round(end));
        if !(range.0 >= 0.0 && range.0 < range.1 && range.1 <= 86400.0) {
            return Err("音樂片段的起訖不正確".into());
        }
        let name = tidy(name, 200);
        let folder = self.folder(id)?;
        let _lock = self.lock()?;
        let mut track = self.existing(id)?;
        let is_known = |clip: &&Clip| clip.is_at(range) && (name.is_empty() || clip.name == name);
        if let Some(clip) = track.clips.iter().find(is_known).filter(|_| replace.is_none()) {
            return Ok(clip.clone());
        }
        let file = format!("clip_{}.wav", random(8));
        let path = folder.join(&file);
        files::copy(wav, &path, &AtomicBool::new(false))?;
        let place = track.clips.iter().position(|clip| Some(&*clip.id) == replace).unwrap_or_else(|| {
            let used = |number: &u32| track.clips.iter().any(|clip| clip.name == format!("片段 {number}"));
            let number = (1..).find(|number| !used(number)).unwrap_or_default();
            track.clips.push(Clip {
                id: random(8),
                name: format!("片段 {number}"),
                range: (0.0, 0.0),
                bpm_hint: 0.0,
                analysis: None,
                file: String::new(),
                added: now(),
            });
            track.clips.len() - 1
        });
        let clip = &mut track.clips[place];
        if !name.is_empty() {
            clip.name = name;
        }
        if !is_same(clip.range, range) {
            // 段落變了，原本的拍點就不能用了。
            clip.analysis = None;
            clip.bpm_hint = 0.0;
        }
        clip.range = range;
        let old = std::mem::replace(&mut clip.file, file);
        let clip = clip.clone();
        // 索引寫好才刪舊的；反過來的話，中途失敗會留下指向不見的檔案的片段。
        match self.write(&track) {
            Ok(()) => discard(&folder, &old),
            Err(error) => {
                let _ = fs::remove_file(path);
                return Err(error);
            }
        }
        Ok(clip)
    }

    pub fn remove_clip(&self, id: &str, clip: &str) -> Result<(), String> {
        let file = self.edit(id, |track| {
            let place = track.clips.iter().position(|other| other.id == clip);
            Ok(place.map(|place| track.clips.remove(place).file))
        })?;
        discard(&self.folder(id)?, &file.unwrap_or_default());
        Ok(())
    }

    /// 片段的音訊檔；不見了就從原始檔重新剪一份。
    pub fn clip_file(&self, id: &str, clip: &str, program: &Path, cancel: &AtomicBool) -> Result<PathBuf, String> {
        let folder = self.folder(id)?;
        let mut track = self.existing(id)?;
        let source = self.source(&track);
        let found = find(&mut track, clip)?;
        if !found.file.is_empty() && folder.join(&found.file).is_file() {
            return Ok(folder.join(&found.file));
        }
        let file = format!("clip_{}.wav", random(8));
        let path = folder.join(&file);
        let result = audio::extract(program, &source, found.range, &path, cancel)
            .and_then(|()| self.edit(id, |track| find(track, clip).map(|clip| clip.file = file)));
        if result.is_err() {
            let _ = fs::remove_file(&path);
        }
        result.map(|()| path)
    }

    /// 記住整首歌的拍點，之後不管用哪一段都不必重新分析。
    pub fn set_pulse(&self, id: &str, bpm_hint: f64, pulse: &Pulse) -> Result<(), String> {
        let round = |beat: &f64| (beat * 10_000.0).round() / 10_000.0;
        self.edit(id, |track| {
            track.bpm_hint = bpm_hint;
            track.pulse = Some(Pulse {
                beats: pulse.beats.iter().map(round).collect::<Vec<_>>().into(),
                ..*pulse
            });
            Ok(())
        })
    }

    /// 記住分析好的拍點，下次使用就不必重新分析。range 對不上代表片段已經改過，不寫入。
    pub fn set_analysis(
        &self,
        id: &str,
        clip: &str,
        range: (f64, f64),
        bpm_hint: f64,
        analysis: &Analysis,
    ) -> Result<(), String> {
        let round = |beat: &f64| (beat * 10_000.0).round() / 10_000.0;
        self.edit(id, |track| {
            let clip = find(track, clip)?;
            if is_same(clip.range, range) {
                clip.bpm_hint = bpm_hint;
                clip.analysis = Some(Analysis {
                    beats: analysis.beats.iter().map(round).collect(),
                    ..*analysis
                });
            }
            Ok(())
        })
    }
}

fn find<'a>(track: &'a mut Track, clip: &str) -> Result<&'a mut Clip, String> {
    track.clips.iter_mut().find(|other| other.id == clip).ok_or_else(|| "這個片段已經不在素材庫裡".into())
}

/// 刪掉用不到的片段檔。刪不掉只是多佔一點空間，刪除整首時會一起清掉。
fn discard(folder: &Path, file: &str) {
    if is_clip_file(file) {
        let _ = fs::remove_file(folder.join(file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    const ID: &str = "f_aaaaaaaaaaaaaaaaaaaaaaaa";
    static GO: AtomicBool = AtomicBool::new(false);

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("mirrorbeat_library_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn library(&self) -> Library {
            Library::new(self.0.join("music"))
        }

        /// 一首不必經過 FFmpeg 就放好的歌。
        fn library_with_song(&self) -> Library {
            let library = self.library();
            fs::create_dir_all(library.root.join(ID)).unwrap();
            fs::write(library.root.join(ID).join("source.wav"), b"song").unwrap();
            self.index(&json!({}));
            library
        }

        fn index(&self, extra: &Value) {
            let mut data = json!({ "version": 1, "title": "歌", "file": "source.wav" });
            data.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            fs::write(self.library().root.join(ID).join(INDEX), data.to_string()).unwrap();
        }

        fn file(&self, name: &str, data: &[u8]) -> PathBuf {
            fs::write(self.0.join(name), data).unwrap();
            self.0.join(name)
        }

        /// 有起伏的雜音；內容由 seed 決定。
        fn song(&self, name: &str, seconds: u32, seed: u32) -> PathBuf {
            let mut state = seed | 1;
            let mut data = Vec::new();
            for index in 0..8000 * seconds {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let loud = if index % 4000 < 400 { 4 } else { 64 };
                data.extend((((state >> 16) as i16) / loud).to_le_bytes());
            }
            let size = data.len() as u32;
            let mut wave = b"RIFF".to_vec();
            wave.extend((36 + size).to_le_bytes());
            wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
            wave.extend(size.to_le_bytes());
            wave.extend(data);
            self.file(name, &wave)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn analysis_of(beats: &[f64]) -> Analysis {
        Analysis { bpm: 120.0, duration: 6.0, beats: beats.to_vec() }
    }

    #[test]
    fn a_changed_index_cannot_reach_files_outside_the_library() {
        let folder = Folder::new("outside");
        let library = folder.library_with_song();
        let outside = folder.file("outside.wav", b"x");
        for file in ["../../outside.wav", "source.wav/../../../outside.wav", "track.json", "source.", "source.toolong", ""] {
            folder.index(&json!({ "file": file }));
            assert_eq!(library.tracks(), [], "{file}");
        }
        folder.index(&json!({ "version": 2 }));
        assert!(library.track(ID).is_none(), "由更新的版本寫成");
        folder.index(&json!({ "title": 5, "yt": [], "added": "x", "duration": -3, "clips": [
            { "id": "bbbbbbbb", "start": 0, "end": 1, "file": "../../outside.wav", "bpm": 120, "duration": 1, "beats": [2, 1] },
            { "id": "../x", "start": 0, "end": 1 }, { "id": "cccccccc", "start": 5, "end": 1 },
            { "id": "dddddddd", "start": "0", "end": 1 }, "junk",
        ] }));
        let track = library.track(ID).unwrap();
        assert_eq!((track.title.as_str(), track.duration), ("未命名", 0.0));
        let [clip] = &track.clips[..] else { panic!("{:?}", track.clips) };
        assert_eq!((clip.id.as_str(), clip.name.as_str(), clip.file.as_str()), ("bbbbbbbb", "片段", ""));
        assert!(clip.analysis.is_none(), "順序不對的拍點不能用");
        library.remove_clip(ID, "bbbbbbbb").unwrap();
        assert!(outside.exists() && library.track(ID).unwrap().clips.is_empty());
        for id in ["../music", "", "f_", "f_AAAAAAAAAAAAAAAAAAAAAAAA", "x_aaaaaaaaaaaaaaaaaaaaaaaa", "f_aaaaaaaaaaaaaaaaaaaaaaa/"] {
            assert!(library.track(id).is_none() && library.remove(id).is_err() && library.rename(id, None, "x").is_err());
            assert!(library.save_clip(id, (0.0, 1.0), &outside, "", None).is_err(), "{id}");
        }
    }

    #[test]
    fn removing_a_song_only_deletes_files_the_library_named() {
        let folder = Folder::new("remove");
        let library = folder.library_with_song();
        let own = library.root.join(ID);
        for name in ["mine.txt", "source.txt.bak", "clip_mine.wav", "clip_00000000.wav", "source.12ab3.tmp"] {
            fs::write(own.join(name), b"x").unwrap();
        }
        library.remove(ID).unwrap();
        let mut left: Vec<_> = fs::read_dir(&own).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["clip_mine.wav", "mine.txt", "source.txt.bak"]);
        assert!(library.track(ID).is_none());
        library.remove(ID).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn removing_never_follows_a_link() {
        let folder = Folder::new("link");
        let library = folder.library_with_song();
        let real = folder.0.join("real");
        fs::rename(library.root.join(ID), &real).unwrap();
        let root = std::env::var_os("SystemRoot").unwrap();
        let made = std::process::Command::new(Path::new(&root).join(r"System32\cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .args([library.root.join(ID), real.clone()])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        library.remove(ID).unwrap();
        assert!(real.join("source.wav").exists() && real.join(INDEX).exists());
        fs::remove_dir(library.root.join(ID)).unwrap();
    }

    #[test]
    fn a_song_that_is_in_use_stays_complete() {
        let folder = Folder::new("busy");
        let library = folder.library_with_song();
        library.save_clip(ID, (0.0, 1.0), &folder.file("cut.wav", b"cut"), "", None).unwrap();
        let before = library.track(ID).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let clip = library.root.join(ID).join(&before.clips[0].file);
            for file in [library.source(&before), clip.clone(), library.root.join(ID).join(INDEX)] {
                let open = File::options().read(true).share_mode(1).open(&file).unwrap();
                assert!(library.remove(ID).is_err());
                assert_eq!(library.track(ID).as_ref(), Some(&before), "{}", file.display());
                assert!(library.source(&before).exists() && clip.exists());
                drop(open);
            }
        }
        library.remove(ID).unwrap();
        assert!(library.tracks().is_empty() && !library.root.join(ID).exists());
    }

    #[test]
    fn clips_are_added_replaced_renamed_and_removed() {
        let folder = Folder::new("clips");
        let library = folder.library_with_song();
        let files = || fs::read_dir(library.root.join(ID)).unwrap().count();
        let (one, two) = (folder.file("1.wav", b"one"), folder.file("2.wav", b"two"));
        let first = library.save_clip(ID, (2.0, 8.0), &one, "", None).unwrap();
        let second = library.save_clip(ID, (4.0, 8.0), &one, " 副  歌 ", None).unwrap();
        assert_eq!((first.name.as_str(), second.name.as_str()), ("片段 1", "副 歌"));
        assert_eq!(library.save_clip(ID, (2.0004, 8.0), &one, "", None).unwrap().id, first.id, "同一段不重複存");
        assert_eq!(library.save_clip(ID, (4.0, 8.0), &one, "副 歌", None).unwrap().id, second.id);
        assert_eq!((library.track(ID).unwrap().clips.len(), files()), (2, 4));

        // 同一段取了別的名字就是另一個片段，原本的名稱不變。
        let third = library.save_clip(ID, (2.0, 8.0), &one, "前奏", None).unwrap();
        assert!(third.id != first.id && third.name == "前奏");
        assert_eq!(library.track(ID).unwrap().clip(&first.id).unwrap().name, "片段 1");
        library.remove_clip(ID, &third.id).unwrap();

        library.set_analysis(ID, &first.id, (2.0, 8.0), 60.0, &analysis_of(&[0.123_456, 0.5])).unwrap();
        library.set_analysis(ID, &first.id, (0.0, 5.0), 0.0, &analysis_of(&[1.0])).unwrap();
        let clip = library.track(ID).unwrap().clip(&first.id).unwrap().clone();
        assert_eq!(clip.analysis, Some(analysis_of(&[0.1235, 0.5])), "段落對不上的結果不能寫入");
        assert_eq!(clip.bpm_hint, 60.0);

        // 只改名稱時拍點還能用；段落變了就要重新分析。舊的檔案跟著清掉。
        let same = library.save_clip(ID, (2.0, 8.0), &two, "主歌", Some(&first.id)).unwrap();
        assert_eq!((same.id.as_str(), same.name.as_str(), same.analysis.is_some()), (&*first.id, "主歌", true));
        let moved = library.save_clip(ID, (1.0, 9.0), &two, "", Some(&first.id)).unwrap();
        assert_eq!((moved.name.as_str(), moved.range, moved.bpm_hint), ("主歌", (1.0, 9.0), 0.0));
        assert!(moved.analysis.is_none() && files() == 4);
        assert_eq!(fs::read(library.root.join(ID).join(&moved.file)).unwrap(), b"two");

        library.rename(ID, None, "  新  曲名 ").unwrap();
        library.rename(ID, Some(&second.id), " ").unwrap();
        library.remove_clip(ID, &first.id).unwrap();
        let track = library.track(ID).unwrap();
        assert_eq!((track.title.as_str(), track.clips.len(), files()), ("新 曲名", 1, 3));
        assert_eq!(track.clips[0].name, "副 歌");
        assert!(library.rename(ID, Some(&first.id), "x").is_err(), "已經刪掉的片段");
        // 被另一個視窗刪掉的片段再覆蓋時，就當成新的。
        assert_eq!(library.save_clip(ID, (1.0, 2.0), &one, "", Some(&first.id)).unwrap().name, "片段 1");
        for range in [(3.0, 3.0), (5.0, 1.0), (-1.0, 1.0), (f64::NAN, 1.0), (0.0, f64::INFINITY)] {
            assert!(library.save_clip(ID, range, &one, "", None).is_err(), "{range:?}");
        }
        assert!(library.save_clip(ID, (0.0, 1.0), &folder.0.join("missing.wav"), "", None).is_err());
        assert_eq!((library.track(ID).unwrap().clips.len(), files()), (2, 4));
        assert_eq!(library.stats(), (1, 2, fs::metadata(library.root.join(ID).join(INDEX)).unwrap().len() + 4 + 3 + 3));
    }

    #[test]
    fn waits_for_another_window_to_finish_writing() {
        let folder = Folder::new("lock");
        let library = folder.library_with_song();
        let lock = Lock::try_new(&library.root.join("library.lock")).unwrap();
        thread::scope(|scope| {
            let work = scope.spawn(|| library.rename(ID, None, "改好了"));
            thread::sleep(Duration::from_millis(200));
            assert_eq!(library.track(ID).unwrap().title, "歌", "讀取不必等鎖");
            drop(lock);
            work.join().unwrap().unwrap();
        });
        assert_eq!(library.track(ID).unwrap().title, "改好了");
        assert!(!library.root.join("library.lock").exists());
    }

    #[test]
    fn keeps_one_complete_copy_of_every_song() {
        let Some(program) = ffmpeg::find() else {
            eprintln!("略過：找不到 FFmpeg");
            return;
        };
        let folder = Folder::new("add");
        let library = folder.library();
        assert!(library.tracks().is_empty() && library.stats() == (0, 0, 0));
        let add = |path: &Path, title, video| library.add(path, &program, title, video, &GO, &|_| {});
        let count = || fs::read_dir(&library.root).map_or(0, Iterator::count);

        let song = folder.song("一首  歌.wav", 4, 1);
        let track = add(&song, None, None).unwrap();
        assert_eq!((track.title.as_str(), track.file.as_str()), ("一首 歌", "source.wav"));
        assert!((track.duration - 4.0).abs() < 0.05, "{}", track.duration);
        assert_eq!(fs::read(library.source(&track)).unwrap(), fs::read(&song).unwrap(), "要保存完整的原始檔");
        let copy = folder.0.join("改過名字.wav");
        fs::copy(&song, &copy).unwrap();
        for path in [&copy, &library.source(&track)] {
            assert_eq!(add(path, Some("別的名字"), None).unwrap(), track, "內容相同不重複存");
        }
        assert_eq!(library.owner(&library.source(&track)).as_deref(), Some(&*track.id));
        assert!(library.owner(&song).is_none() && library.owner(&library.root.join("library.lock")).is_none());

        // 片段檔不見了要能從原始檔重剪。
        let clip = library.save_clip(&track.id, (1.0, 3.5), &song, "", None).unwrap();
        let path = library.clip_file(&track.id, &clip.id, &program, &GO).unwrap();
        assert_eq!(path, library.root.join(&track.id).join(&clip.file));
        fs::remove_file(&path).unwrap();
        let path = library.clip_file(&track.id, &clip.id, &program, &GO).unwrap();
        assert!((audio::duration(&program, &path, &GO).unwrap() - 2.5).abs() < 0.05);
        assert_eq!(library.clip_file(&track.id, &clip.id, &program, &GO).unwrap(), path);

        // 影片只留聲音。
        let video = folder.0.join("影片.mp4");
        let mut command = ffmpeg::command(&program);
        command.args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=2", "-i"]);
        command.arg(&song).args(["-t", "2", "-c:v", "mpeg4", "-c:a", "aac"]).arg(&video);
        ffmpeg::capture(&mut command, &GO, None).unwrap();
        let sound = add(&video, None, None).unwrap();
        assert!(sound.file == "source.mka" && (sound.duration - 2.0).abs() < 0.2, "{sound:?}");

        // 失敗或取消都不能留下殘骸。
        let before = count();
        let silent = folder.0.join("無聲.mp4");
        let mut command = ffmpeg::command(&program);
        command.args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=1", "-c:v", "mpeg4"]).arg(&silent);
        ffmpeg::capture(&mut command, &GO, None).unwrap();
        for path in [folder.file("bad.mp3", &b"not audio".repeat(100)), silent, folder.file("文字.txt", b"x")] {
            assert!(add(&path, None, None).is_err(), "{path:?}");
        }
        let other = folder.song("另一首.wav", 2, 2);
        for stage in ["讀取音樂檔…", "加入音樂素材庫…"] {
            let cancel = AtomicBool::new(false);
            let stop = |text: &str| cancel.store(text == stage, Ordering::Relaxed);
            let result = library.add(&other, &program, None, None, &cancel, &stop);
            assert_eq!(result.unwrap_err(), crate::CANCELLED, "{stage}");
        }
        assert_eq!(count(), before);

        // 一首壞掉不影響其他首，重新加入就能修復。
        fs::write(library.root.join(&sound.id).join(INDEX), "{broken").unwrap();
        assert_eq!(library.tracks().iter().map(|track| &track.id).collect::<Vec<_>>(), [&track.id]);
        assert_eq!(add(&video, None, None).unwrap().id, sound.id);
        assert_eq!(library.tracks()[0].id, sound.id, "新加入的在前面");

        // 同一支影片只下載一次，不看內容。
        assert!(library.find_youtube("abcdefghijk").is_none() && library.find_youtube("").is_none());
        let first = add(&other, Some("網路 歌曲"), Some("abcdefghijk")).unwrap();
        assert_eq!((first.title.as_str(), first.youtube.as_str()), ("網路 歌曲", "abcdefghijk"));
        assert_eq!(add(&song, None, Some("abcdefghijk")).unwrap(), first);
        assert_eq!(library.find_youtube("abcdefghijk"), Some(first.clone()));

        // 專案裡的副本認得出是哪一首，不管代號是怎麼來的。
        fs::copy(&other, folder.0.join("副本.wav")).unwrap();
        assert_eq!(library.find_copy(&folder.0.join("副本.wav"), &GO), Some(first));
        assert_eq!(library.find_copy(&library.source(&track), &GO).map(|found| found.id), Some(track.id));
        let longer = [fs::read(&other).unwrap(), b"x".to_vec()].concat();
        assert_eq!(library.find_copy(&folder.file("不同.wav", &longer), &GO), None);
        assert_eq!(library.find_copy(&folder.0.join("不見了.wav"), &GO), None);
    }
}
