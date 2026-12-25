//! 專案的開啟與存檔，以及離開目前的作品之前的詢問。

use super::{file_dialog, takes_key, App, NAME};
use crate::{
    model::{Cover, Document, History, Item, Song},
    tasks::{self, Opening, SaveJob},
};
use eframe::egui::{self, Key, Ui, ViewportCommand};
use mirrorbeat::{
    photo::has_extension,
    project::{assets_folder, Project, Saved, EXTENSION},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// 處理完還沒存的變動之後要做的事。
#[derive(Clone)]
pub(super) enum Next {
    New,
    /// 專案檔，以及開好之後接著加入的檔案。
    Open(PathBuf, Vec<PathBuf>),
    Close,
}

/// 目前的作品存在哪裡、存了沒有。
#[derive(Default)]
pub(super) struct Storage {
    /// None 是還沒存過。
    pub path: Option<PathBuf>,
    /// 還沒有存檔的位置時，建議的檔名。開啟時少了素材的專案用它，才不會蓋掉原本完整的那一份。
    suggested: Option<PathBuf>,
    /// 上次存檔或剛開啟時的內容；和現在不同就是有變動還沒存。None 是還沒存過。
    clean: Option<Document>,
    /// 正在存的內容。
    saving: Option<Document>,
    /// 各個素材上次存檔時複製到哪裡。
    copies: HashMap<PathBuf, PathBuf>,
    /// 正在輸出的內容。
    pub exporting: Option<Document>,
    /// 輸出過的影片與當時的內容。之後沒有再改，離開時就直接存檔，不必詢問。
    pub rendered: Option<(PathBuf, Document)>,
    /// 等使用者決定要不要存檔。
    pub asking: Option<Next>,
    /// 詢問之前就開著的訊息，問完再放回來。
    held: Option<(String, String)>,
    /// 存好之後接著做的事。
    pub next: Option<Next>,
    /// 該問的都問過了，可以關閉。
    pub closing: bool,
    title: String,
}

impl Storage {
    /// 拿來比對有沒有變動的內容。檔案換了位置時要一起更新，才不會變成還沒存檔。
    pub fn documents_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        let rendered = self.rendered.iter_mut().map(|(_, document)| document);
        self.clean.iter_mut().chain(&mut self.saving).chain(&mut self.exporting).chain(rendered)
    }

    /// 素材換了位置，但內容沒變；下次存檔不必再複製一次。
    pub fn moved(&mut self, from: &Path, to: &Path) {
        if let Some(copy) = self.copies.get(from).cloned() {
            self.copies.insert(to.to_owned(), copy);
        }
    }
}

pub(super) fn is_project(path: &Path) -> bool {
    has_extension(path, &[EXTENSION])
}

/// 「作品.mbproj」少了素材時，另存成「作品（缺素材）.mbproj」。
fn incomplete(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}（缺素材）.{EXTENSION}"))
}

pub(super) fn human(bytes: u64) -> String {
    let megabytes = bytes as f64 / f64::from(1 << 20);
    if megabytes < 1.0 {
        format!("{} KB", bytes.div_ceil(1024))
    } else if megabytes < 1024.0 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{:.2} GB", megabytes / 1024.0)
    }
}

impl App {
    pub fn is_dirty(&self) -> bool {
        // 還沒加入任何東西時，只調了設定不算作品。
        let named = self.storage.path.is_some() || self.storage.suggested.is_some();
        self.storage.clean.as_ref() != Some(&self.document) && (named || !self.document.is_empty())
    }

    /// 離開目前的作品（關閉、開新、開別的）。有變動還沒存就先處理。
    pub(super) fn leave(&mut self, next: Next) {
        if self.busy.is_some() {
            return;
        }
        if !self.is_dirty() {
            return self.go(next);
        }
        // 輸出之後又改過，就和一般的變動一樣先問，不能默默蓋掉專案檔。
        let rendered = self.storage.rendered.as_ref().filter(|(_, document)| *document == self.document);
        let path = rendered.and_then(|(video, _)| match &self.storage.path {
            Some(path) => Some(path.clone()),
            // 影片旁邊已經有同名的專案時不能直接蓋掉。
            None => Some(video.with_extension(EXTENSION)).filter(|path| !path.exists()),
        });
        match path {
            Some(path) => {
                self.say("已輸出過影片，自動儲存草稿");
                self.storage.next = Some(next);
                self.save_to(path);
            }
            None => {
                // 詢問時別的對話框都先收起來，聲音也停下來。
                self.storage.asking = Some(next);
                self.storage.held = self.notice.take().or(self.storage.held.take()); // 可能又按了一次關閉。
                if let Some(trim) = &mut self.trim {
                    trim.stop();
                }
            }
        }
    }

