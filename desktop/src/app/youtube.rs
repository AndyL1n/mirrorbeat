//! 從 YouTube 匯入音樂的視窗。下載交給 yt-dlp，還沒有的程式按下載時一起裝好。

use super::{open_with_system, setup::primary, App};
use crate::tasks::{self, Source};
use eframe::egui::{self, Event, Key, Modifiers, Ui, ViewportCommand};
use mirrorbeat::{
    tools::Tool,
    youtube::{self, Download},
};
use std::path::Path;

const TERMS: &str = "https://www.youtube.com/t/terms";

#[derive(Default)]
pub(super) struct Import {
    pub open: bool,
    link: String,
    /// 剛切換到輸入連結的畫面，要把游標放進去。
    focus: bool,
    /// 向系統要了剪貼簿，內容還沒送來。
    clipboard: bool,
    /// 上一格結束時按著的 Ctrl 與 Shift。
    held: Modifiers,
    /// 要先裝好 FFmpeg 才能使用的影片代號，已經下載過。
    pub waiting: Option<String>,
    /// 最近查過的影片代號，與它是不是已經下載過。畫面每一格都要用，不必每次都讀檔。
    known: Option<(String, bool)>,
    /// 這次執行下載過、但沒有存進素材庫的音樂；同一支影片再貼一次就不必重新下載。
    downloads: Vec<Download>,
    attempts: usize,
}

/// 開啟瀏覽器。只收寫死在程式裡的網址，不會是別人給的內容。
pub(super) fn link(ui: &mut Ui, text: &str, address: &'static str) {
    if ui.link(text).on_hover_text(address).clicked() {
        open_with_system(Path::new(address), false);
    }
}

/// 文字中間夾著連結的一段話。
pub(super) fn sentence(ui: &mut Ui, before: &str, (text, address): (&str, &'static str), after: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.weak(before);
        link(ui, text, address);
        ui.weak(after);
    });
}

impl App {
    pub(super) fn ask_youtube(&mut self) {
        self.find_tools();
        self.youtube.open = true;
        self.youtube.focus = true;
        self.youtube.link.clear();
        self.youtube.known = None;
        self.youtube.clipboard = true;
        self.youtube.held = self.context.input(|input| input.modifiers);
        self.context.send_viewport_cmd(ViewportCommand::RequestPaste);
    }

    /// 剪貼簿裡剛好是影片連結就先填好。其他內容和這裡無關，不顯示也不留著。
    ///
    /// 內容不一定在下一格就送來，剪貼簿是空的就一直不會來。使用者自己按的貼上也是同樣的事件，
    /// 只能從按鍵分辨，那一次要留給輸入框。要在畫任何輸入框之前呼叫。
    pub(super) fn fill_from_clipboard(&mut self) {
        if !self.youtube.clipboard {
            return;
        }
        let held = &mut self.youtube.held;
        let pasted = self.context.input_mut(|input| {
            let place = input.events.iter().position(|event| match event {
                Event::ModifiersChanged(modifiers) => {
                    *held = *modifiers;
                    false
                }
                Event::Paste(_) => !held.command && !held.shift, // Ctrl+V 與 Shift+Insert。
                _ => false,
            });
            *held = input.modifiers;
            Some(input.events.remove(place?))
        });
        if let Some(Event::Paste(text)) = pasted {
            self.youtube.clipboard = false;
            if self.youtube.open && self.youtube.link.is_empty() && youtube::video_id(&text).is_ok() {
                self.youtube.link = text.trim().into();
            }
        }
    }

    /// 這支影片的聲音已經下載過，只需要 FFmpeg 就能用。
    fn is_downloaded(&mut self, id: &str) -> bool {
        if let Some((_, found)) = self.youtube.known.as_ref().filter(|(known, _)| known == id) {
            return *found;
        }
        let stored = self.shelf.library.as_ref().is_some_and(|library| library.find_youtube(id).is_some());
        let found = stored || self.youtube.downloads.iter().any(|known| known.id == id && known.path.is_file());
        self.youtube.known = Some((id.into(), found));
        found
    }

    pub(super) fn youtube_dialog(&mut self) {
        if !self.youtube.open {
            return;
        }
        let context = self.context.clone();
        let modal = egui::Modal::new(egui::Id::unique("youtube")).show(&context, |ui| {
            ui.set_width(460.0);
            self.link_form(ui);
        });
        if modal.should_close() {
            self.youtube.open = false;
        }
    }

