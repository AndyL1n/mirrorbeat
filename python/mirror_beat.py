#!/usr/bin/env python3
"""
mirror_beat.py — 命令列版本（GUI 請執行 gui.py 或 MirrorBeat.exe）

  python mirror_beat.py detect --images photos
  python mirror_beat.py frames --images photos --size 1080x1920
  python mirror_beat.py render --audio music.mp3 --fit --out out.mp4
  python mirror_beat.py all    --images photos --audio music.mp3 --out out.mp4
"""

import argparse
import json
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import beats as B
import pipeline as P

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass


def cmd_detect(a):
    import cv2
    images = P.list_images(Path(a.images))
    if not images:
        sys.exit(f"找不到圖片: {a.images}")

    out_json = Path(a.circles)
    dbg = out_json.parent / "_debug"
    if a.debug:
        shutil.rmtree(dbg, ignore_errors=True)
        dbg.mkdir(parents=True, exist_ok=True)

    recs = []
    for i, p in enumerate(images, 1):
        img = P.load_bgr(p)
        h, w = img.shape[:2]
        cx, cy, r, m, conf = P.detect_circle(img, a.min_frac, a.max_frac)
        recs.append({"file": p.name, "width": w, "height": h, "cx": round(cx, 1),
                     "cy": round(cy, 1), "r": round(r, 1), "method": m,
                     "confidence": round(conf, 2)})
        print(f"[{i:3d}/{len(images)}] {p.name:40s} r={r:7.1f} ({m})"
              f"{'' if conf >= 0.5 else '   <-- 請檢查'}")
        if a.debug:
            vis = img.copy()
            t = max(2, int(min(h, w) / 300))
            cv2.circle(vis, (int(cx), int(cy)), int(r), (0, 0, 255), t)
            cv2.drawMarker(vis, (int(cx), int(cy)), (0, 255, 0), cv2.MARKER_CROSS,
                           int(min(h, w) / 20), t)
            s = 900.0 / max(h, w)
            if s < 1:
                vis = cv2.resize(vis, None, fx=s, fy=s, interpolation=cv2.INTER_AREA)
            P.save_bgr(dbg / f"{p.stem}.jpg", vis)

    out_json.write_text(json.dumps(recs, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"\n已寫出 {out_json}")
    if a.debug:
        print(f"疊圖檢查: {dbg}（圓圈不對就改 circles.json 的 cx/cy/r 再跑 frames）")


def cmd_frames(a):
    recs = json.loads(Path(a.circles).read_text(encoding="utf-8"))
    src, out = Path(a.images), Path(a.frames)
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True, exist_ok=True)
    W, H = (int(x) for x in a.size.lower().split("x"))

    for i, rec in enumerate(recs, 1):
        img = P.load_bgr(src / rec["file"])
        tr = a.mirror_frac * min(W, H) / 2.0
        canvas = P.make_frame(img, rec["cx"], rec["cy"], rec["r"], W, H,
                              W / 2.0, H / 2.0, tr, a.fill)
        P.save_bgr(out / f"{i:04d}.png", canvas)
        print(f"[{i:3d}/{len(recs)}] {rec['file']}")
    print(f"\n已輸出 {len(recs)} 張畫格到 {out} ({W}x{H})")


def cmd_render(a):
    ff = a.ffmpeg or P.find_ffmpeg()
    if not ff:
        sys.exit("找不到 ffmpeg（winget install Gyan.FFmpeg，或用 --ffmpeg 指定）")

    frames = sorted(Path(a.frames).glob("*.png"))
    if not frames:
        sys.exit(f"{a.frames} 裡沒有畫格，請先跑 frames")

    bpm, times, dur = B.analyse(a.audio, ff, a.bpm, a.tightness, progress=print)
    print(f"音樂 {dur:.2f}s, {bpm:.1f} BPM, 拍點 {len(times)} 個")

    if getattr(a, "uniform", False):
        spans = P.build_plan_uniform(dur, len(frames), bpm=bpm,
                                     beats_per_image=a.beats_per_image,
                                     step=a.step, fill_audio=a.fill_audio)
    else:
        spans = P.build_plan(times, dur, len(frames), a.beats_per_image,
                             a.beat_offset, a.fit, a.fill_audio)
    work = Path(a.frames).parent
    (work / "plan.json").write_text(json.dumps(
        {"bpm": round(bpm, 2), "audio_duration": round(dur, 3),
         "beats": [round(float(b), 3) for b in times],
         "clips": [{"index": i + 1, "file": frames[i].name, "start": round(s, 3),
                    "end": round(e, 3), "duration": round(e - s, 3)}
                   for i, (s, e) in enumerate(spans)]},
        ensure_ascii=False, indent=2), encoding="utf-8")

    for i, (s, e) in enumerate(spans):
        print(f"  {i+1:3d}  {s:7.3f} -> {e:7.3f}  ({e-s:.3f}s)  {frames[i].name}")

    concat = work / "concat.txt"
    P.write_concat(frames, spans, concat)
    P.run_ffmpeg(ff, concat, a.audio, a.out, a.fps, a.crf,
                 total_seconds=spans[-1][1])
    print(f"\n完成: {a.out}")


def cmd_all(a):
    cmd_detect(a); cmd_frames(a); cmd_render(a)


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p):
        p.add_argument("--images", default="photos")
        p.add_argument("--circles", default="circles.json")
        p.add_argument("--frames", default="frames")
        p.add_argument("--audio", default=None)

    def det(p):
        p.add_argument("--min-frac", type=float, default=0.12)
        p.add_argument("--max-frac", type=float, default=0.95)
        p.add_argument("--no-debug", dest="debug", action="store_false")
        p.set_defaults(debug=True)

    def frm(p):
        p.add_argument("--size", default="1080x1920")
        p.add_argument("--mirror-frac", type=float, default=0.80)
        p.add_argument("--fill", choices=["black", "blur", "edge"], default="blur")

    def ren(p):
        p.add_argument("--out", default="out.mp4")
        p.add_argument("--beats-per-image", type=int, default=2)
        p.add_argument("--beat-offset", type=int, default=0)
        p.add_argument("--fit", action="store_true")
        p.add_argument("--fill-audio", action="store_true")
        p.add_argument("--uniform", action="store_true",
                       help="固定節奏模式：每張等長（由 BPM × --beats-per-image 推得）")
        p.add_argument("--step", type=float, default=None,
                       help="搭配 --uniform，直接指定每張秒數")
        p.add_argument("--bpm", type=float, default=None)
        p.add_argument("--tightness", type=float, default=100.0)
        p.add_argument("--fps", type=int, default=30)
        p.add_argument("--crf", type=int, default=18)
        p.add_argument("--ffmpeg", default=None)

    p = sub.add_parser("detect"); common(p); det(p); p.set_defaults(func=cmd_detect)
    p = sub.add_parser("frames"); common(p); frm(p); p.set_defaults(func=cmd_frames)
    p = sub.add_parser("render"); common(p); ren(p); p.set_defaults(func=cmd_render)
    p = sub.add_parser("all"); common(p); det(p); frm(p); ren(p); p.set_defaults(func=cmd_all)

    a = ap.parse_args()
    if a.cmd in ("render", "all") and not a.audio:
        sys.exit("請用 --audio 指定音樂檔")
    a.func(a)


if __name__ == "__main__":
    main()
