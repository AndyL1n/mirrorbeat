//! 從 YouTube 匯入音樂的視窗。下載交給使用者自己安裝的 yt-dlp。

use super::{open_with_system, App};
use crate::tasks::{self, Source};
use eframe::egui::{self, Event, Key, RichText, Ui, ViewportCommand};
use mirrorbeat::{
    tools::{self, Tool},
    youtube::{self, Download, Programs},
};
use std::path::{Path, PathBuf};

const OFFICIAL: &str = "https://github.com/yt-dlp/yt-dlp";
const TERMS: &str = "https://www.youtube.com/t/terms";
const INSTALL: &str = "winget install yt-dlp.yt-dlp";

pub(super) struct Import {
    pub open: bool,
    link: String,
    /// 剛切換到輸入連結的畫面，要把游標放進去。
    focus: bool,
    /// 還願意等幾個畫面。向系統要剪貼簿之後，內容會在接下來的畫面送來。
    clipboard: u8,
    /// 按了「再找一次」還是沒有。
    missing: bool,
    program: Option<PathBuf>,
    /// 測試會換掉它，才不會執行到這台電腦上真正的 yt-dlp。
    find: fn() -> Option<PathBuf>,
    /// 這次執行下載過、但沒有存進素材庫的音樂；同一支影片再貼一次就不必重新下載。
    downloads: Vec<Download>,
    attempts: usize,
}

impl Default for Import {
    fn default() -> Self {
        Self {
            open: false,
            link: String::new(),
            focus: false,
            clipboard: 0,
            missing: false,
            program: None,
            find: || tools::search(Tool::YtDlp),
            downloads: Vec::new(),
            attempts: 0,
        }
    }
}

/// 開啟瀏覽器。只收寫死在程式裡的網址，不會是別人給的內容。
fn link(ui: &mut Ui, text: &str, address: &'static str) {
    if ui.link(text).on_hover_text(address).clicked() {
        open_with_system(Path::new(address), false);
    }
}

/// 文字中間夾著連結的一段話。
fn sentence(ui: &mut Ui, before: &str, (text, address): (&str, &'static str), after: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.weak(before);
        link(ui, text, address);
        ui.weak(after);
    });
}

impl App {
    /// 要用的時候才找：剛裝好不必重新開啟程式，也不會拖慢啟動。
    pub(super) fn find_yt_dlp(&mut self) {
        let chosen = self.settings.yt_dlp.clone().filter(|path| path.is_absolute() && path.is_file());
        self.youtube.program = chosen.or_else(self.youtube.find);
    }

    pub(super) fn ask_youtube(&mut self) {
        if self.need_ffmpeg().is_none() {
            return; // 下載完也讀不了，先處理這個。
        }
        self.find_yt_dlp();
        self.youtube.open = true;
        self.youtube.missing = false;
        self.youtube.focus = true;
        self.youtube.link.clear();
        self.youtube.clipboard = 3;
        self.context.send_viewport_cmd(ViewportCommand::RequestPaste);
    }

    /// 剪貼簿裡剛好是影片連結就先填好。其他內容和這裡無關，不顯示也不留著。
    fn fill_from_clipboard(&mut self) {
        if self.youtube.clipboard == 0 {
            return;
        }
        self.youtube.clipboard -= 1;
        let pasted = self.context.input_mut(|input| {
            let place = input.events.iter().position(|event| matches!(event, Event::Paste(_)))?;
            Some(input.events.remove(place))
        });
        if let Some(Event::Paste(text)) = pasted {
            self.youtube.clipboard = 0;
            if youtube::video_id(&text).is_ok() {
                self.youtube.link = text.trim().into();
            }
        }
    }

    pub(super) fn youtube_dialog(&mut self, frame: &eframe::Frame) {
        if !self.youtube.open {
            return;
        }
        self.fill_from_clipboard();
        let context = self.context.clone();
        let modal = egui::Modal::new(egui::Id::unique("youtube")).show(&context, |ui| {
            ui.set_width(460.0);
            if self.youtube.program.is_some() {
                self.link_form(ui);
            } else {
                self.install_help(ui, frame);
            }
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
        match &video {
            Err(reason) if !self.youtube.link.trim().is_empty() => ui.colored_label(ui.visuals().warn_fg_color, reason),
            _ => ui.weak("只會下載這支影片的聲音，完成後可以框選要用的段落。"),
        };
        ui.add_space(4.0);
        sentence(ui, "請確認你有權使用這首音樂，並遵守", ("YouTube 服務條款", TERMS), "。");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let button = ui.add_enabled(video.is_ok(), egui::Button::new(RichText::new("下載").strong()));
            if button.clicked() || enter {
                if let Ok(id) = video {
                    self.fetch(&id);
                }
            }
            if ui.button("取消").clicked() {
                self.youtube.open = false;
            }
        });
    }

