"""對照腳本要執行的 mirrorbeat。先用 cargo build --workspace --release --locked 編好它。"""
import os
from pathlib import Path

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parents[2] / "target"))
PROGRAM = TARGET / "release" / ("mirrorbeat.exe" if os.name == "nt" else "mirrorbeat")
