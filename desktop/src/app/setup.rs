//! FFmpeg、yt-dlp 與 Deno：要用的時候才找，沒有就一鍵安裝，使用者不必知道它們放在哪裡。

use super::{
    project::human,
    section,
    youtube::{link, sentence},
    App,
};
use crate::tasks::{self, Message, Outbox};
use eframe::egui::{self, vec2, Button, RichText, Role, ScrollArea, Ui, WidgetInfo};
use mirrorbeat::{
    tools::{Installed, Step, Tool, Toolbox},
    youtube::{self, Download, Programs},
    CANCELLED,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

/// 從 YouTube 匯入要用到的程式，依安裝的順序。
const FOR_YOUTUBE: [Tool; 3] = [Tool::YtDlp, Tool::Deno, Tool::Ffmpeg];

/// 都是我們安裝的，或電腦上原有的已經能用時，安裝按鈕上的字。
const UPDATE: &str = "更新";
const ANOTHER: &str = "另外安裝";

/// 背景工作送回來的消息。
pub enum Event {
    /// 裝好一個了；本來就是最新的也算。
    Installed(Tool),
    /// 要裝的都裝好了。
    Finished,
    Stopped(Trouble),
    /// 取消，或是和這些程式無關的失敗。
    Failed(String),
}

/// 沒有做成、要問使用者怎麼辦的事。
pub enum Trouble {
    NotInstalled(Tool, String),
    /// 不是我們安裝的 yt-dlp 可能太舊；改用我們安裝的最新版也許就能下載。
    Outdated(String),
}

/// 沒有做成的時候，可以照樣再做一次的事。
enum Job {
    Install(Vec<Tool>),
    /// 下載 YouTube 的音樂；裡面是電腦上已經有、但要先換成我們安裝的最新版的程式。
    Download(Vec<Tool>),
}

/// 找到的程式，以及它的來歷。
#[derive(PartialEq)]
struct Program {
    path: PathBuf,
    /// 使用者自己指定的。
    chosen: bool,
    /// 由我們安裝的才有。
    installed: Option<Installed>,
}

#[derive(Default)]
pub(super) struct Setup {
    /// 依 Tool::ALL 的順序。
    programs: [Option<Program>; 3],
    /// 這次開啟設定之後確認過不必更新的。
    latest: [bool; 3],
    /// 缺少 FFmpeg，等使用者決定。
    asking: bool,
    trouble: Option<Trouble>,
    job: Option<Job>,
}

impl Setup {
    pub fn is_asking(&self) -> bool {
        self.asking || self.trouble.is_some()
    }

    fn program(&self, tool: Tool) -> Option<&Program> {
        self.programs[tool as usize].as_ref()
    }

    fn installed(&self, tool: Tool) -> Option<&Installed> {
        self.program(tool)?.installed.as_ref()
    }
}

/// 名稱串成一句話：「yt-dlp、Deno 和 FFmpeg」。
fn list(tools: &[Tool]) -> String {
    let labels: Vec<_> = tools.iter().map(|tool| tool.label()).collect();
    match &labels[..] {
        [first @ .., last] if !first.is_empty() => format!("{} 和 {last}", first.join("、")),
        labels => labels.concat(),
    }
}

/// 大約要下載多少。
fn megabytes(tools: &[Tool]) -> String {
    let bytes: u64 = tools.iter().map(|tool| tool.download_size()).sum();
    format!("約 {} MB", (bytes as f64 / f64::from(1 << 20)).round())
}

/// 主要的按鈕，一眼就看得到要按哪裡。
pub(super) fn primary<'a>(ui: &Ui, text: &str) -> Button<'a> {
    Button::new(RichText::new(text).strong()).fill(ui.visuals().selection.bg_fill)
}

/// 會下載什麼、從哪裡來、放在哪裡。在安裝的按鈕旁邊說清楚，按下去才算是同意。
fn terms(ui: &mut Ui, tools: &[Tool]) {
    sizes(ui, "只要安裝一次，下載", tools);
    promise(ui);
}

/// 要下載多少，以及每個程式的授權。
fn sizes(ui: &mut Ui, lead: &str, tools: &[Tool]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.weak(format!("{lead}{}：", megabytes(tools)));
        for (index, tool) in tools.iter().enumerate() {
            link(ui, tool.label(), tool.page());
            let end = if index + 1 < tools.len() { "、" } else { "。" };
            ui.weak(format!("（{} 授權）{end}", tool.license()));
        }
    });
}

