//! 暫存清理與當機復原。
//!
//! 每次執行都有自己的工作資料夾，並一直持有裡面的鎖。正常結束時整包刪掉；當機或被強制結束就會
//! 留下來，由下次啟動時清掉。檔名、鎖與規則都和 Python 版相同，兩個版本認得彼此還在使用的
//! 資料夾，也能清掉、還原彼此留下的東西。
//!
//! 只刪除能證明是自己建立的東西，不跟著捷徑走。

use crate::{
    files,
    lock::Lock,
    photo::has_extension,
    project::{self, assets_folder, Opened, Project, Saving, EXTENSION},
};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read},
    path::{Component, Path, PathBuf, Prefix},
    process,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, SystemTime},
};

/// 各次執行的工作資料夾都放在這裡面。
const WORK: &str = "mirrorbeat_work";
const LOCK: &str = "mirrorbeat.lock";
/// 已經確認主人不在的記號。確認時會把鎖檔一起刪掉，下次才知道不必再等。
const DEAD: &str = "mirrorbeat.dead";
/// 先改成這個名稱再刪。
const TRASH: &str = "mirrorbeat_trash_";
/// Python 單檔版解壓出來的資料夾裡放的標記。
const MARKER: &str = "mirrorbeat.marker";
/// 寫到一半的輸出檔清單。
const PARTS: &str = "parts.json";
/// 寫到一半的影片，以及它要用的聲音。
const PART_TYPES: [&str; 2] = [".part.mp4", ".part.wav"];
const STAGING: &str = ".mirrorbeat-export-";
/// Python 版的音樂暫存，它的每個視窗共用。
const AUDIO: &str = "mirrorbeat_audio";

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// 系統的暫存資料夾。使用者名稱較長時，Windows 給的是縮短的寫法（例如 RUNNER~1），專案檔和備份記的
/// 卻是完整的路徑；先換成一樣的，才認得出哪些檔案在暫存裡。
pub fn temporary() -> PathBuf {
    files::full_path(&std::env::temp_dir())
}

/// 不會重複的代號。RandomState 的種子取自系統的亂數，不必為此多帶一個套件。
pub(crate) fn identifier() -> String {
    let half = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", half(), half())
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|name| name.to_str()).unwrap_or_default()
}

fn children(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// 真正的資料夾。捷徑（符號連結、junction）可能指到別處，一律不算。
fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn age(path: &Path) -> Duration {
    let modified = fs::metadata(path).and_then(|metadata| metadata.modified());
    modified.ok().and_then(|time| time.elapsed().ok()).unwrap_or_default()
}

fn size(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => children(path).iter().map(|path| size(path)).sum(),
        Ok(metadata) if metadata.is_file() => metadata.len(),
        _ => 0,
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|digit| digit.is_ascii_digit())
}

fn is_hexadecimal(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
}

fn read_json(path: &Path) -> Option<Value> {
    let mut data = Vec::new();
    File::open(path).ok()?.take(project::MAX_FILE).read_to_end(&mut data).ok()?;
    serde_json::from_slice(&data).ok()
}

// ---------------------------------------------------------------- 這次執行

/// 這個程序的工作資料夾，通常只有一個；寫到一半的輸出檔記在最新的那個裡面。
static CURRENT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn current() -> MutexGuard<'static, Vec<PathBuf>> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 這次執行的工作資料夾。暫存都放在裡面，正常結束時整包刪掉。
pub struct Session {
    folder: PathBuf,
    lock: Option<Lock>,
}

impl Session {
    /// temporary 是系統的暫存資料夾。
    pub fn start(temporary: &Path) -> Self {
        let folder = temporary.join(WORK).join(format!("{}_{}", process::id(), &identifier()[..8]));
        // 建不起來就先不管，等真的要放東西進去時再回報。
        let lock = fs::create_dir_all(&folder).ok().and_then(|()| Lock::try_new(&folder.join(LOCK)));
        current().push(folder.clone());
        Self { folder, lock }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let others = {
            let mut folders = current();
            folders.retain(|folder| *folder != self.folder);
            !folders.is_empty()
        };
        self.lock = None; // 先放開，鎖檔才刪得掉。
        // 同一個程序還有別的視窗時，清單上可能是它正在寫的影片，由它自己收尾。
        if others || remove_unfinished(&self.folder) {
            let _ = fs::remove_dir_all(&self.folder);
        } else {
            // 被中斷的輸出還佔著檔案。清單留著，下次啟動再清。
            let _ = File::create(self.folder.join(DEAD));
        }
    }
}

/// 輸出影片時的暫存。先寫在輸出位置旁邊，成功了才交付，不論結果如何都會收乾淨。
pub(crate) struct Staging {
    folder: PathBuf,
    pub file: PathBuf,
    /// 混好的聲音，編碼影片時才讀得到。
    pub sound: PathBuf,
    /// 記在哪一份清單上。
    list: Option<PathBuf>,
}

