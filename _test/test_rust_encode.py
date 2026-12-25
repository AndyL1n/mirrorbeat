"""驗證 Rust 命令列可用合成的原始畫格輸出無聲 MP4。"""

import shutil
import struct
import subprocess
import sys
import tempfile
import wave
import zlib
from fractions import Fraction
from pathlib import Path
from PIL import ImageCms

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""


def png_chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def streams(ffmpeg, path):
    """影片的說明文字，以及每條軌的編碼、尺寸、格數與結束的秒數。

    一鍵安裝的只有 ffmpeg，所以不用 ffprobe。
    """
    result = subprocess.run([ffmpeg, "-i", path, "-map", "0", "-c", "copy", "-f", "framecrc", "-"],
                            check=True, capture_output=True, encoding="utf-8")
    found = {}
    for line in result.stdout.splitlines():
        if line.startswith("#"):  # 例如「#codec_id 0: h264」
            name, value = line[1:].split(":", 1)
            name, _, index = name.rpartition(" ")
            if name:
                found.setdefault(int(index), {"frames": 0, "seconds": 0})[name] = value.strip()
        else:  # 第幾條軌, dts, pts, 長度, …
            index, _, start, length = map(int, line.split(",")[:4])
            stream = found[index]
            stream["frames"] += 1
            stream["seconds"] = max(stream["seconds"], (start + length) * Fraction(stream["tb"]))
    return result.stderr, *found.values()


def main(binary):
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise SystemExit("需要 FFmpeg")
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
        photo = root / "照片 測試.png"
        photo.write_bytes(
            b"\x89PNG\r\n\x1a\n"
            + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 32, 24, 8, 2, 0, 0, 0))
            + png_chunk(b"IDAT", zlib.compress((b"\0" + pixel[::-1] * 32) * 24))
            + png_chunk(b"IEND", b"")
        )
        align_photo = [binary, "align-photo", photo, "64x48", "16", "12", "9.6", "edge"]
        assert subprocess.check_output(align_photo) == aligned
        jpeg = root / "照片 測試.jpg"
        subprocess.run([
            ffmpeg, "-v", "error", "-i", photo, "-frames:v", "1", jpeg,
        ], check=True)
        jpeg_frame = subprocess.check_output([*align_photo[:2], jpeg, *align_photo[3:]])
        assert len(jpeg_frame) == len(aligned)
        assert max(abs(decoded - expected) for decoded, expected in zip(jpeg_frame, aligned)) <= 5
        slide_output = root / "照片序列.mp4"
        slideshow = [
            binary, "render-stills", Path(ffmpeg).absolute(), slide_output,
            "64x48", "10", "0.2", photo, "16", "12", "9.6", jpeg, "16", "12", "9.6",
        ]
        subprocess.run(slideshow, check=True)
        _, slides = streams(ffmpeg, slide_output)
        assert slides["frames"] == 4
        audio = root / "音訊 測試.wav"
        mixed = [*slideshow[:2], "--audio", audio, *slideshow[2:]]
        for samples in (4800, 38400):
            with wave.open(str(audio), "wb") as silence:
                silence.setparams((1, 2, 48000, 0, "NONE", "not compressed"))
                silence.writeframes(bytes(2 * samples))
            with_audio = root / f"音軌 {samples}.mp4"
            mixed[5] = with_audio
            subprocess.run(mixed, check=True)
            _, video_stream, audio_stream = streams(ffmpeg, with_audio)
            assert video_stream["frames"] == 4
            assert audio_stream["codec_id"] == "aac"
            # 編碼器會把最後一格補滿，解碼之後才是真正的長度。
            sound = subprocess.check_output([
                ffmpeg, "-v", "error", "-i", with_audio, "-map", "0:a", "-f", "s16le", "-",
            ])
            assert abs(len(sound) / 2 / 48000 - 0.4) < 0.002
        analysis = subprocess.check_output([
            binary, "analyse-wave", Path(ffmpeg).absolute(), audio,
        ], text=True).splitlines()
        bpm, duration = map(float, analysis[0].split("\t"))
        assert bpm == 120 and abs(duration - 0.8) < 0.001 and len(analysis) == 1
        unscheduled = mixed.copy()
        unscheduled[5] = root / "沒有拍點.mp4"
        unscheduled[8] = "beats"
        assert subprocess.run(unscheduled, capture_output=True).returncode != 0
        assert not unscheduled[5].exists()
        audio.write_bytes(b"#EXTM3U\n")
        mixed[5] = root / "bad-audio.mp4"
        assert subprocess.run(mixed, capture_output=True).returncode != 0
        assert not mixed[5].exists()
        failed_output = root / "不存在的來源.mp4"
        slideshow[3] = failed_output
        slideshow[-4] = root / "missing.jpg"
        assert subprocess.run(slideshow, capture_output=True).returncode != 0
        assert not failed_output.exists() and not list(root.glob(".mirrorbeat-export-*"))

        # EXIF orientation 6 將橫向兩像素順時針旋轉成直向。
        exif = b"II*\0" + struct.pack("<IHHHIHI", 8, 1, 274, 3, 1, 6, 0) + b"\0\0"
        srgb = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
        photo.write_bytes(
            b"\x89PNG\r\n\x1a\n"
            + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 2, 0, 0, 0))
            + png_chunk(b"iCCP", b"sRGB\0\0" + zlib.compress(srgb))
            + png_chunk(b"eXIf", exif)
            + png_chunk(b"IDAT", zlib.compress(bytes([0, 255, 0, 0, 0, 0, 255])))
            + png_chunk(b"IEND", b"")
        )
        oriented = subprocess.check_output([
            binary, "align-photo", photo, "1x2", "0.5", "1", "0.4", "black",
        ])
        assert oriented == bytes([0, 0, 255, 255, 0, 0])
        photo.write_bytes(b"%!PS-Adobe-3.0 EPSF-3.0\n")
        rejected = subprocess.run(align_photo, capture_output=True)
        assert rejected.returncode != 0 and not rejected.stdout
        raw.write_bytes(aligned * 15)
        command = [binary, "encode-raw", Path(ffmpeg).absolute(), raw, output, "64", "48", "30"]
        subprocess.run(command, check=True)
        about, video = streams(ffmpeg, output)
        assert (video["codec_id"], video["dimensions"]) == ("h264", "64x48")
        assert video["frames"] == 15 and video["seconds"] == 0.5
        # 色彩空間、原色與轉換曲線都是 bt709 時才只寫一個。
        assert " 30 fps," in about and "yuv420p(tv, bt709, " in about, about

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
