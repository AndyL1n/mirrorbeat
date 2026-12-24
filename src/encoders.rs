//! 影片編碼器：軟體 x264 與各家顯示卡。
//!
//! 不從顯示卡型號或驅動版本去猜，而是在使用者的電腦上實際試編一小段，編得出來才算可用。

use crate::ffmpeg;
use std::{path::Path, sync::atomic::AtomicBool, sync::atomic::Ordering, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    X264,
    Nvenc,
    Amf,
    QuickSync,
    VideoToolbox,
    Vulkan,
}

/// 依畫質與速度排序，由前往後取第一個能用的。
pub const HARDWARE: &[Encoder] = if cfg!(target_os = "macos") {
    &[Encoder::VideoToolbox]
} else {
    &[Encoder::Nvenc, Encoder::Amf, Encoder::QuickSync, Encoder::Vulkan]
};

impl Encoder {
    pub fn label(self) -> &'static str {
        match self {
            Self::X264 => "處理器（x264）",
            Self::Nvenc => "NVIDIA NVENC",
            Self::Amf => "AMD AMF",
            Self::QuickSync => "Intel Quick Sync",
            Self::VideoToolbox => "Apple VideoToolbox",
            Self::Vulkan => "顯示卡（Vulkan）",
        }
    }

    /// 命令列用的名稱。
    pub fn name(self) -> &'static str {
        match self {
            Self::X264 => "x264",
            Self::Nvenc => "nvenc",
            Self::Amf => "amf",
            Self::QuickSync => "qsv",
            Self::VideoToolbox => "videotoolbox",
            Self::Vulkan => "vulkan",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::X264, Self::Nvenc, Self::Amf, Self::QuickSync, Self::VideoToolbox, Self::Vulkan]
            .into_iter()
            .find(|encoder| encoder.name() == name)
    }

    pub fn is_hardware(self) -> bool {
        self != Self::X264
    }

    /// 固定量化的編碼器不會像 x264 那樣在動態畫面自動多壓一點。
    pub fn has_constant_quantizer(self) -> bool {
        matches!(self, Self::Amf | Self::Vulkan)
    }

    /// 放在輸入檔之前的參數，用來建立硬體裝置。
    pub fn device(self) -> &'static [&'static str] {
        match self {
            Self::Vulkan => &["-init_hw_device", "vulkan=gpu", "-filter_hw_device", "gpu"],
            _ => &[],
        }
    }

    /// 畫格是 sRGB。明確用 BT.709 轉成 YUV 並標記，播放器才不會猜錯顏色。
    pub fn filter(self) -> String {
        let (pixels, upload) = match self {
            Self::X264 | Self::Nvenc => ("yuv420p", ""),
            Self::Vulkan => ("nv12", ",hwupload"),
            _ => ("nv12", ""),
        };
        format!(
            "scale=out_color_matrix=bt709:out_range=tv:flags=bicubic+accurate_rnd+full_chroma_int,\
             format={pixels},setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709{upload}"
        )
    }

    /// 以 x264 的 CRF 為準，換算成各編碼器自己的品質參數。
    pub fn arguments(self, crf: u32, fps: u32, fast: bool) -> Vec<String> {
        let clamp = |value: i64, high: i64| value.clamp(1, high).to_string();
        let quality = clamp(i64::from(crf), 51);
        let gop = (fps * 2).to_string();
        let crf_text = crf.to_string();
        let vulkan = clamp(i64::from(crf) - 3, 51);
        let toolbox = clamp(100 - 2 * i64::from(crf), 100);
        let pick = |quick, normal| if fast { quick } else { normal };
        let arguments: &[&str] = match self {
            Self::X264 => &[
                "-c:v", "libx264", "-preset", pick("veryfast", "medium"), "-crf", &crf_text, "-pix_fmt", "yuv420p",
            ],
            Self::Nvenc => &[
                "-c:v", "h264_nvenc", "-preset", pick("p2", "p5"), "-tune", "hq", "-rc", "vbr", "-cq", &quality,
                "-b:v", "0", "-g", &gop, "-pix_fmt", "yuv420p",
            ],
            Self::Amf => &[
                "-c:v", "h264_amf", "-quality", pick("speed", "quality"), "-rc", "cqp", "-qp_i", &quality, "-qp_p",
                &quality, "-g", &gop,
            ],
            Self::QuickSync => &[
                "-c:v", "h264_qsv", "-preset", pick("veryfast", "medium"), "-global_quality", &quality, "-g", &gop,
            ],
            Self::VideoToolbox => &["-c:v", "h264_videotoolbox", "-q:v", &toolbox, "-g", &gop],
            Self::Vulkan => &["-c:v", "h264_vulkan", "-qp", &vulkan, "-g", &gop, "-bf", "0"],
        };
        arguments.iter().map(|argument| (*argument).to_owned()).collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// 選中的顯示卡編碼器；沒有可用的就是 None。
    pub encoder: Option<Encoder>,
    pub errors: Vec<(Encoder, String)>,
}

impl Report {
    /// NVENC 因驅動太舊而不能用時，回傳需要的最低版本。
    pub fn driver_needed(&self) -> Option<&str> {
        const MARK: &str = "minimum required nvidia driver for nvenc is ";
        let (_, message) = self.errors.iter().find(|(encoder, _)| *encoder == Encoder::Nvenc)?;
        let start = message.to_ascii_lowercase().find(MARK)? + MARK.len();
        let version = message[start..].trim_start_matches('(');
        let end = version
            .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
            .unwrap_or(version.len());
        let version = version[..end].trim_end_matches('.');
        (!version.is_empty()).then_some(version)
    }
}

/// 實際編 10 格看看。
pub fn try_encoder(program: &Path, encoder: Encoder, cancel: &AtomicBool) -> Result<(), String> {
    let mut command = ffmpeg::command(program);
    command
        .args(["-hide_banner", "-loglevel", "error"])
        .args(encoder.device())
        .args(["-f", "lavfi", "-i", "testsrc2=s=720x1280:r=30:d=0.34", "-vf", &encoder.filter()])
        .args(encoder.arguments(20, 30, false))
        .args(["-f", "null", "-"]);
    ffmpeg::capture(&mut command, cancel, Some(Duration::from_secs(30))).map(|_| ())
}

pub fn detect(program: &Path, cancel: &AtomicBool) -> Report {
    let mut report = Report::default();
    for &encoder in HARDWARE {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match try_encoder(program, encoder, cancel) {
            Ok(()) => {
                report.encoder = Some(encoder);
                break;
            }
            Err(message) => report.errors.push((encoder, message)),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_driver_version_from_the_message() {
        let mut report = Report::default();
        assert_eq!(report.driver_needed(), None);
        report.errors.push((
            Encoder::Nvenc,
            "x\nThe minimum required Nvidia driver for nvenc is 610.00 or newer".into(),
        ));
        assert_eq!(report.driver_needed(), Some("610.00"));
        assert!(Encoder::X264.arguments(18, 30, true).contains(&"veryfast".to_owned()));
        assert!(Encoder::Amf.arguments(0, 30, false).contains(&"1".to_owned()));
    }
}
