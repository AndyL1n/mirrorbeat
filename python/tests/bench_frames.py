import os, sys, time
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import cv2, pipeline as P
workers = int(sys.argv[1]); cvt = int(sys.argv[2])
if cvt > 0: cv2.setNumThreads(cvt)
root = Path(__file__).resolve().parent.parent
ps = sorted((root/'photos').glob('*.JPEG'))
def job(p):
    img = P.load_bgr(p)
    out = P.make_frame(img, 760,1000,700, 1080,1920, 540,960,432, "blur")
    ok, buf = cv2.imencode(".png", out)
    return len(buf)
t0=time.time()
if workers==1:
    for p in ps: job(p)
else:
    with ThreadPoolExecutor(max_workers=workers) as ex: list(ex.map(job, ps))
print(f"{time.time()-t0:.2f}")
