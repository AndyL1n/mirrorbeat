pub mod alignment;
pub mod audio;
pub mod detect;
pub mod encode;
pub mod encoders;
pub mod export;
pub mod ffmpeg;
pub mod files;
pub mod fx;
pub mod housekeeping;
pub mod job;
pub mod library;
pub mod lock;
pub mod mix;
pub mod onset;
pub mod overlay;
pub mod peaks;
pub mod photo;
pub mod planner;
pub mod project;
mod resample;
pub mod tempo;
pub mod text;
pub mod timeline;
mod vision;
pub mod youtube;

/// 使用者中途取消時的錯誤內容。
pub const CANCELLED: &str = "已取消";
