"""驗證 Rust 命令列可用合成的原始畫格輸出無聲 MP4。"""

import json
import shutil
import struct
import subprocess
import sys
import tempfile
import wave
import zlib
from pathlib import Path
from PIL import ImageCms

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""


def png_chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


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
        slide_info = json.loads(subprocess.check_output([
            ffprobe, "-v", "error", "-show_streams", "-of", "json", slide_output,
        ]))
        assert slide_info["streams"][0]["nb_frames"] == "4"
        audio = root / "音訊 測試.wav"
        mixed = [*slideshow[:2], "--audio", audio, *slideshow[2:]]
        for samples in (4800, 38400):
            with wave.open(str(audio), "wb") as silence:
                silence.setparams((1, 2, 48000, 0, "NONE", "not compressed"))
                silence.writeframes(bytes(2 * samples))
            with_audio = root / f"音軌 {samples}.mp4"
            mixed[5] = with_audio
            subprocess.run(mixed, check=True)
            video_stream, audio_stream = json.loads(subprocess.check_output([
                ffprobe, "-v", "error", "-show_streams", "-of", "json", with_audio,
            ]))["streams"]
            assert video_stream["nb_frames"] == "4"
            assert audio_stream["codec_name"] == "aac"
            assert abs(float(audio_stream["duration"]) - 0.4) < 0.002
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
