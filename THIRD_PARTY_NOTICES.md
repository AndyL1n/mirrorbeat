# Third-party notices / 第三方元件

## Rust CLI / Rust 命令列

| Component / 元件 | License / 授權 | Source code / 原始碼 |
|---|---|---|
| image | MIT OR Apache-2.0 | <https://github.com/image-rs/image> |
| zune-heic (HEIC) | MIT OR Apache-2.0 OR Zlib | <https://github.com/etemesi254/zune-image> |
| re_rav1d (AVIF) | BSD-2-Clause | <https://github.com/memorysafety/rav1d> |
| avif-parse | MPL-2.0 | <https://github.com/kornelski/avif-parse> |
| chrono | MIT OR Apache-2.0 | <https://github.com/chronotope/chrono> |
| cosmic-text (text layout) | MIT OR Apache-2.0 | <https://github.com/pop-os/cosmic-text> |
| tiny-skia (text drawing) | BSD-3-Clause | <https://github.com/linebender/tiny-skia> |
| lcms2 Rust bindings and Little CMS / Rust 繫結與 Little CMS | MIT | <https://github.com/kornelski/rust-lcms2>, <https://github.com/mm2/Little-CMS> |

The Rust desktop program also uses egui/eframe (MIT OR Apache-2.0), wgpu (MIT OR Apache-2.0), rfd (MIT),
rodio and cpal (MIT OR Apache-2.0 / Apache-2.0) and serde_json (MIT OR Apache-2.0).
Rust 桌面程式另外使用 egui/eframe、wgpu、rfd、rodio、cpal 與 serde_json，授權如上。

Clipboard access uses arboard (MIT OR Apache-2.0), clipboard-win (BSL-1.0) and error-code (BSL-1.0).
剪貼簿使用 arboard（MIT 或 Apache-2.0）、clipboard-win 與 error-code（BSL-1.0）。

The Rust version runs a yt-dlp that the user installs separately; it is not distributed with MirrorBeat.
Rust 版執行的是使用者自行安裝的 yt-dlp，發行包沒有隨附。

The exact versions, including transitive dependencies, are locked in [Cargo.lock](Cargo.lock).
Before packaging the Rust build, collect the resolved dependency license and notice files in the distribution.
確切版本及間接依賴記錄在 [Cargo.lock](Cargo.lock)，打包 Rust 版前需將實際連結元件的授權與聲明納入發行包。

## Python distribution / Python 發行版

The source code in this repository is licensed under the [MIT License](LICENSE).

**The packaged Windows build also contains the components below.** One of them, x265 (used by the HEIC
decoder), is licensed under the GNU GPL version 2 or later. The packaged build as a whole is therefore
distributed under the terms of the [GNU GPL version 3](licenses/GPL-3.0.txt). The MIT License still
applies to this project's own source code.

本專案的原始碼採用 [MIT 授權](LICENSE)。**打包好的 Windows 執行檔另外包含下列元件**，其中 HEIC 解碼使用的 x265
採用 GNU GPL 第 2 版或更新版本，因此整包執行檔依 [GNU GPL 第 3 版](licenses/GPL-3.0.txt)的條款散布。
本專案自己的原始碼仍然是 MIT 授權。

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