impl Staging {
    pub fn beside(output: &Path) -> Result<Self, String> {
        let list = current().last().map(|session| session.join(PARTS));
        Self::listed(output, list)
    }

    fn listed(output: &Path, list: Option<PathBuf>) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = output.parent().ok_or("缺少輸出資料夾")?;
        let folder = loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = parent.join(format!("{STAGING}{}-{index}", process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => break folder,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("無法建立暫存輸出資料夾：{error}")),
            }
        };
        let part = |name: &str, ending: &str| folder.join(format!("{name}.{}{ending}", process::id()));
        let staging = Self {
            // 檔名的格式和 Python 版寫到一半的影片相同，由它來清理時也認得。
            file: part("video", PART_TYPES[0]),
            sound: part("sound", PART_TYPES[1]),
            folder,
            list,
        };
        staging.note(true);
        Ok(staging)
    }

    /// 記進清單，或從清單拿掉。程式中途消失時，下次啟動才找得到這些檔案。
    fn note(&self, unfinished: bool) {
        let Some(list) = &self.list else {
            return;
        };
        let _only_one = current();
        let mut paths: BTreeSet<String> = read_list(list).into_iter().collect();
        for path in [&self.folder, &self.file, &self.sound].into_iter().filter_map(|path| path.to_str()) {
            if unfinished {
                paths.insert(path.into());
            } else {
                paths.remove(path);
            }
        }
        let _ = files::replace(list, json!(paths).to_string().as_bytes());
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // 剛被結束的 FFmpeg 可能還佔著檔案一會兒。真的刪不掉就留著紀錄，下次啟動再清。
        for _ in 0..20 {
            if fs::remove_dir_all(&self.folder).is_ok() || !self.folder.exists() {
                return self.note(false);
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn read_list(path: &Path) -> Vec<String> {
    let list = read_json(path).unwrap_or_default();
    list.as_array().into_iter().flatten().filter_map(|path| path.as_str().map(str::to_owned)).collect()
}

/// 本機磁碟上的完整路徑。光是查看網路位置，Windows 就會向對方送出登入憑證。
fn is_local(path: &Path) -> bool {
    let local = match path.components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_)),
        Some(Component::RootDir) => !cfg!(windows),
        _ => false,
    };
    local && path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

/// 寫到一半的影片或聲音，名稱是「某某.行程編號.part.mp4」。
fn is_part(path: &Path) -> bool {
    let stem = PART_TYPES.iter().find_map(|ending| name(path).strip_suffix(ending));
    let number = stem.and_then(|stem| stem.rsplit_once('.'));
    number.is_some_and(|(_, number)| is_number(number)) && is_file(path)
}

fn is_staging(path: &Path) -> bool {
    let numbers = name(path).strip_prefix(STAGING).and_then(|rest| rest.split_once('-'));
    numbers.is_some_and(|(process, index)| is_number(process) && is_number(index)) && is_folder(path)
}

/// 清單上還留著的輸出暫存。資料夾排在裡面的檔案後面，照順序刪就能刪乾淨。
///
/// 清單可能被改過，所以名稱不符、不在本機或是捷徑的都不碰；資料夾裡有別的東西也不碰。
fn unfinished(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in read_list(&folder.join(PARTS)).into_iter().map(PathBuf::from).filter(|path| is_local(path)) {
        if is_staging(&path) {
            let inside = children(&path);
            if inside.iter().all(|path| is_part(path)) {
                found.extend(inside);
                found.push(path);
            }
        } else if is_part(&path) {
            found.push(path);
        }
    }
    let mut known = HashSet::new();
    found.retain(|path| known.insert(path.clone()));
    found
}

/// 刪除清單上的輸出暫存，回傳是不是都不在了。
fn remove_unfinished(folder: &Path) -> bool {
    for path in unfinished(folder) {
        let _ = if is_folder(&path) { fs::remove_dir(&path) } else { fs::remove_file(&path) };
    }
    unfinished(folder).is_empty()
}

// ---------------------------------------------------------------- 清理

/// 可以清掉的檔案或資料夾。
pub struct Leftover {
    pub path: PathBuf,
    /// 連同清單上寫到一半的輸出檔。
    pub size: u64,
}

impl Leftover {
    fn new(path: PathBuf) -> Self {
        let parts: u64 = unfinished(&path).iter().filter(|path| is_file(path)).map(|path| size(path)).sum();
        Self {
            size: size(&path) + parts,
            path,
        }
    }
}

/// 清理時要看的地方。測試時換成自己的資料夾，就不會動到使用者的東西。
#[derive(Clone)]
pub struct Places {
    /// 系統的暫存資料夾。
    pub temporary: PathBuf,
    /// 自動備份的資料夾。
    pub backups: Option<PathBuf>,
    /// 自己這次的工作資料夾。
    pub session: PathBuf,
}

impl Places {
    /// 之前當機或被強制結束所留下的東西。只找不刪。
    pub fn leftovers(&self) -> Vec<Leftover> {
        let mut found = self.sessions();
        found.retain(|path| name(path).starts_with(TRASH) || is_abandoned(path, 10 * MINUTE));
        found.extend(children(&self.temporary).into_iter().filter(|path| {
            let name = name(path);
            is_folder(path)
                && match name.starts_with("_MEI") {
                    true => is_abandoned_program(path),
                    false => name.starts_with(TRASH) || is_unlocked(name) && age(path) > DAY,
                }
        }));
        found.extend(self.orphans());
        found.into_iter().map(Leftover::new).collect()
    }

    /// 使用者要求清除快取時，另外可以清掉的暫存音樂。used 是目前的作品與復原紀錄還用得到的檔案。
    pub fn unused(&self, used: &HashSet<PathBuf>) -> Vec<Leftover> {
        let mut files = children(&self.session);
        // YouTube 下載的音樂各自放在一個子資料夾。
        let downloads: Vec<PathBuf> = files.iter().filter(|path| is_folder(path)).flat_map(|folder| children(folder)).collect();
        files.extend(downloads);
        let mut used: Vec<PathBuf> = used.iter().cloned().collect();
        let shared = self.temporary.join(AUDIO);
        if let Some(music) = self.music_in_backups().filter(|_| is_folder(&shared) && !self.is_shared()) {
            files.extend(children(&shared));
            used.extend(music);
        }
        // 同一個檔案的路徑可能有好幾種寫法，所以只比檔名：寧可少清，也不能刪到還在用的。
        let used: HashSet<String> = used.iter().map(|path| name(path).to_lowercase()).collect();
        let ours = |path: &PathBuf| is_file(path) && ![LOCK, DEAD, PARTS].contains(&name(path));
        let free = |path: &PathBuf| !used.contains(&name(path).to_lowercase());
        files.into_iter().filter(|path| ours(path) && free(path)).map(Leftover::new).collect()
    }

    /// 其他視窗的工作資料夾，包含改了名還沒刪完的。
    fn sessions(&self) -> Vec<PathBuf> {
        let ours = |name: &str| {
            let parts = name.split_once('_');
            parts.is_some_and(|(process, random)| is_number(process) && is_hexadecimal(random, 8))
        };
        let folder = self.temporary.join(WORK);
        let mut found = if is_folder(&folder) { children(&folder) } else { Vec::new() };
        found.retain(|path| *path != self.session && is_folder(path));
        found.retain(|path| ours(name(path)) || name(path).starts_with(TRASH));
        found
    }

    /// 是不是還有別的視窗開著。無法得知它用到哪些共用的檔案，所以那些都先不碰。
    fn is_shared(&self) -> bool {
        self.sessions().iter().any(|path| !name(path).starts_with(TRASH) && !is_abandoned(path, 10 * MINUTE))
    }

    /// 各份備份用到的音樂。有任何一份讀不出來就是 None，無法判斷哪些還要留著。
    fn music_in_backups(&self) -> Option<Vec<PathBuf>> {
        let backups = self.backups.iter().flat_map(|folder| children(folder));
        let mut found = Vec::new();
        for path in backups.filter(|path| has_extension(path, &[EXTENSION])) {
            let data = read_json(&path)?;
            let sounds = data["music"].as_array().into_iter().flatten().map(|sound| &sound["path"]);
            let old = [&data["audio"]["path"], &data["audio"]["source"]]; // Python 版的備份。
            found.extend(sounds.chain(old).filter_map(|path| path.as_str()).map(PathBuf::from));
        }
        Some(found)
    }

    /// 備份已經不在，卻沒有一起刪掉的音樂片段。Python 版還原或捨棄備份時不認得這個資料夾。
    fn orphans(&self) -> Vec<PathBuf> {
        let Some(folder) = &self.backups else {
            return Vec::new();
        };
        let mut found = children(folder);
        found.retain(|path| {
            let stem = name(path).strip_suffix("_assets").filter(|stem| is_stem(stem));
            stem.is_some_and(|stem| !backup_file(folder, stem, EXTENSION).exists()) && is_folder(path)
        });
        if found.is_empty() || self.is_shared() {
            return Vec::new(); // Python 版的視窗還原之後，會直接使用這裡的檔案。
        }
        let Some(music) = self.music_in_backups() else {
            return Vec::new();
        };
        found.retain(|path| {
            let stem = name(path).trim_end_matches("_assets");
            let used = music.iter().any(|music| music.iter().any(|part| part == name(path)));
            !used && Lock::try_new(&backup_file(folder, stem, "lock")).is_some()
        });
        found
    }
}

/// 刪掉找到的東西，回傳清掉幾份、多少位元組。正在使用或刪不掉的會略過。
pub fn clean(found: &[Leftover]) -> (usize, u64) {
    let removed: Vec<u64> = found.iter().filter(|left| remove(&left.path)).map(|left| left.size).collect();
    (removed.len(), removed.iter().sum())
}

fn remove(path: &Path) -> bool {
    if is_file(path) {
        return fs::remove_file(path).is_ok();
    }
    // 剛當掉時 FFmpeg 可能還在收尾，影片刪不掉就把清單一起留到下次。
    if !is_folder(path) || !remove_unfinished(path) {
        return false;
    }
    // 先改名再刪。Windows 上只要裡面有檔案正在使用就改不了名，絕不會把執行中的程式拆掉一半。
    let trash = if name(path).starts_with(TRASH) {
        path.to_owned()
    } else {
        path.with_file_name(format!("{TRASH}{}", &identifier()[..10]))
    };
    if trash != path && fs::rename(path, &trash).is_err() {
        return false;
    }
    let _ = fs::remove_dir_all(&trash);
    !trash.exists()
}

/// 資料夾的主人是不是已經不在。沒有鎖檔的可能正在啟動，要放夠久才算。
fn is_abandoned(folder: &Path, grace: Duration) -> bool {
    if folder.join(DEAD).exists() {
        return true;
    }
    let path = folder.join(LOCK);
    if !path.exists() {
        return age(folder) > grace;
    }
    let Some(lock) = Lock::try_new(&path) else {
        return false;
    };
    // 放開鎖會連鎖檔一起刪掉，先留個記號，下次才知道已經確認過了。
    let _ = File::create(folder.join(DEAD));
    drop(lock);
    true
}

/// Python 單檔版解壓出來、主人已經不在的資料夾。別的程式也用同樣的開頭，認得出是自己的才算。
fn is_abandoned_program(folder: &Path) -> bool {
    if folder.join("assets").join(MARKER).exists() {
        return is_abandoned(folder, HOUR);
    }
    // 更早的版本沒有標記也沒有鎖，用打包的套件組合來認，再看程式檔是不是正被載入。那是 Windows 才有的保護。
    cfg!(windows)
        && ["PySide6", "cv2", "shiboken6"].iter().all(|part| folder.join(part).is_dir())
        && children(folder).iter().any(|path| name(path).starts_with("_pillow_heif"))
        && age(folder) > HOUR
        && !is_loaded(folder)
}

/// 裡面有沒有執行中的程式：載入中的 DLL 不能以寫入模式開啟。只試著開啟，不寫入任何東西。
fn is_loaded(folder: &Path) -> bool {
    let open = |path: &Path| File::options().read(true).write(true).open(path);
    children(folder).iter().any(|path| has_extension(path, &["dll", "pyd"]) && open(path).is_err())
}

/// 沒有鎖的舊暫存：Python 舊版輸出與預覽用的，以及 Rust 測試版的工作資料夾。
fn is_unlocked(name: &str) -> bool {
    let random = |text: &str| text.len() == 8 && text.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'));
    ["mirrorbeat_", "mb_prev_"].iter().any(|prefix| name.strip_prefix(prefix).is_some_and(random))
        || name.strip_prefix("mirrorbeat_rs_").is_some_and(|rest| rest.split('_').all(is_number))
}

// ---------------------------------------------------------------- 當機復原

fn is_stem(stem: &str) -> bool {
    is_hexadecimal(stem, 32)
}

fn backup_file(folder: &Path, stem: &str, extension: &str) -> PathBuf {
    folder.join(format!("{stem}.{extension}"))
}

/// 專案檔先刪：中途當機時，剩下的才不會被當成還沒還原的備份。
fn remove_backup(folder: &Path, stem: &str) {
    for extension in [EXTENSION, "json", "tmp", "mbproj.tmp", "json.tmp"] {
        let _ = fs::remove_file(backup_file(folder, stem, extension));
    }
    let assets = assets_folder(&backup_file(folder, stem, EXTENSION));
    if is_folder(&assets) {
        let _ = fs::remove_dir_all(assets);
    }
}

/// 把還沒存檔的內容寫到使用者的資料夾；存檔或正常結束就刪掉。
pub struct AutoSave {
    folder: PathBuf,
    stem: String,
    lock: Option<Lock>,
    /// 已經複製進備份的暫存音樂，沒有換過就不必再複製一次。
    copies: HashMap<PathBuf, PathBuf>,
}

impl AutoSave {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            stem: identifier(),
            lock: None,
            copies: HashMap::new(),
        }
    }

    /// 寫出目前的內容。original 是原本的專案檔；失敗時上一份備份維持原樣。
    ///
    /// 素材只記下位置。工作資料夾 session 裡的檔案（例如沒有存進素材庫的 YouTube 音樂）當機後會被清掉，
    /// 所以複製一份跟備份放在一起。
    pub fn save(&mut self, project: &Project, original: Option<&Path>, session: &Path) -> Result<(), String> {
        fs::create_dir_all(&self.folder).map_err(|error| format!("無法建立備份資料夾：{error}"))?;
        if self.lock.is_none() {
            self.lock = Lock::try_new(&backup_file(&self.folder, &self.stem, "lock"));
            if self.lock.is_none() {
                return Err("無法鎖定自動備份".into());
            }
        }
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let original = original.map(|path| path.to_string_lossy());
        let notes = json!({ "project": original, "time": now.as_secs_f64() });
        files::replace(&backup_file(&self.folder, &self.stem, "json"), notes.to_string().as_bytes())
            .map_err(|error| format!("無法寫入自動備份：{error}"))?;
        let saving = Saving {
            copy: &|path| path.starts_with(session),
            keep: &HashSet::new(),
            known: &self.copies,
            cancel: &AtomicBool::new(false),
            report: &|_, _, _| {},
        };
        self.copies = project::save(project, &backup_file(&self.folder, &self.stem, EXTENSION), &saving)?.copies;
        Ok(())
    }

    pub fn clear(&mut self) {
        if self.lock.is_some() {
            remove_backup(&self.folder, &self.stem);
            self.lock = None;
        }
        self.copies.clear();
    }
}