fn promise(ui: &mut Ui) {
    ui.weak(
        "都從官方的 GitHub 發行頁下載，內容和公布的檢查碼相同才會安裝。\
         只放在 MirrorBeat 自己的資料夾，不需要系統管理員，也不會更動電腦上的其他程式。",
    );
}

// ---------------------------------------------------------------- 背景工作

/// 依序安裝。share 是全部裝好時，進度要走到哪裡。
fn install(
    outbox: &Outbox,
    toolbox: Option<&Toolbox>,
    tools: &[Tool],
    share: f32,
    cancel: &AtomicBool,
) -> Result<(), Event> {
    let total: u64 = tools.iter().map(|tool| tool.download_size()).sum();
    let mut before = 0;
    for &tool in tools {
        let stopped = |error: String| match error {
            error if error == CANCELLED => Event::Failed(error),
            error => Event::Stopped(Trouble::NotInstalled(tool, error)),
        };
        let toolbox = toolbox.ok_or_else(|| stopped("找不到這個使用者的資料夾，沒有地方可以安裝。".into()))?;
        let (label, size) = (tool.label(), tool.download_size());
        let progress = |done: u64| outbox.send(Message::Progress((before + done) as f32 / total as f32 * share));
        let report = |step| {
            outbox.send(Message::Stage(match step {
                Step::Waiting => format!("等另一個視窗裝好 {label}"),
                Step::Checking => format!("向官方網站確認 {label} 的版本"),
                Step::Downloading(done, whole) => {
                    // 留一成給解壓縮，才不會停在 100% 不動。
                    progress(done.min(size) / 10 * 9);
                    let whole = whole.map_or(String::new(), |whole| format!(" / {}", human(whole)));
                    format!("下載 {label}　{}{whole}", human(done))
                }
                Step::Unpacking => format!("內容正確，正在安裝 {label}"),
            }));
        };
        toolbox.install(tool, cancel, &report).map_err(stopped)?;
        progress(size);
        before += size;
        outbox.send(Message::Setup(Event::Installed(tool)));
    }
    Ok(())
}

/// 下載 YouTube 音樂要用的程式。
pub struct Supplies {
    toolbox: Option<Toolbox>,
    /// 依 Tool::ALL 的順序。
    paths: [Option<PathBuf>; 3],
    /// 下載之前要先安裝的。
    needed: Vec<Tool>,
}

impl Supplies {
    /// 安裝佔整個進度的多少，其餘是下載音樂。
    pub fn share(&self) -> f32 {
        if self.needed.is_empty() { 0.0 } else { 0.9 }
    }

    fn install(&mut self, outbox: &Outbox, tools: &[Tool], share: f32, cancel: &AtomicBool) -> Result<(), Event> {
        install(outbox, self.toolbox.as_ref(), tools, share, cancel)?;
        for &tool in tools {
            self.paths[tool as usize] = self.toolbox.as_ref().and_then(|toolbox| toolbox.program(tool));
        }
        Ok(())
    }

    fn programs(&self) -> Result<Programs, Event> {
        let find = |tool: Tool| {
            let missing = || Event::Stopped(Trouble::NotInstalled(tool, "裝好的程式不見了，可能是防毒軟體刪掉的。".into()));
            self.paths[tool as usize].clone().ok_or_else(missing)
        };
        Ok(Programs {
            yt_dlp: find(Tool::YtDlp)?,
            ffmpeg: find(Tool::Ffmpeg)?,
            deno: Some(find(Tool::Deno)?),
        })
    }

