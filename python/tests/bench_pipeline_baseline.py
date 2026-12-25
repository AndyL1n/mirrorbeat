"""使用合成照片與靜音，量測現行 Python 影片管線的各階段。"""

import statistics
import sys
import tempfile
import time
import wave
from pathlib import Path

from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import encoders
import pipeline


def photos(directory):
    for index in range(8):
        image = Image.new("RGB", (1280, 960), (30 + index * 9, 75, 125))
        draw = ImageDraw.Draw(image)
        draw.rectangle((0, 0, 1280, 420), fill=(120, 148, 170))
        x, y, radius = 550 + index * 20, 450 + index * 5, 185 + index * 6
        draw.ellipse(
            (x - radius, y - radius, x + radius, y + radius),
            fill=(208, 214, 223), outline=(29, 30, 42), width=12,
        )
        path = directory / f"fixture_{index:02}.jpg"
        image.save(path, quality=92)
        yield path


def sample(label, action):
    samples = []
    for _ in range(7):
        start = time.perf_counter()
        action()
        samples.append(1000 * (time.perf_counter() - start))
    print(f"{label}｜中位數 {statistics.median(samples):.2f} ms", flush=True)


def main():
    ffmpeg = pipeline.find_ffmpeg()
    if not ffmpeg:
        raise SystemExit("需要 FFmpeg 才能量測輸出")

    with tempfile.TemporaryDirectory(prefix="mirrorbeat-bench-") as temp:
        directory = Path(temp)
        paths = list(photos(directory))
        sample("縮圖", lambda: [pipeline.load_thumb(path) for path in paths])
        sample("完整解碼", lambda: [pipeline.load_bgr(path) for path in paths])
        images = [pipeline.load_bgr(path) for path in paths]
        sample("圓形偵測", lambda: [pipeline.detect_circle(image) for image in images])
        circles = [pipeline.detect_circle(image) for image in images]

        def render_frames():
            return [
                pipeline.make_frame(image, *circle[:3], 1080, 1920, 540, 960, 432, "blur")
                for image, circle in zip(images, circles)
            ]

        sample("畫格合成", render_frames)
        frames = render_frames()
        frame_paths = [directory / f"frame_{index:02}.png" for index in range(len(frames))]
        sample("PNG 寫檔", lambda: [
            pipeline.save_bgr(path, frame) for path, frame in zip(frame_paths, frames)
        ])

        spans = [(index * 0.5, (index + 1) * 0.5) for index in range(len(frames))]
        duration = spans[-1][1]
        concat = directory / "concat.txt"
        pipeline.write_concat(frame_paths, spans, concat)
        audio = directory / "silence.wav"
        with wave.open(str(audio), "wb") as silence:
            silence.setparams((1, 2, 44100, 0, "NONE", "not compressed"))
            silence.writeframes(bytes(2 * int(44100 * duration)))
        output = directory / "output.mp4"
        sample("CPU 編碼", lambda: pipeline.run_ffmpeg(
            ffmpeg, concat, audio, output, total_seconds=duration,
        ))
        report = encoders.detect(ffmpeg)
        if report.encoder:
            sample(report.encoder.label, lambda: pipeline.run_ffmpeg(
                ffmpeg, concat, audio, output, total_seconds=duration, encoder=report.encoder,
            ))
        else:
            print("硬體編碼試編未通過，現行管線會使用 CPU。")


if __name__ == "__main__":
    main()
