"""驗證 Rust 命令列可用合成的原始畫格輸出無聲 MP4。"""

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""


def main(binary):
    ffmpeg = shutil.which("ffmpeg")
    ffprobe = shutil.which("ffprobe")
    if not ffmpeg or not ffprobe:
        raise SystemExit("需要 FFmpeg 與 FFprobe")
    with tempfile.TemporaryDirectory(prefix="mirrorbeat-rust-encode-") as tmp:
        root = Path(tmp)
        raw = root / "測試 畫格.bgr"
        output = root / "測試 影片.mp4"
        pixel = bytes([12, 45, 200])
        raw.write_bytes(pixel * 32 * 24)
        aligned = subprocess.check_output([
            binary, "align-raw", raw, "32x24", "64x48", "16", "12", "9.6", "edge",
        ])
        assert aligned == pixel * 64 * 48
        raw.write_bytes(aligned * 15)
        command = [binary, "encode-raw", Path(ffmpeg).absolute(), raw, output, "64", "48", "30"]
        subprocess.run(command, check=True)
        result = subprocess.check_output([
            ffprobe, "-v", "error", "-show_streams", "-of", "json", output,
        ])
        video, = json.loads(result)["streams"]
        assert video["codec_name"] == "h264"
        assert (video["width"], video["height"]) == (64, 48)
        assert video["avg_frame_rate"] == "30/1"
        assert video["nb_frames"] == "15" and float(video["duration"]) == 0.5
        assert video["color_range"] == "tv"
        assert video["color_space"] == video["color_transfer"] == video["color_primaries"] == "bt709", video

        original = output.read_bytes()
        assert subprocess.run(command, capture_output=True).returncode != 0
        assert output.read_bytes() == original
        raw.write_bytes(raw.read_bytes() + b"0")
        command[4] = root / "invalid.mp4"
        assert subprocess.run(command, capture_output=True).returncode != 0
        assert not command[4].exists()
    print("Rust raw video encode, duration, metadata and input checks passed")


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / f"mirrorbeat{EXE}"
    main(binary)