    fn go(&mut self, next: Next) {
        match next {
            Next::New => self.new_project(),
            Next::Open(path, files) => {
                self.recovery.files = files;
                let cancel = self.start("開啟專案");
                tasks::open_project(self.outbox.clone(), path, self.ffmpeg.clone(), cancel);
            }
            Next::Close => {
                self.storage.closing = true;
                self.context.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    /// 使用者要關閉視窗。
    pub(super) fn check_close(&mut self, ui: &Ui) {
        if self.storage.closing || !ui.input(|input| input.viewport().close_requested()) {
            return;
        }
        if self.show_settings {
            self.save_settings(); // 平常是關掉「設定」時才存。
        }
        if self.busy.is_some() {
            self.context.send_viewport_cmd(ViewportCommand::CancelClose);
            self.status = "還有工作在進行中，請先取消或等它完成再關閉".into();
        } else if self.is_dirty() {
            self.context.send_viewport_cmd(ViewportCommand::CancelClose);
            self.leave(Next::Close);
        }
    }

    /// 檔名；有變動還沒存就加上星號。
    pub(super) fn project_name(&self) -> String {
        let name = self.storage.path.as_deref().or(self.storage.suggested.as_deref()).and_then(Path::file_name);
        let name = name.map_or("未命名專案".into(), |name| name.to_string_lossy());
        format!("{name}{}", if self.is_dirty() { "*" } else { "" })
    }

    pub(super) fn update_title(&mut self) {
        let title = format!("{NAME} — {}", self.project_name());
        if title != self.storage.title {
            self.context.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.storage.title = title;
        }
    }

    // ------------------------------------------------------------ 開新與開啟

    /// 目前的內容就是起點：清掉上一個作品留下的紀錄。
    fn start_over(&mut self, path: Option<PathBuf>) {
        self.storage = Storage {
            path,
            clean: Some(self.document.clone()),
            title: std::mem::take(&mut self.storage.title),
            ..Default::default()
        };
        self.history = History::new(&self.document);
        self.review_only = false;
        self.exported = None;
        self.current = 0;
        self.selected.clear();
        self.pick = None;
        self.player.stop();
        self.viewer.clear();
        self.after_change_of_items();
    }

    fn new_project(&mut self) {
        let mut setup = self.document.setup.clone();
        setup.texts.titles.clear(); // 標題是這支影片的內容，其餘的樣式與設定沿用。
        self.document = Document {
            setup,
            ..Default::default()
        };
        self.start_over(None);
        self.say("已開新專案");
    }

    pub(super) fn show_project(&mut self, opening: Opening) {
        self.busy = None;
        // 同一個檔案用了好幾次也共用一份。
        let media: HashMap<PathBuf, _> = opening.media.into_iter().map(|media| (media.path.clone(), self.media(media))).collect();
        let Project { setup, shots, layers, sounds } = opening.project;
        self.document = Document {
            setup,
            items: shots.into_iter().filter_map(|shot| Some(Item::new(media.get(&shot.path)?.clone(), shot))).collect(),
            covers: layers.into_iter().filter_map(|layer| Some(Cover::new(media.get(&layer.path)?.clone(), layer))).collect(),
            songs: sounds.into_iter().map(|sound| Song::new(sound, None)).collect(),
        };
        let (restored, missing) = (opening.backup, opening.missing);
        // 略過的素材已經不在這份內容裡，直接存回去就永遠不見了，所以不記原本的位置。
        let suggested = opening.path.as_deref().filter(|_| !missing.is_empty()).map(incomplete);
        self.start_over(opening.path.clone().filter(|_| missing.is_empty()));
        if restored.is_some() || !missing.is_empty() {
            self.storage.clean = None; // 現在的內容和專案檔不一樣。
        }
        self.storage.suggested = suggested;
        if let (Some(path), None) = (&opening.path, &restored) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let count = self.document.items.len();
            self.say(format!("已開啟專案：{name}（主畫面 {count} 個片段）\n{}", path.display()));
            if opening.outside > 0 {
                self.say_more(format!("有 {} 個素材不在專案旁邊的資料夾，再存一次就會一起複製進去", opening.outside));
            }
        }
        if !missing.is_empty() {
            let more = if missing.len() > 12 { "\n…" } else { "" };
            let list = missing[..missing.len().min(12)].join("\n");
            let text = format!(
                "以下 {} 個檔案找不到或打不開，已經略過：\n{list}{more}\n\n\
                 原本的專案檔不會更動，存檔時會另存成新的檔案。把素材放回原本的位置，再開啟一次就會完整。",
                missing.len()
            );
            self.warn("有素材找不到", text);
        }
        if let Some(backup) = restored {
            self.finish_restore(backup, missing.is_empty());
        }
        self.mention_doubtful();
        self.mention_other_backups();
        let files = std::mem::take(&mut self.recovery.files);
        self.open_files(files);
    }

    fn pick_project(&mut self, frame: &eframe::Frame) {
        let file = file_dialog(frame)
            .set_title("開啟專案")
            .add_filter("MirrorBeat 專案", &[EXTENSION])
            .pick_file();
        if let Some(file) = file {
            self.leave(Next::Open(file, Vec::new()));
        }
    }

    // ------------------------------------------------------------ 存檔

    /// 回傳有沒有開始存；使用者取消選擇位置就沒有。
    fn save(&mut self, frame: &eframe::Frame) -> bool {
        match self.storage.path.clone() {
            Some(path) => {
                self.save_to(path);
                true
            }
            None => self.save_as(frame),
        }
    }

    fn save_as(&mut self, frame: &eframe::Frame) -> bool {
        let mut dialog = file_dialog(frame)
            .set_title("儲存專案")
            .add_filter("MirrorBeat 專案", &[EXTENSION]);
        let place = self.storage.path.as_deref().or(self.storage.suggested.as_deref());
        dialog = match place.and_then(|path| Some((path.parent()?, path.file_name()?))) {
            Some((folder, name)) => dialog.set_directory(folder).set_file_name(name.to_string_lossy()),
            None => dialog.set_file_name(format!("{}.{EXTENSION}", self.settings.output_name())),
        };
        let Some(mut path) = dialog.save_file() else {
            return false;
        };
        if !is_project(&path) {
            path.as_mut_os_string().push(format!(".{EXTENSION}"));
            if path.exists() {
                self.warn("儲存專案", format!("{} 已經存在，請換個檔名。", path.display()));
                return false;
            }
        }
        self.save_to(path);
        true
    }

    pub fn save_to(&mut self, path: PathBuf) {
        self.history.commit(&self.document);
        let job = SaveJob {
            project: self.document.to_project(),
            path,
            bundle: self.settings.bundle,
            session: self.session.clone(),
            library: self.library_folder(),
            keep: self.history.files(),
            known: self.storage.copies.clone(),
        };
        self.storage.saving = Some(self.document.clone());
        let cancel = self.start("儲存專案");
        tasks::save_project(self.outbox.clone(), job, cancel);
    }

    pub(super) fn finish_save(&mut self, path: PathBuf, saved: Saved) {
        self.busy = None;
        self.say(format!("已儲存專案：{}", path.display()));
        if saved.copied > 0 {
            let folder = assets_folder(&path);
            let folder = folder.file_name().unwrap_or_default().to_string_lossy();
            self.say(format!("已儲存，素材放在 {folder}（這次複製 {}）", human(saved.copied)));
        }
        if let Some(document) = self.storage.saving.take() {
            self.storage.clean = Some(document);
        }
        self.storage.rendered = None; // 已經存好了，再有變動就是新的。
        self.storage.path = Some(path);
        self.storage.copies.extend(saved.copies);
        if !saved.missing.is_empty() {
            let list = saved.missing.join("\n");
            self.warn("有素材已經不見了", format!("這些檔案找不到，專案裡只記下原本的位置：\n{list}"));
        }
        if let Some(next) = self.storage.next.take() {
            self.go(next);
        }
    }

    // ------------------------------------------------------------ 選單與詢問

    pub(super) fn project_menu(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.menu_button("專案", |ui| {
            let mut item = |text: &str, key: &str| ui.add(egui::Button::new(text).shortcut_text(key)).clicked();
            if item("開新專案", "Ctrl+N") {
                self.leave(Next::New);
            }
            if item("開啟專案…", "Ctrl+O") {
                self.pick_project(frame);
            }
            if item("儲存專案", "Ctrl+S") {
                self.save(frame);
            }
            if item("另存新檔…", "Ctrl+Shift+S") {
                self.save_as(frame);
            }
        });
    }

    pub(super) fn project_shortcuts(&mut self, ui: &Ui, frame: &eframe::Frame) {
        let control = egui::Modifiers::COMMAND;
        let pressed = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(control | egui::Modifiers::SHIFT, Key::S) {
            self.save_as(frame);
        } else if pressed(control, Key::S) {
            self.save(frame);
        } else if pressed(control, Key::O) {
            self.pick_project(frame);
        } else if pressed(control, Key::N) {
            self.leave(Next::New);
        }
    }

    #[cfg(test)]
    pub fn is_asking(&self) -> bool {
        self.storage.asking.is_some()
    }

    pub(super) fn leave_dialog(&mut self, frame: &eframe::Frame) {
        let Some(next) = self.storage.asking.clone() else {
            return;
        };
        #[derive(PartialEq)]
        enum Answer {
            Save,
            Discard,
            Cancel,
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("leave")).show(&self.context.clone(), |ui| {
            ui.set_width(420.0);
            ui.heading("尚未儲存");
            ui.label("這個專案有變動還沒存檔，要先儲存嗎？");
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(egui::RichText::new("儲存").strong()).clicked() {
                    answer = Some(Answer::Save);
                }
                if ui.button("不儲存").clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button("取消").clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        if takes_key(&modal, Key::Enter) {
            answer = answer.or(Some(Answer::Save));
        }
        if modal.should_close() {
            answer = answer.or(Some(Answer::Cancel));
        }
        if answer.is_some() {
            self.storage.asking = None;
            if self.notice.is_none() {
                self.notice = self.storage.held.take();
            }
        }
        match answer {
            Some(Answer::Save) => {
                self.storage.next = Some(next);
                if !self.save(frame) {
                    self.storage.next = None;
                }
            }
            Some(Answer::Discard) => self.go(next),
            _ => {}
        }
    }
}