    /// 裝好缺少的程式再下載，回傳 FFmpeg 的位置與下載好的音樂。
    ///
    /// YouTube 常常改版，過一陣子舊的 yt-dlp 就不能用。是我們安裝的就先更新，真的有新版才再試一次。
    pub fn download(
        mut self,
        outbox: &Outbox,
        link: &str,
        folder: &Path,
        cancel: &AtomicBool,
        report: &dyn Fn(youtube::Step),
    ) -> Result<(PathBuf, Download), Event> {
        let share = self.share();
        let needed = std::mem::take(&mut self.needed);
        self.install(outbox, &needed, share, cancel)?;
        let programs = self.programs()?;
        let failure = match youtube::download(&programs, link, folder, cancel, report) {
            Ok(download) => return Ok((programs.ffmpeg, download)),
            Err(failure) if failure.outdated => failure.reason,
            Err(failure) => return Err(Event::Failed(failure.reason)),
        };
        let Some(toolbox) = self.toolbox.clone().filter(|toolbox| toolbox.owns(&programs.yt_dlp)) else {
            return Err(Event::Stopped(Trouble::Outdated(failure)));
        };
        let ours = |tool: &Tool| self.paths[*tool as usize].as_ref().is_some_and(|path| toolbox.owns(path));
        let tools: Vec<_> = [Tool::YtDlp, Tool::Deno].into_iter().filter(ours).collect();
        let versions = || [Tool::YtDlp, Tool::Deno].map(|tool| toolbox.installed(tool));
        let before = versions();
        outbox.send(Message::Log("沒有下載成功，看看 yt-dlp 有沒有新版".into()));
        match self.install(outbox, &tools, 0.5, cancel) {
            Err(Event::Stopped(Trouble::NotInstalled(_, error))) => {
                return Err(Event::Failed(format!("{failure}\n\n想更新 yt-dlp 再試一次，但是沒有成功：{error}")));
            }
            result => result?,
        }
        if versions() == before {
            return Err(Event::Failed(format!(
                "{failure}\n\n剛才確認過，yt-dlp 已經是最新版。YouTube 剛改版時要等幾天才會有新的 yt-dlp，請過幾天再試一次。"
            )));
        }
        outbox.send(Message::Log("yt-dlp 更新好了，再下載一次".into()));
        let programs = self.programs()?;
        match youtube::download(&programs, link, folder, cancel, report) {
            Ok(download) => Ok((programs.ffmpeg, download)),
            Err(failure) => Err(Event::Failed(failure.reason)),
        }
    }
}

// ---------------------------------------------------------------- 介面

impl App {
    /// 啟動時只找 FFmpeg，沒有就詢問。其他的要用的時候才找，不拖慢啟動。
    pub(super) fn start_setup(&mut self) {
        if let Some(toolbox) = &self.settings.toolbox {
            toolbox.clean();
        }
        self.status = match self.need_ffmpeg() {
            Some(path) => format!("FFmpeg：{}", path.display()),
            None => "還沒有 FFmpeg，安裝之後才能使用音樂和輸出影片".into(),
        };
    }

    fn chosen_tool(&self, tool: Tool) -> Option<&PathBuf> {
        match tool {
            Tool::Ffmpeg => self.settings.ffmpeg.as_ref(),
            Tool::YtDlp => self.settings.yt_dlp.as_ref(),
            Tool::Deno => None, // 只是 yt-dlp 的幫手，不必另外指定。
        }
    }