    fn link_form(&mut self, ui: &mut Ui) {
        ui.heading("從 YouTube 匯入音樂");
        let title = ui.label("貼上影片的連結").id;
        let field = egui::TextEdit::singleline(&mut self.youtube.link)
            .hint_text("https://www.youtube.com/watch?v=…")
            .desired_width(f32::INFINITY);
        let field = ui.add(field).labelled_by(title);
        let video = youtube::video_id(&self.youtube.link);
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if std::mem::take(&mut self.youtube.focus) || (enter && video.is_err()) {
            field.request_focus();
        }
        let downloaded = video.as_ref().is_ok_and(|id| self.is_downloaded(id));
        match &video {
            Ok(_) if downloaded => ui.weak("這支影片的聲音已經下載過，會直接使用，不再下載。"),
            Err(reason) if !self.youtube.link.trim().is_empty() => ui.colored_label(ui.visuals().warn_fg_color, reason),
            _ => ui.weak("只會下載這支影片的聲音，完成後可以框選要用的段落。"),
        };
        ui.add_space(4.0);
        sentence(ui, "請確認你有權使用這首音樂，並遵守", ("YouTube 服務條款", TERMS), "。");
        ui.add_space(4.0);
        let label = match (self.needs_setup(downloaded), downloaded) {
            (true, true) => "安裝並使用",
            (true, false) => "安裝並下載",
            (false, true) => "直接使用",
            (false, false) => "下載",
        };
        let installing = self.youtube_terms(ui, downloaded, label);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = ui.add_enabled(video.is_ok(), primary(ui, label));
            if enter && installing {
                button.request_focus(); // 要裝東西的話，一定要按下寫清楚的按鈕才算數。
            } else if button.clicked() || enter {
                if let Ok(id) = video {
                    self.fetch(&id, installing);
                }
            }
            if ui.button("取消").clicked() {
                self.youtube.open = false;
            }
        });
    }

    // ------------------------------------------------------------ 下載

    /// 裝好 FFmpeg 了，接著使用剛才在等它的那支影片。回傳有沒有。
    pub(super) fn fetch_waiting(&mut self) -> bool {
        let waiting = self.youtube.waiting.take();
        waiting.inspect(|id| self.fetch(id, false)).is_some()
    }

    /// agreed 是使用者看過要安裝什麼，才按下按鈕。
    fn fetch(&mut self, id: &str, agreed: bool) {
        self.youtube.open = false;
        self.youtube.known = None;
        if self.is_downloaded(id) && self.need_ffmpeg().is_none() {
            self.youtube.waiting = Some(id.into());
            if agreed {
                self.install_tools(vec![Tool::Ffmpeg]);
            }
            return;
        }
        let stored = self.shelf.library.clone().and_then(|library| Some((library.find_youtube(id)?, library)));
        if let Some((track, library)) = stored {
            self.say(format!("素材庫裡已經有這支影片的音樂，直接使用：{}", track.title));
            let path = library.source(&track);
            return self.open_track(Source { title: track.title, path, ..Default::default() }, true);
        }
        let known = self.youtube.downloads.iter().find(|known| known.id == id && known.path.is_file());
        if let Some(Download { title, path, .. }) = known.cloned() {
            self.say(format!("已經下載過，直接使用：{title}"));
            return self.open_track(Source { title, path, ..Default::default() }, false);
        }
        self.download(Vec::new());
    }

    /// 下載剛才貼上的連結。renew 是要先換成最新版的程式，不用現有的。
    pub(super) fn download(&mut self, renew: Vec<Tool>) {
        if let Err(error) = std::fs::create_dir_all(&self.session) {
            return self.warn("無法建立暫存資料夾", error.to_string());
        }
        self.youtube.attempts += 1;
        let folder = self.session.join(format!("youtube_{}", self.youtube.attempts));
        let (supplies, library) = (self.supplies(renew), self.shelf.library.clone());
        let cancel = self.start("從 YouTube 匯入");
        tasks::download(self.outbox.clone(), supplies, self.youtube.link.clone(), folder, library, cancel);
    }

    /// 下載好、但沒有存進素材庫的音樂，檔案留在這次執行的暫存資料夾裡。
    pub(super) fn downloaded(&mut self, download: Download) {
        self.youtube.downloads.push(download);
    }
}

#[cfg(test)]
impl App {
    pub fn status(&self) -> &str {
        &self.status
    }
}
