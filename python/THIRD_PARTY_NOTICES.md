# Third-party notices for the previous version / 前一版的第三方元件

This file only concerns the package of version 1.1.0 and builds made with [`build_exe.py`](build_exe.py). The source code is
MIT like the rest of this repository, but these packages also contain the components below. One of them, x265 (used by
the HEIC decoder), is licensed under the GNU GPL version 2 or later. The packages as a whole are therefore distributed
under the terms of the [GNU GPL version 3](licenses/GPL-3.0.txt).

這份檔案只和 1.1.0 的發行包，以及用 [`build_exe.py`](build_exe.py) 打包的檔案有關。原始碼和整個專案一樣是 MIT，但打包好的檔案另外包含下列元件，
其中 HEIC 解碼使用的 x265 採用 GNU GPL 第 2 版或更新版本，因此整包依 [GNU GPL 第 3 版](licenses/GPL-3.0.txt)的條款散布。

| Component / 元件 | License / 授權 | Source code / 原始碼 |
|---|---|---|
| [Python](https://www.python.org/) | PSF-2.0 | <https://github.com/python/cpython> |
| [PySide6, Shiboken6](https://pyside.org) and [Qt 6](https://www.qt.io/) | LGPL-3.0 | <https://code.qt.io/cgit/pyside/pyside-setup.git/>, <https://code.qt.io/cgit/qt/> |
| [FFmpeg libraries](https://ffmpeg.org/) (shipped with Qt Multimedia) | LGPL-2.1-or-later | <https://github.com/FFmpeg/FFmpeg> |
| [NumPy](https://numpy.org) | BSD-3-Clause and others | <https://github.com/numpy/numpy> |
| [OpenCV](https://opencv.org/) | Apache-2.0 | <https://github.com/opencv/opencv-python> |
| [Pillow](https://python-pillow.github.io) | MIT-CMU | <https://github.com/python-pillow/Pillow> |
| [pillow-heif](https://github.com/bigcat88/pillow_heif) | BSD-3-Clause | <https://github.com/bigcat88/pillow_heif> |
| ├ [libheif](https://github.com/strukturag/libheif), [libde265](https://github.com/strukturag/libde265) | LGPL-3.0 | same / 同左 |
| └ [x265](https://github.com/Multicorewareinc/x265) | GPL-2.0-or-later | same / 同左 |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | Unlicense | <https://github.com/yt-dlp/yt-dlp> |
| [curl_cffi](https://github.com/lexiforest/curl_cffi) | MIT | <https://github.com/lexiforest/curl_cffi> |
| [certifi](https://github.com/certifi/python-certifi) | MPL-2.0 | <https://github.com/certifi/python-certifi> |
| [cffi](https://cffi.readthedocs.io/), [pycparser](https://github.com/eliben/pycparser) | MIT-0, BSD-3-Clause | <https://github.com/python-cffi/cffi> |
| [PyInstaller](https://pyinstaller.org) bootloader | GPL-2.0-or-later with an exception for bundled programs | <https://github.com/pyinstaller/pyinstaller> |

- Exact versions are listed in [`requirements-build.txt`](requirements-build.txt). Every build ships the
  complete license texts in its `licenses` folder.
  確切版本見 [`requirements-build.txt`](requirements-build.txt)，每個執行檔的 `licenses` 資料夾都附有完整授權條款。
- Qt, FFmpeg and the other libraries are separate DLL files in `_internal` and can be replaced with your
  own builds.
  Qt、FFmpeg 等函式庫都是 `_internal` 裡獨立的 DLL，可以換成自行編譯的版本。
- The `ffmpeg` program used for rendering is **not** included. If you build with `--with-ffmpeg`, its own
  license applies as well.
  輸出影片使用的 `ffmpeg` 程式**不包含**在內；使用 `--with-ffmpeg` 打包時，也要遵守它的授權。
