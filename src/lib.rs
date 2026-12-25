pub mod alignment;
#[cfg(feature = "desktop")]
pub mod audio;
#[cfg(feature = "desktop")]
pub mod detect;
#[cfg(feature = "desktop")]
pub mod encode;
#[cfg(feature = "desktop")]
pub mod encoders;
#[cfg(feature = "desktop")]
pub mod export;
#[cfg(feature = "ffi")]
pub mod ffi;
#[cfg(feature = "desktop")]
pub mod ffmpeg;
#[cfg(feature = "desktop")]
pub mod files;
pub mod fx;
#[cfg(feature = "desktop")]
pub mod housekeeping;
#[cfg(feature = "desktop")]
pub mod job;
#[cfg(feature = "desktop")]
pub mod library;
#[cfg(feature = "desktop")]
pub mod lock;
#[cfg(feature = "desktop")]
pub mod mix;
pub mod onset;
#[cfg(feature = "desktop")]
pub mod overlay;
#[cfg(feature = "desktop")]
pub mod peaks;
#[cfg(feature = "desktop")]
pub mod photo;
pub mod planner;
#[cfg(feature = "desktop")]
pub mod project;
mod resample;
#[cfg(feature = "desktop")]
pub mod score;
pub mod tempo;
#[cfg(feature = "desktop")]
pub mod text;
pub mod timeline;
#[cfg(feature = "desktop")]
pub mod tools;
#[cfg(feature = "desktop")]
pub mod video;
#[cfg(feature = "desktop")]
mod vision;
#[cfg(feature = "desktop")]
pub mod youtube;

/// 使用者中途取消時的錯誤內容。
pub const CANCELLED: &str = "已取消";