/// 上次沒有正常結束而留下的備份。拿在手上的期間別的視窗看不到，不會兩邊同時還原。
pub struct Backup {
    folder: PathBuf,
    stem: String,
    /// 原本的專案檔；None 是還沒存過。
    pub project: Option<PathBuf>,
    pub time: SystemTime,
    _lock: Lock,
}

impl Backup {
    /// 所有還沒處理的備份，由新到舊。別的視窗正在寫的不算。
    pub fn pending(folder: &Path) -> Vec<Self> {
        let find = |path: PathBuf| {
            let stem = name(&path).strip_suffix(".mbproj").filter(|stem| is_stem(stem))?;
            let lock = Lock::try_new(&backup_file(folder, stem, "lock"))?;
            // 等拿到鎖才確認檔案還在：別的視窗可能剛處理完。
            let modified = fs::symlink_metadata(&path).ok().filter(|metadata| metadata.is_file())?.modified();
            let notes = read_json(&backup_file(folder, stem, "json")).unwrap_or_default();
            let time = notes["time"].as_f64().filter(|seconds| (0.0..1e11).contains(seconds));
            let time = time.map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs_f64(seconds));
            Some(Self {
                folder: folder.to_owned(),
                stem: stem.to_owned(),
                project: notes["project"]
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute() && has_extension(path, &[EXTENSION])),
                time: time.or(modified.ok()).unwrap_or(SystemTime::UNIX_EPOCH),
                _lock: lock,
            })
        };
        let mut found: Vec<Self> = children(folder).into_iter().filter_map(find).collect();
        found.sort_by_key(|backup| Reverse(backup.time));
        found
    }

    pub fn path(&self) -> PathBuf {
        backup_file(&self.folder, &self.stem, EXTENSION)
    }

    /// 讀出內容，並把跟著備份的檔案複製到這次的工作資料夾，之後就可以捨棄備份。
    pub fn open(&self, places: &Places, cancel: &AtomicBool) -> Result<Opened, String> {
        let mut opened = project::load_backup(&self.path())?;
        let mut copies: HashMap<PathBuf, PathBuf> = HashMap::new();
        for path in opened.project.files_mut() {
            // Python 版的音樂暫存也算：它的視窗清除快取時，不知道這裡還在用。
            if !path.starts_with(&self.folder) && !path.starts_with(&places.temporary) {
                continue;
            }
            if !copies.contains_key(path) {
                let extension = path.extension().unwrap_or_default().to_string_lossy();
                let target = places.session.join(format!("{}_{}.{extension}", &self.stem[..8], copies.len()));
                files::copy(path, &target, cancel)?;
                copies.insert(path.clone(), target);
            }
            *path = copies[path].clone();
        }
        Ok(opened)
    }

    /// 刪掉這份備份。
    pub fn discard(self) {
        remove_backup(&self.folder, &self.stem);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Shot, Sound};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("mirrorbeat_housekeeping_{}_{name}", process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn places(&self, session: &Path) -> Places {
            Places {
                temporary: self.0.join("temp"),
                backups: Some(self.0.join("recovery")),
                session: session.to_owned(),
            }
        }

        fn session(&self) -> Session {
            Session::start(&self.0.join("temp"))
        }

        /// 備份資料夾裡的檔案。
        fn backups(&self) -> Vec<String> {
            let mut names: Vec<_> = children(&self.0.join("recovery")).iter().map(|path| name(path).to_owned()).collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// 像當機一樣消失：檔案和沒人持有的鎖檔都還在。
    fn crash(mut session: Session) -> PathBuf {
        session.lock = None;
        let folder = session.folder.clone();
        fs::write(folder.join(LOCK), "1\nMirrorBeat\nsomewhere\n\n\n").unwrap();
        std::mem::forget(session);
        folder
    }

    fn found(places: &Places) -> Vec<PathBuf> {
        places.leftovers().into_iter().map(|left| left.path).collect()
    }

    /// 捷徑。Windows 的 junction 不需要系統管理員權限。
    fn link(path: &Path, target: &Path) {
        let [path, target] = [path, target].map(|path| path.components().collect::<PathBuf>()); // mklink 不認得斜線。
        #[cfg(windows)]
        let made = process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&path).arg(target).output();
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(target, &path);
        made.unwrap();
        assert!(fs::symlink_metadata(path).unwrap().is_symlink());
    }

    #[test]
    fn only_folders_without_an_owner_are_cleaned() {
        let folder = Folder::new("sessions");
        let (own, other) = (folder.session(), folder.session());
        let places = folder.places(own.folder());
        fs::write(own.folder().join("clip.wav"), "own").unwrap();
        fs::write(other.folder().join("clip.wav"), "other").unwrap();
        // 沒有鎖的可能正在啟動；別的程式的資料夾也不碰。
        let young = folder.0.join("temp").join(WORK).join("1_0123abcd");
        for path in [&young, &folder.0.join("temp/_MEI123"), &folder.0.join("temp/mirrorbeat_audio")] {
            fs::create_dir_all(path).unwrap();
        }
        folder.file("temp/_MEI456/assets/mirrorbeat.marker", "");
        folder.file("temp/mirrorbeat_work/別人的東西/x", "");
        assert!(found(&places).is_empty() && places.is_shared());

        let dead = crash(other);
        folder.file("temp/mirrorbeat_trash_0123456789/x", "123");
        fs::write(folder.0.join("temp/_MEI456").join(LOCK), "1\n").unwrap();
        let mut names = found(&places);
        names.sort();
        assert_eq!(names, found(&places).into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&dead));

        // 裡面有檔案正在使用就整個不動，不會只刪掉一半。
        let busy = File::open(dead.join("clip.wav")).unwrap();
        if cfg!(windows) {
            assert_eq!(clean(&places.leftovers()).0, 2);
            assert!(dead.join("clip.wav").exists() && found(&places) == [dead.clone()]);
        }
        drop(busy);
        let (_, size) = clean(&places.leftovers());
        assert!(size >= 5 && !dead.exists() && found(&places).is_empty());
        assert!(young.exists() && own.folder().join("clip.wav").exists());
        let kept = own.folder().to_owned();
        drop(own);
        assert!(!kept.exists());
    }

    #[test]
    fn interrupted_exports_are_remembered_and_removed() {
        let folder = Folder::new("exports");
        let session = folder.file("temp/session/x", "").parent().unwrap().to_owned();
        let list = session.join(PARTS);
        let output = folder.0.join("影片.mp4");
        let staging = Staging::listed(&output, Some(list.clone())).unwrap();
        let second = Staging::listed(&output, Some(list.clone())).unwrap();
        let written: Vec<PathBuf> = read_list(&list).into_iter().map(PathBuf::from).collect();
        let made = [&staging, &second].map(|staging| [&staging.folder, &staging.sound, &staging.file]);
        assert_eq!(written.iter().collect::<Vec<_>>(), made.concat());
        fs::write(&staging.file, "video").unwrap();
        let path = second.folder.clone();
        drop(second);
        assert!(!path.exists() && read_list(&list).len() == 3);

        // 還佔著就連同清單留到下次，放開之後才清乾淨。
        let (path, file) = (staging.folder.clone(), staging.file.clone());
        std::mem::forget(staging);
        assert_eq!(Leftover::new(session.clone()).size, size(&session) + 5);
        if cfg!(windows) {
            use_exclusively(&file, || assert!(!remove(&session) && list.exists() && file.exists()));
        }
        assert!(remove(&session) && !path.exists() && !session.exists());
    }

    #[test]
    fn a_closing_window_leaves_the_exports_of_others_alone() {
        let folder = Folder::new("windows");
        let (other, closing) = (folder.session(), folder.session());
        let (session, list) = (closing.folder().to_owned(), closing.folder().join(PARTS));
        let staging = Staging::listed(&folder.0.join("影片.mp4"), Some(list)).unwrap();
        fs::write(&staging.file, "video").unwrap();
        drop(closing);
        assert!(!session.exists() && staging.file.exists());
        drop(staging);
        assert!(!session.exists());
        drop(other);
    }

    /// 像 FFmpeg 一樣開著檔案，不讓別人刪。
    fn use_exclusively(path: &Path, work: impl FnOnce()) {
        let mut options = File::options();
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 3);
        let _open = options.read(true).open(path).unwrap();
        work();
    }

    #[test]
    fn a_changed_list_cannot_point_somewhere_else() {
        let folder = Folder::new("list");
        let session = folder.file("temp/session/x", "").parent().unwrap().to_owned();
        let video = folder.file("旅行.part.mp4", "名稱不符");
        let plain = folder.file("旅行.12.part.mov", "名稱不符");
        let version = folder.file("旅行.v2.part.mp4", "名稱不符");
        let mixed = folder.file(".mirrorbeat-export-1-2/照片.jpg", "資料夾裡有別的東西");
        let target = folder.file("別處/video.1.part.mp4", "捷徑指到的地方");
        let shortcut = folder.0.join(".mirrorbeat-export-1-3");
        link(&shortcut, target.parent().unwrap());
        let named = folder.0.join("資料夾.1.part.mp4");
        fs::create_dir(&named).unwrap();
        let around = folder.0.join("temp/../別處/video.1.part.mp4");
        let paths = [&video, &plain, &version, mixed.parent().unwrap(), &shortcut, &named, &around].map(|path| path.to_str().unwrap());
        let network = [
            r"\\attacker.invalid\s\a.1.part.mp4",
            "//attacker.invalid/s/a.1.part.mp4",
            r"\\?\UNC\attacker.invalid\s\a.1.part.mp4",
            r"\\.\C:\a.1.part.mp4",
            "a.1.part.mp4",
        ];
        fs::write(session.join(PARTS), json!([&paths[..], &network].concat()).to_string()).unwrap();
        assert!(unfinished(&session).is_empty());
        for path in &network[..4] {
            assert!(!cfg!(windows) || !is_local(Path::new(path)), "{path}");
        }
        assert!(remove(&session));
        assert!([video, plain, version, mixed, target, shortcut, named].iter().all(|path| path.exists()));
        for text in ["{}", "[1, null, {}]", "[", ""] {
            assert!(read_list(&folder.file("temp/parts.json", text)).is_empty());
        }

        // 資料夾本身是捷徑時不跟過去。
        let real = folder.file("別處/assets/mirrorbeat.marker", "").parent().unwrap().parent().unwrap().to_owned();
        fs::write(real.join(DEAD), "").unwrap();
        fs::create_dir_all(folder.0.join("temp").join(WORK)).unwrap();
        link(&folder.0.join("temp/_MEI1"), &real);
        link(&folder.0.join("temp/mirrorbeat_trash_1"), &real);
        link(&folder.0.join("temp").join(WORK).join("1_0123abcd"), &real);
        assert!(found(&folder.places(Path::new(""))).is_empty() && real.join(DEAD).exists());
    }

    fn work(folder: &Folder, session: &Path) -> Project {
        let song = session.join("youtube_1.m4a");
        fs::write(&song, "下載的歌").unwrap();
        let mut remote = folder.file("照片/乙.png", "乙");
        if cfg!(windows) {
            // 網路磁碟機上的照片。別人給的專案檔不能用這種開頭的路徑，自己的備份可以；這裡用本機的檔案代替。
            remote = format!(r"\\?\{}", remote.components().collect::<PathBuf>().display()).into();
        }
        Project {
            shots: vec![Shot::new(folder.file("照片/甲.jpg", "甲")), Shot::new(remote)],
            // 同一首歌切成兩段，另一首在別的地方。
            sounds: vec![
                Sound::new("歌".into(), song.clone(), (1.0, 5.0)),
                Sound::new("歌".into(), song, (7.0, 9.0)),
                Sound::new("別首".into(), folder.file("別首.mp3", "整首"), (0.0, 3.0)),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn unsaved_work_survives_a_crash() {
        let folder = Folder::new("backup");
        let place = folder.0.join("recovery");
        let session = folder.session();
        let mut project = work(&folder, session.folder());
        let original = folder.0.join("作品.mbproj");
        let mut saver = AutoSave::new(place.clone());
        saver.save(&project, None, session.folder()).unwrap();
        assert!(Backup::pending(&place).is_empty(), "還在使用的備份別人看不到");
        saver.clear();
        assert!(folder.backups().is_empty());

        // 換過音樂之後只留新的；沒換過就不再複製。
        let change = |project: &mut Project, song: &Path| {
            project.sounds[..2].iter_mut().for_each(|sound| sound.path = song.into());
        };
        saver.save(&project, None, session.folder()).unwrap();
        let song = session.folder().join("youtube_2.m4a");
        fs::write(&song, "新的歌").unwrap();
        change(&mut project, &song);
        for _ in 0..2 {
            saver.save(&project, Some(&original), session.folder()).unwrap();
            let assets = children(&place.join(format!("{}_assets", saver.stem)));
            assert!(assets.len() == 1 && fs::read(&assets[0]).unwrap() == "新的歌".as_bytes(), "{assets:?}");
        }
        assert_eq!(folder.backups().len(), 4); // 專案檔、說明、鎖與音樂。

        drop(saver);
        crash(session);
        let again = folder.session();
        let places = folder.places(again.folder());
        assert_eq!(clean(&places.leftovers()).0, 1);
        assert!(!song.exists());
        let mut pending = Backup::pending(&place);
        assert!(pending.len() == 1 && Backup::pending(&place).is_empty(), "同時只有一個視窗能還原");
        let backup = pending.remove(0);
        assert!(backup.project.as_ref() == Some(&original) && backup.time.elapsed().unwrap() < MINUTE);
        let cancelled = backup.open(&places, &AtomicBool::new(true)).unwrap_err();
        assert!(cancelled == crate::CANCELLED && backup.path().exists());
        let opened = backup.open(&places, &AtomicBool::new(false)).unwrap();
        let restored = opened.project.sounds[0].path.clone();
        assert!(restored.starts_with(again.folder()) && opened.missing.is_empty());
        assert_eq!(children(again.folder()).iter().filter(|path| name(path) != LOCK).count(), 1, "同一首只複製一次");
        change(&mut project, &restored);
        assert_eq!(opened.project, project);
        backup.discard();
        assert!(folder.backups().is_empty() && fs::read(restored).unwrap() == "新的歌".as_bytes());
    }

    #[test]
    fn backups_are_listed_newest_first_and_strangers_are_ignored() {
        let folder = Folder::new("pending");
        let place = folder.0.join("recovery");
        let stems = ["a", "b", "c", "d"].map(|digit| digit.repeat(32));
        let notes = [
            json!({ "project": folder.0.join("甲.mbproj").to_str(), "time": 1000.5 }),
            json!({ "project": "相對路徑.mbproj", "time": 3000 }),
            json!({ "project": folder.0.join("不是專案.exe").to_str(), "time": 2000 }),
            json!({ "project": 5, "time": 1e300 }),
        ];
        for (stem, notes) in stems.iter().zip(&notes) {
            folder.file(&format!("recovery/{stem}.mbproj"), "{}");
            folder.file(&format!("recovery/{stem}.json"), &notes.to_string());
        }
        let strangers = ["使用者自己放的.mbproj", "AAAABBBBCCCCDDDDAAAABBBBCCCCDDDD.mbproj", "x.json"];
        for name in strangers {
            folder.file(&format!("recovery/{name}"), "x");
        }
        let held = Lock::try_new(&place.join(format!("{}.lock", stems[2]))).unwrap();
        let pending = Backup::pending(&place);
        let order: Vec<_> = pending.iter().map(|backup| backup.stem.as_str()).collect();
        assert_eq!(order, [&stems[3], &stems[1], &stems[0]], "時間不合理時改看檔案時間");
        assert!(pending[2].project.is_some() && pending[0].project.is_none() && pending[1].project.is_none());
        drop(held);
        drop(pending);
        Backup::pending(&place).into_iter().for_each(Backup::discard);
        let mut left = strangers.to_vec();
        left.sort();
        assert_eq!(folder.backups(), left);
    }

    #[test]
    fn only_unused_music_is_cleared() {
        let folder = Folder::new("cache");
        let session = folder.session();
        let places = folder.places(session.folder());
        let kept = session.folder().join("clip_2.wav");
        let song = session.folder().join("youtube_1/abcdefghijk.m4a");
        let free = BTreeSet::from([session.folder().join("clip_1.wav"), session.folder().join("youtube_2/lmnopqrstuv.m4a")]);
        for file in free.iter().chain([&kept, &song]) {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "sound").unwrap();
        }
        let shared = folder.file("temp/mirrorbeat_audio/舊歌.wav", "");
        let opened = folder.file("temp/mirrorbeat_audio/專案用到.wav", "");
        let backed = folder.file("temp/mirrorbeat_audio/備份用到.wav", "");
        let recent = folder.file("temp/mirrorbeat_audio/新的備份用到.wav", "");
        let (alive, orphan) = ("a".repeat(32), "b".repeat(32));
        let backup = json!({
            "audio": { "path": backed.to_str(), "source": null }, "music": [{ "path": recent.to_str() }, {}, 3],
        });
        folder.file(&format!("recovery/{alive}.mbproj"), &backup.to_string());
        folder.file(&format!("recovery/{alive}_assets/audio.wav"), "");
        let assets = folder.file(&format!("recovery/{orphan}_assets/audio.wav"), "").parent().unwrap().to_owned();
        let upper = opened.with_file_name("專案用到.WAV"); // 路徑的寫法不同也要認得。
        let used = HashSet::from([kept.clone(), song.clone(), upper]);
        let names = |found: Vec<Leftover>| found.into_iter().map(|left| left.path).collect::<BTreeSet<_>>();

        // 有別的視窗開著時，共用的檔案都不碰。
        let other = folder.session();
        assert_eq!(names(places.unused(&used)), free);
        assert!(found(&places).is_empty());
        drop(other);
        assert_eq!(names(places.unused(&used)), &free | &BTreeSet::from([shared.clone()]));
        assert!(found(&places).iter().eq([&assets]));

        // Python 版還原之後，新的備份仍然用著那個資料夾。
        let using = json!({ "audio": { "path": assets.join("audio.wav").to_str() } });
        let python = folder.file(&format!("recovery/{}.mbproj", "c".repeat(32)), &using.to_string());
        assert!(found(&places).is_empty());
        fs::write(&python, "讀不出來").unwrap();
        assert!(found(&places).is_empty() && names(places.unused(&used)) == free);
        fs::remove_file(python).unwrap();
        clean(&places.unused(&used));
        clean(&places.leftovers());
        assert!(!shared.exists() && !assets.exists() && free.iter().all(|path| !path.exists()));
        assert!([kept, song, opened, backed, recent].iter().all(|path| path.exists()));
    }
}