    /// 改用自己指定的檔案；None 是交給程式自動決定。
    fn choose_tool(&mut self, tool: Tool, path: Option<PathBuf>) {
        if self.chosen_tool(tool) != path.as_ref() {
            match tool {
                Tool::Ffmpeg => self.settings.ffmpeg = path,
                Tool::YtDlp => self.settings.yt_dlp = path,
                Tool::Deno => {}
            }
            self.save_settings();
        }
        self.find_tool(tool);
    }

    /// 決定要用哪一個：自己指定的、我們安裝的、電腦上原有的。
    fn find_tool(&mut self, tool: Tool) {
        let chosen = self.chosen_tool(tool).filter(|path| path.is_absolute() && path.is_file()).cloned();
        let is_chosen = chosen.is_some();
        let toolbox = self.settings.toolbox.as_ref();
        let path = chosen
            .or_else(|| toolbox?.program(tool))
            .or_else(|| (self.settings.search)(tool));
        let program = path.map(|path| Program {
            installed: toolbox.filter(|toolbox| toolbox.owns(&path)).and_then(|toolbox| toolbox.installed(tool)),
            chosen: is_chosen,
            path,
        });
        let changed = self.setup.programs[tool as usize] != program;
        self.setup.programs[tool as usize] = program;
        if tool == Tool::Ffmpeg && changed {
            self.ffmpeg = self.setup.program(tool).map(|program| program.path.clone());
            self.setup.asking &= self.ffmpeg.is_none();
            // 等著它的事不必重新開啟程式就能接著做：解碼目前的音樂，檢查顯示卡編碼器。
            self.studio.clear();
            self.encoders = None;
            if self.show_settings {
                self.probe_encoders();
            } else {
                self.find_encoders();
            }
        }
    }

    /// 重新找一遍，剛裝好的不必重新開啟程式。
    pub(super) fn find_tools(&mut self) {
        self.setup.latest = [false; 3];
        for tool in Tool::ALL {
            self.find_tool(tool);
        }
    }

    /// 要用 FFmpeg 的動作都從這裡拿；沒有就詢問要不要安裝。
    pub(super) fn need_ffmpeg(&mut self) -> Option<PathBuf> {
        if !self.ffmpeg.as_ref().is_some_and(|path| path.is_file()) {
            self.find_tool(Tool::Ffmpeg);
            self.setup.asking = self.ffmpeg.is_none();
        }
        self.ffmpeg.clone()
    }

    /// 有 FFmpeg 了，接著匯入剛才在等它的影片與音樂。
    fn go_on(&mut self) {
        if self.ffmpeg.is_some() {
            let storing = std::mem::take(&mut self.shelf.storing);
            if !storing.is_empty() {
                return self.add_music(storing);
            }
            if self.fetch_waiting() {
                return;
            }
            let files = std::mem::take(&mut self.shelf.dropped);
            if files.is_empty() {
                self.import_waiting();
            } else {
                self.open_files(files);
            }
        }
    }

    pub(super) fn install_tools(&mut self, tools: Vec<Tool>) {
        self.setup.job = Some(Job::Install(tools.clone()));
        let cancel = self.start("安裝影音元件");
        if let Some(busy) = &mut self.busy {
            busy.about = list(&tools);
        }
        let toolbox = self.settings.toolbox.clone();
        tasks::spawn(self.outbox.clone(), move |outbox| {
            let result = install(outbox, toolbox.as_ref(), &tools, 1.0, &cancel);
            Ok(Message::Setup(result.map_or_else(|event| event, |()| Event::Finished)))
        });
    }

    /// 交給下載 YouTube 音樂的背景工作：現有的程式，以及要先安裝的。
    /// renew 是現有的太舊，使用者同意改用我們安裝的。
    pub(super) fn supplies(&mut self, renew: Vec<Tool>) -> Supplies {
        let needed = |tool: &Tool| self.setup.program(*tool).is_none() || renew.contains(tool);
        let supplies = Supplies {
            toolbox: self.settings.toolbox.clone(),
            paths: Tool::ALL.map(|tool| self.setup.program(tool).map(|program| program.path.clone())),
            needed: FOR_YOUTUBE.into_iter().filter(needed).collect(),
        };
        self.setup.job = Some(Job::Download(renew));
        supplies
    }

