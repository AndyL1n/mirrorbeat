"""
影片編碼器：軟體 x264 與各家顯示卡。

不從顯卡型號或驅動版本去猜能不能用，而是在使用者的電腦上實際試編一小段；
編得出來才算數，所以換電腦、換顯卡、換 ffmpeg 版本都不用改程式。
"""
import re
import subprocess
import sys
from dataclasses import dataclass, field
from typing import Callable


@dataclass(frozen=True)
class Encoder:
    name: str
    label: str
    args: Callable              # (crf, fps, fast) -> ffmpeg 參數
    pre: tuple = ()             # 放在輸入檔之前的全域參數（建立硬體裝置）
    pix: str = "yuv420p"
    upload: bool = False        # 畫格要先上傳到顯卡
    gpu: bool = True
    const_qp: bool = False      # 固定量化：不會像 x264 那樣在動態畫面自動多壓一點

    def filters(self):
        """畫格是 sRGB。明確用 BT.709 轉 YUV 並標記，播放器才不會猜錯顏色。"""
        vf = ("scale=out_color_matrix=bt709:out_range=tv:"
              f"flags=bicubic+accurate_rnd+full_chroma_int,format={self.pix},"
              "setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709")
        return vf + (",hwupload" if self.upload else "")


def _x264(crf, fps, fast):
    return ["-c:v", "libx264", "-preset", "veryfast" if fast else "medium",
            "-crf", str(crf), "-pix_fmt", "yuv420p"]


CPU = Encoder("libx264", "處理器（x264）", _x264, gpu=False)


def _q(v, hi=51):
    return str(max(1, min(hi, int(v))))


# 依畫質與速度排序，由上往下取第一個能用的。CRF 換算到各編碼器自己的量化參數
_NVENC = Encoder(
    "h264_nvenc", "NVIDIA NVENC",
    lambda crf, fps, fast: ["-c:v", "h264_nvenc", "-preset", "p2" if fast else "p5",
                            "-tune", "hq", "-rc", "vbr", "-cq", _q(crf), "-b:v", "0",
                            "-g", str(fps * 2), "-pix_fmt", "yuv420p"])
_AMF = Encoder(
    "h264_amf", "AMD AMF",
    lambda crf, fps, fast: ["-c:v", "h264_amf", "-quality", "speed" if fast else "quality",
                            "-rc", "cqp", "-qp_i", _q(crf), "-qp_p", _q(crf),
                            "-g", str(fps * 2)], pix="nv12", const_qp=True)
_QSV = Encoder(
    "h264_qsv", "Intel Quick Sync",
    lambda crf, fps, fast: ["-c:v", "h264_qsv", "-preset", "veryfast" if fast else "medium",
                            "-global_quality", _q(crf), "-g", str(fps * 2)], pix="nv12")
_VTB = Encoder(
    "h264_videotoolbox", "Apple VideoToolbox",
    lambda crf, fps, fast: ["-c:v", "h264_videotoolbox", "-q:v", _q(100 - 2 * crf, 100),
                            "-g", str(fps * 2)], pix="nv12")
# 任何支援 Vulkan Video 的顯卡都能用，驅動太舊跑不動專屬編碼器時的後備
_VULKAN = Encoder(
    "h264_vulkan", "顯示卡（Vulkan）",
    lambda crf, fps, fast: ["-c:v", "h264_vulkan", "-qp", _q(crf - 3),
                            "-g", str(fps * 2), "-bf", "0"],
    pre=("-init_hw_device", "vulkan=gpu", "-filter_hw_device", "gpu"), pix="nv12", upload=True,
    const_qp=True)

GPU = (_VTB,) if sys.platform == "darwin" else (_NVENC, _AMF, _QSV, _VULKAN)


@dataclass
class Report:
    """試編結果：encoder 是選中的顯卡編碼器（None = 沒有可用的）。"""
    encoder: Encoder = None
    errors: dict = field(default_factory=dict)       # 編碼器名稱 -> 失敗訊息

    @property
    def driver_need(self):
        """NVENC 是因為驅動太舊才不能用時，回傳需要的最低版本字串。"""
        m = re.search(r"minimum required Nvidia driver for nvenc is (?:\()?([\d.]+)",
                      self.errors.get("h264_nvenc", ""), re.I)
        return m.group(1) if m else None


def _quiet():
    return {"creationflags": 0x08000000} if sys.platform == "win32" else {}


def try_encoder(ffmpeg, enc, size=(720, 1280)):
    """真的編 10 格看看。回傳錯誤訊息，成功是空字串。"""
    cmd = [str(ffmpeg), "-hide_banner", "-loglevel", "error", *enc.pre,
           "-f", "lavfi", "-i", f"testsrc2=s={size[0]}x{size[1]}:r=30:d=0.34",
           "-vf", enc.filters(), *enc.args(20, 30, False), "-f", "null", "-"]
    try:
        r = subprocess.run(cmd, capture_output=True, timeout=30, stdin=subprocess.DEVNULL,
                           **_quiet())
    except (OSError, subprocess.TimeoutExpired) as e:
        return str(e) or "逾時"
    return "" if r.returncode == 0 else (r.stderr.decode("utf-8", "replace").strip() or "失敗")


def detect(ffmpeg, stop=None):
    rep = Report()
    for enc in GPU:
        if stop and stop():
            break
        err = try_encoder(ffmpeg, enc)
        if not err:
            rep.encoder = enc
            break
        rep.errors[enc.name] = err
    return rep
