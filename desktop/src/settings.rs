//! 這台電腦的偏好設定。和作品無關，所以不存進專案檔。

use serde_json::{json, Value};
use std::{env, fs, path::PathBuf};

pub struct Settings {
    /// 存放的位置；None 就只留在記憶體。
    file: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub name_template: String,
    pub fast: bool,
    pub gpu: bool,
}

const DEFAULT_NAME: &str = "yyyy_MM_dd_HH_mm";

fn file() -> Option<PathBuf> {
    let root = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    root.is_absolute().then(|| root.join("MirrorBeat").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        Self::from_file(file())
    }

    fn from_file(file: Option<PathBuf>) -> Self {
        let stored: Value = file
            .as_ref()
            .and_then(|file| fs::read(file).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let text = |key: &str| stored[key].as_str().filter(|text| !text.is_empty());
        let flag = |key: &str| stored[key].as_bool().unwrap_or(false);
        Self {
            ffmpeg: text("ffmpeg").map(PathBuf::from),
            name_template: text("name_template").unwrap_or(DEFAULT_NAME).into(),
            fast: flag("fast_output"),
            gpu: flag("gpu_output"),
            file,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let data = json!({
            "ffmpeg": self.ffmpeg.as_ref().map(|path| path.to_string_lossy()),
            "name_template": self.name_template,
            "fast_output": self.fast,
            "gpu_output": self.gpu,
        });
        let write = || {
            fs::create_dir_all(file.parent().unwrap_or(file))?;
            // 先寫到旁邊再換名，寫到一半中斷也不會弄壞原本的設定。
            let partial = file.with_extension("json.tmp");
            fs::write(&partial, format!("{data:#}"))?;
            fs::rename(partial, file)
        };
        write().map_err(|error: std::io::Error| format!("無法儲存設定：{error}"))
    }

    /// 依設定的格式產生輸出檔名（不含副檔名）。
    pub fn output_name(&self) -> String {
        let now = chrono::Local::now().naive_local();
        let name: String = mirrorbeat::overlay::format_time(&self.name_template, now)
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
    /// 測試用：不讀寫使用者的設定。
    pub fn in_memory() -> Self {
        Self::from_file(None)
    }
}
