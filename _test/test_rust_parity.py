"""用相同的數值資料對照 Rust CLI 與現行 Python 排程核心。"""

import math
import random
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import pipeline


def check(binary, args, reference):
    result = subprocess.run([binary, "plan", *args], capture_output=True, encoding="utf-8")
    try:
        expected = reference()
    except RuntimeError:
        assert result.returncode and not result.stdout, (args, result.stdout)
        return
    assert result.returncode == 0, (args, result.stderr)
    actual = [tuple(map(float, line.split("\t"))) for line in result.stdout.splitlines()]
    assert len(actual) == len(expected), (args, actual, expected)
    for (start, end), (want_start, want_end) in zip(actual, expected):
        assert math.isclose(start, want_start, abs_tol=1e-12) and math.isclose(
            end, want_end, abs_tol=1e-12
        ), (args, actual, expected)


def main(binary):
    rng = random.Random(1)
    for _ in range(120):
        photos, count = rng.randint(1, 30), rng.randint(2, 90)
        grid = [0.25 + i * 0.5 for i in range(count)]
        holds = [rng.choice([0, 1, 3, 16]) for _ in range(photos)]
        offset = rng.randint(-count, count)
        duration = grid[-1] + 1.0
        fill = rng.choice([False, True])
        base = rng.randint(1, 8)
        options = ["--holds", ",".join(map(str, holds)), "--beats-per-image", str(base)]
        if fill:
            options += ["--fill-audio"]
        for fit in (False, True):
            args = ["beats", str(duration), str(photos), ",".join(map(str, grid)),
                    "--offset", str(offset), *options]
            if fit:
                args.append("--fit")
            check(binary, args, lambda: pipeline.build_plan(
                grid, duration, photos, base, offset, fit, fill, log=lambda _: None, holds=holds))

        bpm, offset_seconds = rng.uniform(70, 180), rng.uniform(0, 4)
        step = rng.choice([None, 0.4, 0.8])
        interval = step if step is not None else 60.0 / bpm * base
        duration = offset_seconds + sum((hold or base) / base for hold in holds) * interval + 2.0
        args = ["uniform", str(duration), str(photos), "--bpm", str(bpm),
                "--offset", str(offset_seconds), *options]
        if step is not None:
            args += ["--step", str(step)]
        check(binary, args, lambda: pipeline.build_plan_uniform(
            duration, photos, bpm, base, step, offset_seconds, fill, log=lambda _: None, holds=holds))
    print("Rust / Python 排程對照通過（360 組）")


def benchmark():
    grid = [i * 0.5 for i in range(1201)]
    holds = [(0, 1, 3, 8)[i % 4] for i in range(300)]
    elapsed = []
    for _ in range(7):
        start = time.perf_counter()
        for _ in range(10_000):
            pipeline.build_plan(grid, 600.0, len(holds), 2, 0, True, False, holds=holds)
        elapsed.append((time.perf_counter() - start) * 100)
    print(f"Python median: {statistics.median(elapsed):.2f} µs/plan")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    name = "mirrorbeat.exe" if sys.platform == "win32" else "mirrorbeat"
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / name
        main(binary)
