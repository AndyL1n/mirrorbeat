import os, sys, time
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import cv2, pipeline as P

workers = int(sys.argv[1]); cvt = int(sys.argv[2])
if cvt > 0:
    cv2.setNumThreads(cvt)
root = Path(__file__).resolve().parent.parent
imgs = [P.load_bgr(p) for p in sorted((root/'photos').glob('*.JPEG'))]
t0 = time.time()
if workers == 1:
    for im in imgs: P.detect_circle(im)
else:
    with ThreadPoolExecutor(max_workers=workers) as ex:
        list(ex.map(P.detect_circle, imgs))
print(f"{time.time()-t0:.2f}")