    /// 再做一次沒有做成的事。使用者可能剛把缺少的程式放好，先重新找一遍，找到的就不必再下載。
    fn try_again(&mut self) {
        let outdated = matches!(self.setup.trouble.take(), Some(Trouble::Outdated(_)));
        let missing = Tool::ALL.map(|tool| self.setup.program(tool).is_none());
        self.find_tools();
        let found = Tool::ALL.map(|tool| self.setup.program(tool).is_some());
        let placed = |tool: &Tool| missing[*tool as usize] && found[*tool as usize];
        match self.setup.job.take() {
            Some(Job::Install(mut tools)) => {
                tools.retain(|tool| !placed(tool));
                if tools.is_empty() {
                    self.say("找到剛才放好的程式了，不必再下載");
                    self.go_on();
                } else {
                    self.install_tools(tools);
                }
            }
            Some(Job::Download(mut renew)) => {
                if outdated {
                    renew = vec![Tool::YtDlp, Tool::Deno];
                }
                renew.retain(|tool| !placed(tool));
                self.download(renew);
            }
            None => {}
        }
    }

    pub(super) fn setup_event(&mut self, event: Event) {
        match event {
            Event::Installed(tool) => {
                let before = self.setup.installed(tool).cloned();
                self.choose_tool(tool, None); // 剛裝好的就是要用的，之前自己指定的位置不再使用。
                self.setup.latest[tool as usize] = true;
                if let Some(now) = self.setup.installed(tool).cloned() {
                    let done = if before.as_ref() == Some(&now) { "不需要更新：" } else { "已安裝 " };
                    self.say(format!("{done}{} {}", tool.label(), now.version));
                }
            }
            Event::Finished => {
                self.busy = None;
                self.go_on();
            }
            Event::Stopped(trouble) => {
                self.busy = None;
                self.say(match &trouble {
                    Trouble::NotInstalled(tool, reason) => format!("沒有裝好 {}：{reason}", tool.label()),
                    Trouble::Outdated(reason) => format!("沒有下載成功：{reason}"),
                });
                self.setup.trouble = Some(trouble);
            }
            Event::Failed(error) => self.outbox.send(Message::Failed(error)),
        }
    }

    // ------------------------------------------------------------ 詢問

    /// 一次只問一件事，正在忙或有別的視窗就先等著。
    pub(super) fn setup_dialogs(&mut self, frame: &eframe::Frame) {
        let others = self.notice.is_some() || self.storage.asking.is_some() || self.recovery.is_asking();
        if self.busy.is_some() || others {
            return;
        }
        if self.setup.trouble.is_some() {
            self.trouble_dialog(frame);
        } else if self.setup.asking && !self.show_settings {
            self.ffmpeg_dialog(frame);
        }
    }

