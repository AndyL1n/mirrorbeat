//! 當機復原與暫存清理。
//!
//! 還沒存的變動定期寫成備份，存檔、開新或正常關閉時刪掉。下次啟動時備份還在，就代表上次沒有正常結束。

use super::{
    project::{human, is_project},
    takes_key, App,
};
use crate::{
    model::Document,
    settings::Settings,
    tasks::{self, Message, Outbox},
};
use eframe::egui::{self, Key, RichText, Ui};
use mirrorbeat::{
    housekeeping::{self, AutoSave, Backup, Places, Session},
    project::Project,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// 編輯不斷時，多久備份一次。
const INTERVAL: Duration = Duration::from_secs(60);

/// 備份的工作都由同一個執行緒照順序做，刪掉之後才不會又被晚到的寫入補回來。
enum Order {
    Save {
        project: Box<Project>,
        original: Option<PathBuf>,
        /// 已經還原的舊備份；新的寫好才刪。
        replaces: Option<Backup>,
    },
    Clear,
}

/// 等使用者決定要不要還原。
struct Question {
    /// 由新到舊，一次問一份。
    backups: Vec<Backup>,
    /// 一開始有幾份。
    total: usize,
    /// 問完之後要開啟的檔案。
    files: Vec<PathBuf>,
}

/// 份數與位元組數。
type Count = (usize, u64);

/// 在背景算出來的大小。
struct Sizes {
    left: Count,
    /// 這次清掉的。
    cleaned: Option<Count>,
    /// 音樂素材庫的歌曲數、片段數與位元組數。
    library: Option<(usize, usize, u64)>,
}

/// 設定視窗裡顯示的大小。
#[derive(Default)]
struct Cache {
    /// 背景正在計算。
    work: Option<Receiver<Sizes>>,
    left: Option<Count>,
    cleaned: Option<Count>,
    library: Option<(usize, usize, u64)>,
    /// 最近一次畫出來是第幾格。
    shown: u64,
}

pub(super) struct Recovery {
    session: Session,
    places: Places,
    writer: Option<(Sender<Order>, JoinHandle<()>)>,
    failed: Arc<AtomicBool>,
    /// 最近一次交出去備份的內容與時間。
    backed: Option<Document>,
    written: Option<Instant>,
    question: Option<Question>,
    /// 只問了正要開啟的專案，其他的備份還沒問過。
    others: bool,
    /// 還原之後接著加入的照片或音樂。
    files: Vec<PathBuf>,
    cache: Cache,
}

fn write_backups(mut saver: AutoSave, session: &Path, orders: Receiver<Order>, failed: &AtomicBool, outbox: &Outbox) {
    let mut problem = None;
    for order in orders {
        let Order::Save { project, original, replaces } = order else {
            saver.clear();
            continue;
        };
        let save = AssertUnwindSafe(|| saver.save(&project, original.as_deref(), session));
        match catch_unwind(save).unwrap_or_else(|_| Err("發生未預期的錯誤".into())) {
            Ok(()) => {
                problem = None;
                if let Some(old) = replaces {
                    old.discard();
                }
            }
            Err(error) => {
                failed.store(true, Ordering::Relaxed);
                // 磁碟滿了的時候每次都會失敗，說一次就好。
                if problem.as_ref() != Some(&error) {
                    outbox.send(Message::Notice(format!("自動備份失敗：{error}")));
                    problem = Some(error);
                }
                outbox.context.request_repaint(); // 叫醒視窗，之後再試。
            }
        }
    }
}

/// 是不是同一個位置。只比對文字，不去查看檔案：原本的專案可能放在已經斷線的網路磁碟機。
fn is_same_place(first: &Path, second: &Path) -> bool {
    let plain = |path: &Path| {
        let path = std::path::absolute(path).ok()?.to_string_lossy().into_owned();
        Some(if cfg!(windows) { path.to_lowercase() } else { path })
    };
    plain(first).is_some_and(|first| plain(second) == Some(first))
}

impl Recovery {
    pub fn new(settings: &Settings, outbox: &Outbox) -> Self {
        let session = Session::start(&settings.temporary);
        let failed = Arc::new(AtomicBool::new(false));
        let backups = settings.folder.as_ref().map(|folder| folder.join("recovery"));
        let writer = backups.clone().map(|folder| {
            let (sender, orders) = channel();
            let (session, failed, outbox) = (session.folder().to_owned(), failed.clone(), outbox.clone());
            let work = move || write_backups(AutoSave::new(folder), &session, orders, &failed, &outbox);
            (sender, thread::spawn(work))
        });
        Self {
            places: Places {
                temporary: settings.temporary.clone(),
                backups,
                session: session.folder().to_owned(),
            },
            session,
            writer,
            failed,
            backed: None,
            written: None,
            question: None,
            others: false,
            files: Vec::new(),
            cache: Cache::default(),
        }
    }

    /// 這次執行的工作資料夾。
    pub fn folder(&self) -> PathBuf {
        self.session.folder().to_owned()
    }

    pub fn is_asking(&self) -> bool {
        self.question.is_some()
    }

    fn send(&self, order: Order) {
        if let Some((orders, _)) = &self.writer {
            let _ = orders.send(order);
        }
    }
}

impl Drop for Recovery {
    fn drop(&mut self) {
        // 等交代的備份工作做完，工作資料夾才能刪。
        if let Some((orders, thread)) = self.writer.take() {
            drop(orders);
            let _ = thread.join();
        }
    }
}

impl App {
    // ------------------------------------------------------------ 啟動與結束

    /// 清掉殘留的暫存，詢問要不要還原，再開啟指定的檔案。正要開啟某個專案時只問那個專案的備份。
    pub(super) fn start_up(&mut self, files: Vec<PathBuf>) {
        self.clean_leftovers();
        let mut backups = self.recovery.places.backups.as_deref().map(Backup::pending).unwrap_or_default();
        if let Some(opening) = files.iter().find(|file| is_project(file)) {
            let total = backups.len();
            let same = |backup: &Backup| backup.project.as_ref().is_some_and(|project| is_same_place(project, opening));
            backups.retain(same);
            self.recovery.others = backups.len() < total;
        }
        self.ask(Question { total: backups.len(), backups, files });
    }

    /// 專案開好之後才說，不然會被開啟的訊息蓋掉。
    pub(super) fn mention_other_backups(&mut self) {
        if std::mem::take(&mut self.recovery.others) {
            self.say_more("另外還有沒存檔的自動備份，直接開啟程式時會詢問是否還原");
        }
    }

    /// 檔案可能很多，放在背景才不會拖慢啟動。
    fn clean_leftovers(&self) {
        let (places, outbox) = (self.recovery.places.clone(), self.outbox.clone());
        thread::spawn(move || {
            let (mut count, mut bytes) = (0, 0);
            // 剛當掉的話，FFmpeg 可能還在替寫到一半的影片收尾，過一會兒再試。
            for wait in [0, 3, 15] {
                thread::sleep(Duration::from_secs(wait));
                let found = places.leftovers();
                let cleaned = housekeeping::clean(&found);
                count += cleaned.0;
                bytes += cleaned.1;
                if cleaned.0 == found.len() {
                    break;
                }
            }
            if count > 0 {
                let size = human(bytes);
                outbox.send(Message::Log(format!("已清除上次沒有正常結束而殘留的暫存 {count} 份（{size}）")));
            }
        });
    }

    pub(super) fn stop_recovery(&mut self) {
        if thread::panicking() {
            return; // 程式出錯了，備份要留著。
        }
        if !self.is_dirty() || self.storage.closing {
            self.recovery.send(Order::Clear);
        } else if self.recovery.backed.as_ref() != Some(&self.document) {
            // 沒有問過使用者就結束，等於沒有正常關閉，把最後的樣子留下來。
            self.write_backup(None);
        }
    }

    // ------------------------------------------------------------ 備份

    /// 把還沒存的變動寫成備份。每次更新都會呼叫，視窗縮到最小時也會。
    pub(super) fn back_up(&mut self) {
        if self.recovery.failed.swap(false, Ordering::Relaxed) {
            self.recovery.backed = None; // 沒有寫成，之後再試。
        }
        if !self.is_dirty() {
            // 存檔、開新，或是復原到沒有變動，備份就用不到了。
            if self.recovery.written.take().is_some() {
                self.recovery.backed = None;
                self.recovery.send(Order::Clear);
            }
            return;
        }
        if self.busy.is_some() || self.recovery.backed.as_ref() == Some(&self.document) {
            return;
        }
        if !self.history.is_settled(&self.document) {
            // 拖曳到一半的樣子不必留。停下來之後可能沒有人再動滑鼠，要自己醒來看。
            return self.context.request_repaint_after(Duration::from_millis(500));
        }
        match self.recovery.written.map(|time| INTERVAL.saturating_sub(time.elapsed())) {
            Some(wait) if !wait.is_zero() => self.context.request_repaint_after(wait),
            _ => self.write_backup(None),
        }
    }

    /// 素材換了位置，已經寫下的備份還指著舊的，所以馬上重寫，不等下一次。
    pub(super) fn renew_backup(&mut self) {
        if self.recovery.written.is_some() && self.recovery.backed.as_ref() != Some(&self.document) {
            self.write_backup(None);
        }
    }

    fn write_backup(&mut self, replaces: Option<Backup>) {
        self.recovery.send(Order::Save {
            project: Box::new(self.document.to_project()),
            original: self.storage.path.clone(),
            replaces,
        });
        self.recovery.backed = Some(self.document.clone());
        self.recovery.written = Some(Instant::now());
    }

    // ------------------------------------------------------------ 還原

    /// 還有備份就繼續問，問完才開啟檔案。
    fn ask(&mut self, question: Question) {
        if question.backups.is_empty() {
            self.open_files(question.files);
        } else {
            self.recovery.question = Some(question);
        }
    }

    pub(super) fn recovery_dialog(&mut self) {
        let Some(question) = &self.recovery.question else {
            return;
        };
        let Some(backup) = question.backups.first() else {
            return;
        };
        let place = format!("{} / {}", question.total - question.backups.len() + 1, question.total);
        let project = backup.project.as_deref().and_then(Path::file_name);
        let project = project.map_or("未命名專案".into(), |name| name.to_string_lossy());
        let time = chrono::DateTime::<chrono::Local>::from(backup.time).format("%Y-%m-%d %H:%M");
        enum Answer {
            Restore,
            Discard,
            Later,
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("recovery")).show(&self.context.clone(), |ui| {
            ui.set_width(420.0);
            ui.heading("還原上次的內容");
            if question.total > 1 {
                ui.label(format!("上次沒有正常結束，留有 {} 份還沒存檔的自動備份，一份一份決定：", question.total));
                ui.weak(place);
            } else {
                ui.label("上次沒有正常結束，留有一份還沒存檔的自動備份：");
            }
            ui.add_space(4.0);
            ui.label(RichText::new(project).strong());
            ui.weak(time.to_string());
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new("還原").strong()).clicked() {
                    answer = Some(Answer::Restore);
                }
                if ui.button("捨棄").on_hover_text("刪掉這份備份，不能再還原").clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button("稍後再說").clicked() {
                    answer = Some(Answer::Later);
                }
            });
        });
        if takes_key(&modal, Key::Enter) {
            answer = answer.or(Some(Answer::Restore));
        }
        if modal.should_close() {
            answer = answer.or(Some(Answer::Later));
        }
        let Some(answer) = answer else {
            return;
        };
        let Some(mut question) = self.recovery.question.take() else {
            return;
        };
        let backup = question.backups.remove(0);
        match answer {
            Answer::Restore => {
                // 一次只能編輯一份，其餘的留到下次。已經決定還原，也不再開啟別的專案。
                self.recovery.others |= !question.backups.is_empty();
                question.files.retain(|file| !is_project(file));
                self.recovery.files = question.files;
                let cancel = self.start("還原上次的內容");
                let places = self.recovery.places.clone();
                tasks::restore(self.outbox.clone(), backup, places, self.ffmpeg.clone(), cancel);
            }
            Answer::Discard => {
                backup.discard();
                self.ask(question);
            }
            Answer::Later => {
                self.say("自動備份還留著，下次開啟程式時會再詢問");
                self.ask(question);
            }
        }
    }

    /// 備份的內容已經放上畫面。complete 是素材都找得到。
    pub(super) fn finish_restore(&mut self, backup: Backup, complete: bool) {
        // 先有新的備份，才刪掉舊的。有素材找不到時舊的先留著：可能只是外接硬碟沒接上。
        self.write_backup(complete.then_some(backup));
        self.say("已還原自動備份，確認沒問題後記得存檔");
        if !complete {
            self.say_more("有素材找不到，原本的自動備份先留著，下次開啟程式時可以再還原一次");
        }
        let files = std::mem::take(&mut self.recovery.files);
        self.open_files(files);
    }

    // ------------------------------------------------------------ 清除快取

    pub(super) fn cache_section(&mut self, ui: &mut Ui) {
        let pass = self.context.cumulative_pass_nr();
        let cache = &mut self.recovery.cache;
        // 上一格沒有畫，就是剛打開設定視窗。
        if cache.shown + 1 < pass && cache.work.is_none() {
            *cache = Cache::default();
        }
        cache.shown = pass;
        match cache.work.as_ref().map(Receiver::try_recv) {
            Some(Ok(sizes)) => {
                (cache.work, cache.left, cache.library) = (None, Some(sizes.left), sizes.library);
                cache.cleaned = sizes.cleaned.or(cache.cleaned);
            }
            Some(Err(TryRecvError::Disconnected)) => (cache.work, cache.left) = (None, Some((0, 0))),
            _ => {}
        }
        if cache.work.is_none() && cache.left.is_none() {
            self.count_cache(false);
        }

        let Cache { work, left, cleaned, library, .. } = &self.recovery.cache;
        let left = left.filter(|_| work.is_none());
        let mut clear = false;
        ui.horizontal(|ui| {
            match left {
                None => ui.weak("計算中…"),
                Some((0, _)) => ui.weak("沒有可以清除的暫存"),
                Some((count, bytes)) => ui.label(format!("可以清除 {count} 份，共 {}", human(bytes))),
            };
            let button = ui.add_enabled(left.is_some_and(|(count, _)| count > 0), egui::Button::new("清除快取"));
            clear = button
                .on_hover_text(
                    "清掉上次沒有正常結束所留下的檔案，以及現在用不到的音樂片段。\n\
                     目前的作品、其他開著的視窗、專案旁邊的素材和音樂素材庫都不會動到",
                )
                .clicked();
            if let Some((count, bytes)) = cleaned {
                ui.weak(format!("已清除 {count} 份，釋放 {}", human(*bytes)));
            }
        });
        match library {
            Some((songs, clips, bytes)) => {
                ui.weak(format!("音樂素材庫：{songs} 首、{clips} 個片段，共 {}（不會被清除）", human(*bytes)));
            }
            None if work.is_some() => {
                ui.weak("音樂素材庫：計算中…");
            }
            None => {}
        }
        if clear {
            self.count_cache(true);
        }
    }

    /// 在背景算出可以清掉多少；clean 時先清掉再算。
    fn count_cache(&mut self, clean: bool) {
        let mut used = self.history.files();
        used.extend(self.document.files().cloned());
        let (places, library, context) =
            (self.recovery.places.clone(), self.shelf.library.clone(), self.context.clone());
        let (sender, work) = channel();
        self.recovery.cache.work = Some(work);
        thread::spawn(move || {
            let find = || {
                // 殘留很多時要算一會兒。先看自己的資料夾，才不會把這段期間新擷取的片段當成沒人用。
                let mut found = places.unused(&used);
                found.extend(places.leftovers());
                found
            };
            let cleaned = clean.then(|| housekeeping::clean(&find()));
            let left = find();
            let _ = sender.send(Sizes {
                left: (left.len(), left.iter().map(|left| left.size).sum()),
                cleaned,
                library: library.map(|library| library.stats()),
            });
            context.request_repaint();
        });
    }
}

#[cfg(test)]
impl App {
    pub fn project_path(&self) -> Option<&Path> {
        self.storage.path.as_deref()
    }
}