    fn install_help(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.heading("需要另外安裝 yt-dlp");
        ui.label("從 YouTube 匯入音樂要靠 yt-dlp 下載，它是免費的開放原始碼程式。只有這個功能用得到，不裝也不影響其他功能。");
        ui.add_space(8.0);
        ui.label("開啟「終端機」執行這行指令，會一併裝好它需要的 Deno 與 FFmpeg：");
        ui.horizontal(|ui| {
            ui.monospace(INSTALL);
            if ui.button("複製").clicked() {
                ui.ctx().copy_text(INSTALL.into());
            }
        });
        ui.add_space(8.0);
        ui.weak("裝好後按「再找一次」，不必重新開啟程式。");
        sentence(ui, "也可以從", ("yt-dlp 官方網站", OFFICIAL), "下載執行檔，再按「指定位置…」。");
        if self.youtube.missing {
            ui.colored_label(ui.visuals().warn_fg_color, "還是找不到 yt-dlp。");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("再找一次").clicked() {
                self.find_yt_dlp();
                self.youtube.missing = true;
            }
            if ui.button("指定位置…").clicked() {
                self.pick_yt_dlp(frame);
            }
            if ui.button("關閉").clicked() {
                self.youtube.open = false;
            }
        });
    }

    fn pick_yt_dlp(&mut self, frame: &eframe::Frame) {
        if let Some(file) = rfd::FileDialog::new().set_parent(frame).add_filter("yt-dlp", &["exe"]).pick_file() {
            self.settings.yt_dlp = Some(file);
            self.save_settings();
            self.find_yt_dlp();
        }
    }

    /// 設定視窗裡的那一段。
    pub(super) fn yt_dlp_setting(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.weak(match &self.youtube.program {
            Some(path) => path.display().to_string(),
            None => "沒有找到；按音樂區的「從 YouTube…」可以看安裝方法".into(),
        });
        if ui.button("指定 yt-dlp 位置…").clicked() {
            self.pick_yt_dlp(frame);
        }
    }

    // ------------------------------------------------------------ 下載

    fn fetch(&mut self, id: &str) {
        self.youtube.open = false;
        let library = self.shelf.library.clone();
        let stored = library.as_ref().and_then(|library| Some((library, library.find_youtube(id)?)));
        if let Some((library, track)) = stored {
            self.say(format!("素材庫裡已經有這支影片的音樂，直接使用：{}", track.title));
            let path = library.source(&track);
            return self.open_track(Source { title: track.title, path, ..Default::default() }, true);
        }
        let known = self.youtube.downloads.iter().find(|known| known.id == id && known.path.is_file());
        if let Some(Download { title, path, .. }) = known.cloned() {
            self.say(format!("已經下載過，直接使用：{title}"));
            return self.open_track(Source { title, path, ..Default::default() }, false);
        }
        let (Some(yt_dlp), Some(ffmpeg)) = (self.youtube.program.clone(), self.need_ffmpeg()) else {
            return;
        };
        let programs = Programs { yt_dlp, ffmpeg, deno: tools::search(Tool::Deno) };
        if let Err(error) = std::fs::create_dir_all(&self.session) {
            return self.warn("無法建立暫存資料夾", error.to_string());
        }
        self.youtube.attempts += 1;
        let folder = self.session.join(format!("youtube_{}", self.youtube.attempts));
        let cancel = self.start("從 YouTube 匯入");
        tasks::download(self.outbox.clone(), programs, self.youtube.link.clone(), folder, library, cancel);
    }

    /// 下載好、但沒有存進素材庫的音樂，檔案留在這次執行的暫存資料夾裡。
    pub(super) fn downloaded(&mut self, download: Download) {
        self.youtube.downloads.push(download);
    }
}

#[cfg(test)]
impl App {
    /// 指定要用哪一個 yt-dlp，不去找這台電腦上的。
    pub fn use_yt_dlp(&mut self, program: Option<PathBuf>) {
        self.youtube.find = || None;
        self.settings.yt_dlp = program;
    }

    pub fn status(&self) -> &str {
        &self.status
    }
}