    fn ffmpeg_dialog(&mut self, frame: &eframe::Frame) {
        let (mut start, mut pick, mut later) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("setup")).show(&self.context.clone(), |ui| {
            ui.set_width(460.0);
            ui.heading("先安裝 FFmpeg 就可以開始");
            ui.label("讀取音樂、找出拍點和輸出影片都要靠 FFmpeg，它是免費的開放原始碼程式。");
            ui.add_space(6.0);
            terms(ui, &[Tool::Ffmpeg]);
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                start = ui.add(primary(ui, "一鍵安裝")).clicked();
                pick = ui.button("我已經有了，指定位置…").clicked();
                later = ui.button("稍後").clicked();
            });
        });
        later |= modal.should_close();
        if start {
            self.install_tools(vec![Tool::Ffmpeg]);
        } else if pick {
            self.pick_tool(Tool::Ffmpeg, frame);
        } else if later {
            self.give_up();
            self.say("要用到 FFmpeg 的時候會再詢問，也可以到「設定」安裝");
        }
    }

    fn give_up(&mut self) {
        self.setup.trouble = None;
        self.setup.asking = false;
        self.youtube.waiting = None;
        self.shelf.waiting.clear();
        self.shelf.storing.clear();
        self.shelf.dropped.clear();
    }

    /// 現在用的是使用者自己指定的那一個。
    fn is_chosen(&self, tool: Tool) -> bool {
        self.setup.program(tool).is_some_and(|program| program.chosen)
    }

    fn trouble_dialog(&mut self, frame: &eframe::Frame) {
        let Some(trouble) = &self.setup.trouble else {
            return;
        };
        let whose = if self.is_chosen(Tool::YtDlp) { "你自己指定的" } else { "這台電腦上原有的" };
        let (mut again, mut pick, mut close) = (false, None, false);
        let modal = egui::Modal::new(egui::Id::unique("setup_trouble")).show(&self.context.clone(), |ui| {
            ui.set_width(460.0);
            let (heading, reason) = match trouble {
                Trouble::NotInstalled(tool, reason) => (format!("沒有裝好 {}", tool.label()), reason),
                Trouble::Outdated(reason) => ("改用最新的 yt-dlp 再試一次？".into(), reason),
            };
            ui.heading(heading);
            ScrollArea::vertical().max_height(200.0).show(ui, |ui| ui.label(reason));
            ui.add_space(6.0);
            match trouble {
                Trouble::NotInstalled(tool, _) => {
                    let rest = match tool {
                        Tool::Ffmpeg => "下載壓縮檔，全部解開後按「指定位置…」，選裡面的 ffmpeg.exe。",
                        Tool::YtDlp => "下載 yt-dlp.exe，再按「指定位置…」選它。",
                        Tool::Deno => "下載壓縮檔，把裡面的 deno.exe 放在 MirrorBeat.exe 旁邊，然後再試一次。",
                    };
                    sentence(ui, "也可以自己安裝：從", ("官方的發行頁", tool.page()), rest);
                }
                Trouble::Outdated(_) => {
                    ui.label(format!("現在用的是{whose} yt-dlp。可以另外安裝一份最新的並改用它，原本的檔案不會更動。"));
                    ui.add_space(6.0);
                    terms(ui, &[Tool::YtDlp, Tool::Deno]);
                }
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, tool) = match trouble {
                    Trouble::NotInstalled(tool, _) => ("再試一次", Some(*tool)),
                    Trouble::Outdated(_) => ("安裝最新版並再試一次", None),
                };
                again = ui.add(primary(ui, label)).clicked();
                if let Some(tool) = tool.filter(|tool| *tool != Tool::Deno) {
                    pick = ui.button("指定位置…").clicked().then_some(tool);
                }
                close = ui.button("關閉").clicked();
            });
        });
        close |= modal.should_close();
        if again {
            self.try_again();
        } else if let Some(tool) = pick {
            self.pick_tool(tool, frame);
        } else if close {
            self.give_up();
        }
    }

    fn pick_tool(&mut self, tool: Tool, frame: &eframe::Frame) {
        let file = super::file_dialog(frame)
            .set_title(format!("指定 {} 的位置", tool.label()))
            .add_filter(tool.name(), &["exe"])
            .pick_file();
        if let Some(file) = file {
            self.use_tool(tool, file);
        }
    }

    /// 選到旁邊的 ffplay.exe 或安裝程式很常見。先看名稱，才不會之後每個動作都失敗。
    pub fn use_tool(&mut self, tool: Tool, file: PathBuf) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if !name.to_lowercase().starts_with(tool.name()) {
            let text = format!("要選的是 {}.exe，剛才選的是 {name}。", tool.name());
            return self.warn("選到別的檔案了", text);
        }
        self.say(format!("{}：{}", tool.label(), file.display()));
        self.choose_tool(tool, Some(file));
        let stopped = self.setup.trouble.take().is_some();
        match self.setup.job.take() {
            // 下載停在缺少這個程式，現在有了就接著下載。
            Some(Job::Download(mut renew)) if stopped => {
                renew.retain(|other| *other != tool);
                self.download(renew);
            }
            _ => self.go_on(),
        }
    }

    // ------------------------------------------------------------ 其他視窗裡的部分

    /// 匯入 YouTube 音樂還缺少的程式。已經下載過的只需要 FFmpeg。
    fn missing_for_youtube(&self, downloaded: bool) -> Vec<Tool> {
        let needed = |tool: &Tool| self.setup.program(*tool).is_none() && (*tool == Tool::Ffmpeg || !downloaded);
        FOR_YOUTUBE.into_iter().filter(needed).collect()
    }

    pub(super) fn needs_setup(&self, downloaded: bool) -> bool {
        !self.missing_for_youtube(downloaded).is_empty()
    }

    /// 匯入 YouTube 音樂的視窗：缺少什麼就先說明。button 是按下去才安裝的按鈕。回傳要不要先安裝。
    pub(super) fn youtube_terms(&self, ui: &mut Ui, downloaded: bool, button: &str) -> bool {
        let missing = self.missing_for_youtube(downloaded);
        if missing.is_empty() {
            if !downloaded && self.setup.installed(Tool::YtDlp).is_some() {
                ui.weak("yt-dlp 太舊而不能下載時，會先從官方網站更新再試一次。");
            }
            return false;
        }
        ui.label(format!("要先安裝下面的免費程式，按「{button}」會一次完成。"));
        terms(ui, &missing);
        true
    }

    /// 設定視窗裡的一段。
    pub(super) fn setup_section(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        section(ui, "影音元件", |ui| {
            self.setup_group(ui, frame, "讀取音樂、輸出影片", &[Tool::Ffmpeg]);
            ui.add_space(6.0);
            self.setup_group(ui, frame, "從 YouTube 匯入音樂", &[Tool::YtDlp, Tool::Deno]);
            ui.add_space(6.0);
            promise(ui);
        });
    }

    /// 安裝的按鈕現在該寫什麼、會裝哪幾個。自己指定的不會被換掉，全部都是自己指定的就沒有東西可裝。
    fn offer(&self, tools: &[Tool]) -> (&'static str, Vec<Tool>) {
        let missing: Vec<_> = tools.iter().copied().filter(|&tool| self.setup.program(tool).is_none()).collect();
        if !missing.is_empty() {
            return ("一鍵安裝", missing);
        }
        let others: Vec<_> = tools.iter().copied().filter(|&tool| !self.is_chosen(tool)).collect();
        let ours = !others.is_empty() && others.iter().all(|&tool| self.setup.installed(tool).is_some());
        (if ours { UPDATE } else { ANOTHER }, others)
    }

    /// 每個程式固定一行，按鈕固定一列，狀態改變時其他東西才不會移動。
    fn setup_group(&mut self, ui: &mut Ui, frame: &eframe::Frame, purpose: &str, tools: &[Tool]) {
        ui.weak(purpose);
        for &tool in tools {
            // 指定的檔案不見了就由程式決定，但要說出來。
            let lost = self.chosen_tool(tool).filter(|_| !self.is_chosen(tool));
            let label = format!("{}{}", tool.label(), if lost.is_some() { "（自己指定的檔案不見了）" } else { "" });
            let mut color = ui.visuals().text_color();
            let (text, hint) = match self.setup.program(tool) {
                Some(Program { path, chosen: true, .. }) => {
                    (format!("✓ {label}　自己指定的：{}", path.display()), path.display().to_string())
                }
                Some(Program { path, installed: Some(Installed { version, size, .. }), .. }) => {
                    let latest = if self.setup.latest[tool as usize] { "，不需要更新" } else { "" };
                    let text = format!("✓ {label} {version}　{}　由 MirrorBeat 安裝{latest}", human(*size));
                    (text, path.display().to_string())
                }
                Some(Program { path, .. }) => {
                    (format!("✓ {label}　電腦上原有的：{}", path.display()), path.display().to_string())
                }
                None => {
                    // 沒有 FFmpeg 幾乎什麼都不能做；其他的不從 YouTube 匯入就用不到。
                    let needed = tool == Tool::Ffmpeg;
                    color = if needed { ui.visuals().warn_fg_color } else { ui.visuals().weak_text_color() };
                    let text = format!("✗ {label}　還沒有安裝，下載{}", megabytes(&[tool]));
                    (text, format!("{} 授權，來自 {}", tool.license(), tool.page()))
                }
            };
            let hint = lost.map_or(hint.clone(), |lost| format!("{hint}\n原本指定的：{}", lost.display()));
            ui.add(egui::Label::new(RichText::new(text).color(color)).truncate()).on_hover_text(hint);
        }
        sizes(ui, "由 MirrorBeat 安裝時下載", tools);
        let first = tools[0];
        let (text, wanted) = self.offer(tools);
        let names = list(if wanted.is_empty() { tools } else { &wanted });
        ui.horizontal(|ui| {
            // 正在用它檢查顯示卡編碼器時不能換掉，等一下就好。
            let ready = !(self.probing && first == Tool::Ffmpeg);
            // 名稱相同的按鈕，用報讀軟體時也要分得出來。
            let button = |ui: &mut Ui, enabled: bool, text: &str, name: String, hint: String| {
                let enabled = ready && enabled;
                let button = ui.add_enabled(enabled, Button::new(text).min_size(vec2(76.0, 0.0)));
                button.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
                button.on_hover_text(&hint).on_disabled_hover_text(hint).clicked()
            };
            let label = first.label();
            let size = megabytes(&wanted);
            let hint = match text {
                _ if wanted.is_empty() => format!("現在用的是自己指定的 {names}。要換成 MirrorBeat 安裝的，先按「改回自動」"),
                UPDATE => "到官方的發行頁確認，有新版才會下載".into(),
                ANOTHER => format!("從官方的發行頁下載{size}，之後改用這一份。\n電腦上原有的版本不會更動"),
                _ => format!("從官方的發行頁下載{size}，放在 MirrorBeat 自己的資料夾"),
            };
            let install = button(ui, !wanted.is_empty(), text, format!("{text} {names}"), hint);
            // 一組有兩個程式時，要看得出來只指定其中一個。
            let shown = if tools.len() > 1 { format!("指定 {label} 位置…") } else { "指定位置…".into() };
            let mut hint = format!("已經有 {}.exe 時，可以改用自己的", first.name());
            if tools.contains(&Tool::Deno) {
                hint += "。\nDeno 不必指定，把 deno.exe 放在 MirrorBeat.exe 旁邊就會找到";
            }
            let pick = button(ui, true, &shown, format!("指定 {label} 的位置…"), hint);
            let hint = "不用自己指定的檔案，由程式決定要用哪一個".into();
            let automatic = self.is_chosen(first) && button(ui, true, "改回自動", format!("{label} 改回自動"), hint);
            if install {
                self.install_tools(wanted);
            } else if pick {
                self.pick_tool(first, frame);
            } else if automatic {
                self.choose_tool(first, None);
            }
        });
    }
}

#[cfg(test)]
impl App {
    /// 目前用的是哪一個。
    pub fn tool(&self, tool: Tool) -> Option<&Path> {
        self.setup.program(tool).map(|program| &*program.path)
    }

    pub fn skip_setup(&mut self) {
        self.setup.asking = false;
    }

    pub fn has_checked_encoders(&self) -> bool {
        self.encoders.is_some()
    }
}
