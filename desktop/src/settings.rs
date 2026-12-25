//! 這台電腦的偏好設定。和作品無關，所以不存進專案檔。

use mirrorbeat::{
    files, housekeeping,
    tools::{self, Tool, Toolbox},
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

pub struct Settings {
    /// 這個使用者的資料夾，放設定、音樂素材庫與自動備份。None 是找不到，就只留在記憶體。
    pub folder: Option<PathBuf>,
    /// 系統的暫存資料夾，工作用的檔案放在裡面。
    pub temporary: PathBuf,
    /// 一鍵安裝的程式放在這裡。None 是找不到使用者的資料夾，沒有地方可以安裝。
    pub toolbox: Option<Toolbox>,
    /// 電腦上原有的程式怎麼找。測試會換掉它，結果才不會跟著每台電腦裝了什麼而變。
    pub search: Box<dyn Fn(Tool) -> Option<PathBuf>>,
    /// 使用者自己指定的 FFmpeg 與 yt-dlp；None 是由程式決定。
    pub ffmpeg: Option<PathBuf>,
    pub yt_dlp: Option<PathBuf>,
    pub name_template: String,
    pub fast: bool,
    pub gpu: bool,
    /// 存檔時把照片與音樂一起複製到專案旁邊。
    pub bundle: bool,
    /// 照片清單的檢視方式，是 app::photos::VIEWS 裡的代號。
    pub photo_view: String,
    /// 左側的素材庫面板有沒有展開。
    pub library_open: bool,
    pub library_width: f32,
    /// 右側的屬性面板。
    pub inspector_open: bool,
    pub inspector_width: f32,
    /// 下面時間軸的高度。
    pub timeline_height: f32,
    /// 成品旁邊要不要一起顯示原圖。
    pub source_open: bool,
}

pub const DEFAULT_NAME: &str = "yyyy_MM_dd_HH_mm";

const FILE: &str = "settings.json";

impl Settings {
    pub fn load() -> Self {
        Self::from_folder(files::user_folder())
    }

    fn from_folder(folder: Option<PathBuf>) -> Self {
        let stored: Value = folder
            .as_ref()
            .and_then(|folder| fs::read(folder.join(FILE)).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let text = |key: &str| stored[key].as_str().filter(|text| !text.is_empty());
        let flag = |key: &str, standard| stored[key].as_bool().unwrap_or(standard);
        let length = |key: &str, standard: f64| stored[key].as_f64().unwrap_or(standard).clamp(0.0, 10_000.0) as f32;
        Self {
            ffmpeg: text("ffmpeg").map(PathBuf::from),
            yt_dlp: text("yt_dlp").map(PathBuf::from),
            name_template: text("name_template").unwrap_or(DEFAULT_NAME).into(),
            fast: flag("fast_output", false),
            gpu: flag("gpu_output", false),
            bundle: flag("bundle_assets", true),
            photo_view: text("library_view").unwrap_or("list").into(),
            library_open: flag("library_open", true),
            library_width: length("library_w", 300.0),
            inspector_open: flag("inspector_open", true),
            inspector_width: length("inspector_w", 330.0),
            timeline_height: length("timeline_h", 330.0),
            source_open: flag("source_open", true),
            temporary: housekeeping::temporary(),
            toolbox: folder.as_ref().map(|folder| Toolbox::new(folder.join("tools"))),
            search: Box::new(tools::search),
            folder,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        let data = json!({
            "ffmpeg": self.ffmpeg.as_ref().map(|path| path.to_string_lossy()),
            "yt_dlp": self.yt_dlp.as_ref().map(|path| path.to_string_lossy()),
            "name_template": self.name_template,
            "fast_output": self.fast,
            "gpu_output": self.gpu,
            "bundle_assets": self.bundle,
            "library_view": self.photo_view,
            "library_open": self.library_open,
            "library_w": self.library_width,
            "inspector_open": self.inspector_open,
            "inspector_w": self.inspector_width,
            "timeline_h": self.timeline_height,
            "source_open": self.source_open,
        });
        fs::create_dir_all(folder)
            .and_then(|()| files::replace(&folder.join(FILE), format!("{data:#}").as_bytes()))
            .map_err(|error| format!("無法儲存設定：{error}"))
    }

    /// 依設定的格式產生輸出檔名（不含副檔名）。
    pub fn output_name(&self) -> String {
        let now = chrono::Local::now().naive_local();
        let template = if self.name_template.trim().is_empty() { DEFAULT_NAME } else { &self.name_template };
        let name: String = mirrorbeat::overlay::format_time(template, now)
            .chars()
            .map(|letter| if letter.is_control() || r#"<>:"/\|?*"#.contains(letter) { '_' } else { letter })
            .collect();
        let name = name.trim().trim_end_matches('.');
        if name.is_empty() {
            "MirrorBeat".into()
        } else {
            name.into()
        }
    }
}

#[cfg(test)]
impl Settings {
    /// 測試用：不碰使用者的設定、素材庫、備份與暫存，也不會連上下載網站。
    pub fn in_folder(folder: &std::path::Path) -> Self {
        let user = folder.join("使用者資料");
        let nowhere = || tools::Source { archive: String::new(), checksum: tools::Checksum::Fixed(String::new()) };
        let toolbox = Toolbox::with_sources(user.join("tools"), [nowhere(), nowhere(), nowhere()]);
        Self {
            temporary: folder.join("暫存"),
            toolbox: Some(toolbox),
            ..Self::from_folder(Some(user))
        }
    }
}
