# Third-party notices / 第三方元件

## Rust version / Rust 版

The Rust program is distributed under the [MIT License](LICENSE). It contains no GPL or LGPL code. Every
component below may be used this way as long as its copyright and license notice stays with the program,
so the `licenses` folder of each package contains the complete texts.

Rust 版依 [MIT 授權](LICENSE)散布，不含 GPL 或 LGPL 的程式碼。下列元件都允許這樣使用，條件是保留各自的著作權與授權聲明，
因此每個發行包的 `licenses` 資料夾都附有全文。

### Conditions to keep in mind / 需要留意的條件

| Component / 元件 | License / 授權 | Condition / 條件 |
|---|---|---|
| [avif-parse](https://crates.io/crates/avif-parse) | MPL-2.0 | Used unmodified; the source is at the link. Changed files would have to be published under the MPL-2.0.<br>未經修改，原始碼在左邊的連結；改了它的檔案，就要以 MPL-2.0 公開那些檔案。 |
| [self_cell](https://crates.io/crates/self_cell) | Apache-2.0 OR GPL-2.0-only | Used under the Apache-2.0.<br>選用 Apache-2.0。 |
| Fonts embedded by [epaint_default_fonts](https://crates.io/crates/epaint_default_fonts) / 內嵌字型 | Ubuntu Light: Ubuntu Font Licence 1.0<br>Hack: MIT and Bitstream Vera<br>egui icons: MIT | Embedded unmodified; a changed font needs another name. The OFL-1.1 font of that package (Noto Emoji) is not compiled in.<br>未經修改；改過的字型必須換名稱。套件裡採用 OFL-1.1 的 Noto Emoji 沒有編譯進來。 |
| [accesskit](https://crates.io/crates/accesskit), [read-fonts](https://crates.io/crates/read-fonts) | MIT, with parts under BSD-3-Clause / 部分為 BSD-3-Clause | Contain material from Chromium and the Adobe Glyph List. The notices missing from the packages are in [`licenses/rust`](licenses/rust).<br>含有 Chromium 與 Adobe Glyph List 的內容，套件沒附上的聲明放在 [`licenses/rust`](licenses/rust)。 |
| [Little CMS](https://github.com/mm2/Little-CMS), in [lcms2-sys](https://crates.io/crates/lcms2-sys) | MIT | C code compiled into the program.<br>編譯進程式的 C 程式碼。 |
| [Rust standard library](https://github.com/rust-lang/rust) / Rust 標準函式庫 | MIT OR Apache-2.0, and others / 及其他 | The copyright document of the toolchain is part of the package.<br>發行包附上工具鏈的著作權文件。 |
| C runtime / C 執行階段 | MSVC build: [Microsoft Visual Studio terms](https://visualstudio.microsoft.com/license-terms/)<br>GNU build: [MinGW-w64](https://www.mingw-w64.org/) notices, and GPL-3.0 with the [GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception-3.1.html) | Linked statically. The exception allows any license for the finished program.<br>靜態連結；例外條款允許成品採用任何授權。 |

### Downloaded on request / 使用者要求時才下載

FFmpeg, yt-dlp and Deno are **not** included. They are separate programs. MirrorBeat runs the copies that are already
installed, or downloads the official releases below to the user's own folder after the user asked for it.

發行包**不含** FFmpeg、yt-dlp 與 Deno，它們是各自獨立的程式。MirrorBeat 使用電腦上已安裝的版本；使用者按下安裝時，
才從下列官方發行頁下載到使用者自己的資料夾。

| Program / 程式 | License / 授權 | Official release / 官方發行檔 |
|---|---|---|
| [FFmpeg](https://ffmpeg.org/) | GPL-3.0. The license text and the source revision are kept next to the program.<br>授權全文與原始碼版本和程式放在一起。 | [`ffmpeg-9.1-full_build-shared.zip`](https://github.com/GyanD/codexffmpeg/releases/tag/9.1), built by gyan.dev |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | GPL-3.0-or-later. yt-dlp itself uses the Unlicense, but its Windows build contains GPL components; the list is in `_internal/THIRD_PARTY_LICENSES.txt`.<br>yt-dlp 本身是 Unlicense，但 Windows 版含有 GPL 元件，清單在 `_internal/THIRD_PARTY_LICENSES.txt`。 | [`yt-dlp_win.zip`](https://github.com/yt-dlp/yt-dlp/releases/latest) |
| [Deno](https://deno.com/) | MIT | [`deno-x86_64-pc-windows-msvc.zip`](https://github.com/denoland/deno/releases/latest) |

### Complete list / 完整清單

Where a component offers a choice of licenses, the table shows the one this project uses. Exact versions are in
[Cargo.lock](Cargo.lock). The table is generated: run [`python rust_licenses.py`](rust_licenses.py) after changing
dependencies. It stops when a license has not been reviewed yet.

可以選擇授權的元件，表中列出本專案選用的那一種。確切版本見 [Cargo.lock](Cargo.lock)。清單由程式產生，
更換套件後請執行 [`python rust_licenses.py`](rust_licenses.py)；出現還沒確認過的授權時會停止。

<!-- rust_licenses.py: begin -->
| License / 授權 | Count / 數量 | Components / 元件 |
|---|---|---|
| MIT | 161 | [accesskit](https://crates.io/crates/accesskit), [adler2](https://crates.io/crates/adler2), [ahash](https://crates.io/crates/ahash), [allocator-api2](https://crates.io/crates/allocator-api2), [arboard](https://crates.io/crates/arboard), [arrayvec](https://crates.io/crates/arrayvec), [ash](https://crates.io/crates/ash), [assert_matches](https://crates.io/crates/assert_matches), [atomig](https://crates.io/crates/atomig), [av-data](https://crates.io/crates/av-data), [bit-set](https://crates.io/crates/bit-set), [bit-vec](https://crates.io/crates/bit-vec), [bitflags](https://crates.io/crates/bitflags), [bitreader](https://crates.io/crates/bitreader), [block-buffer](https://crates.io/crates/block-buffer), [byte-slice-cast](https://crates.io/crates/byte-slice-cast), [bytemuck](https://crates.io/crates/bytemuck), [byteorder](https://crates.io/crates/byteorder), [byteorder-lite](https://crates.io/crates/byteorder-lite), [bytes](https://crates.io/crates/bytes), [cfg-if](https://crates.io/crates/cfg-if), [chrono](https://crates.io/crates/chrono), [color](https://crates.io/crates/color), [core_maths](https://crates.io/crates/core_maths), [cpufeatures](https://crates.io/crates/cpufeatures), [crc32fast](https://crates.io/crates/crc32fast), [crossbeam-deque](https://crates.io/crates/crossbeam-deque), [crossbeam-epoch](https://crates.io/crates/crossbeam-epoch), [crossbeam-utils](https://crates.io/crates/crossbeam-utils), [crypto-common](https://crates.io/crates/crypto-common), [cursor-icon](https://crates.io/crates/cursor-icon), [dasp_sample](https://crates.io/crates/dasp_sample), [digest](https://crates.io/crates/digest), [ecolor](https://crates.io/crates/ecolor), [eframe](https://crates.io/crates/eframe), [egui](https://crates.io/crates/egui), [egui-wgpu](https://crates.io/crates/egui-wgpu), [egui-winit](https://crates.io/crates/egui-winit), [either](https://crates.io/crates/either), [emath](https://crates.io/crates/emath), [epaint](https://crates.io/crates/epaint), [equivalent](https://crates.io/crates/equivalent), [euclid](https://crates.io/crates/euclid), [fallible_collections](https://crates.io/crates/fallible_collections), [fax](https://crates.io/crates/fax), [fdeflate](https://crates.io/crates/fdeflate), [fearless_simd](https://crates.io/crates/fearless_simd), [flate2](https://crates.io/crates/flate2), [font-types](https://crates.io/crates/font-types), [fontdb](https://crates.io/crates/fontdb), [foreign-types](https://crates.io/crates/foreign-types), [foreign-types-shared](https://crates.io/crates/foreign-types-shared), [glow](https://crates.io/crates/glow), [gpu-allocator](https://crates.io/crates/gpu-allocator), [guillotiere](https://crates.io/crates/guillotiere), [half](https://crates.io/crates/half), [harfrust](https://crates.io/crates/harfrust), [hashbrown](https://crates.io/crates/hashbrown), [hybrid-array](https://crates.io/crates/hybrid-array), [image](https://crates.io/crates/image), [image-webp](https://crates.io/crates/image-webp), [indexmap](https://crates.io/crates/indexmap), [itertools](https://crates.io/crates/itertools), [itoa](https://crates.io/crates/itoa), [khronos-egl](https://crates.io/crates/khronos-egl), [kurbo](https://crates.io/crates/kurbo), [lcms2](https://crates.io/crates/lcms2), [lcms2-sys](https://crates.io/crates/lcms2-sys), [leb128](https://crates.io/crates/leb128), [libc](https://crates.io/crates/libc), [libm](https://crates.io/crates/libm), [linebender_resource_handle](https://crates.io/crates/linebender_resource_handle), [lock_api](https://crates.io/crates/lock_api), [log](https://crates.io/crates/log), [memchr](https://crates.io/crates/memchr), [memmap2](https://crates.io/crates/memmap2), [miniz_oxide](https://crates.io/crates/miniz_oxide), [naga](https://crates.io/crates/naga), [naga-types](https://crates.io/crates/naga-types), [nohash-hasher](https://crates.io/crates/nohash-hasher), [num-bigint](https://crates.io/crates/num-bigint), [num-integer](https://crates.io/crates/num-integer), [num-rational](https://crates.io/crates/num-rational), [num-traits](https://crates.io/crates/num-traits), [once_cell](https://crates.io/crates/once_cell), [ordered-float](https://crates.io/crates/ordered-float), [parking_lot](https://crates.io/crates/parking_lot), [parking_lot_core](https://crates.io/crates/parking_lot_core), [peniko](https://crates.io/crates/peniko), [pin-project-lite](https://crates.io/crates/pin-project-lite), [png](https://crates.io/crates/png), [pollster](https://crates.io/crates/pollster), [polycool](https://crates.io/crates/polycool), [presser](https://crates.io/crates/presser), [profiling](https://crates.io/crates/profiling), [quick-error](https://crates.io/crates/quick-error), [range-alloc](https://crates.io/crates/range-alloc), [raw-cpuid](https://crates.io/crates/raw-cpuid), [raw-window-handle](https://crates.io/crates/raw-window-handle), [rayon](https://crates.io/crates/rayon), [rayon-core](https://crates.io/crates/rayon-core), [read-fonts](https://crates.io/crates/read-fonts), [renderdoc-sys](https://crates.io/crates/renderdoc-sys), [rfd](https://crates.io/crates/rfd), [rodio](https://crates.io/crates/rodio), [rustc-hash](https://crates.io/crates/rustc-hash), [scopeguard](https://crates.io/crates/scopeguard), [serde_core](https://crates.io/crates/serde_core), [serde_json](https://crates.io/crates/serde_json), [sha2](https://crates.io/crates/sha2), [simd-adler32](https://crates.io/crates/simd-adler32), [skrifa](https://crates.io/crates/skrifa), [smallvec](https://crates.io/crates/smallvec), [smol_str](https://crates.io/crates/smol_str), [stable_deref_trait](https://crates.io/crates/stable_deref_trait), [static_assertions](https://crates.io/crates/static_assertions), [strict-num](https://crates.io/crates/strict-num), [strum](https://crates.io/crates/strum), [sys-locale](https://crates.io/crates/sys-locale), [thiserror](https://crates.io/crates/thiserror), [tiff](https://crates.io/crates/tiff), [tinyvec](https://crates.io/crates/tinyvec), [tracing](https://crates.io/crates/tracing), [tracing-core](https://crates.io/crates/tracing-core), [ttf-parser](https://crates.io/crates/ttf-parser), [type-map](https://crates.io/crates/type-map), [typenum](https://crates.io/crates/typenum), [unicode-bidi](https://crates.io/crates/unicode-bidi), [unicode-script](https://crates.io/crates/unicode-script), [unicode-segmentation](https://crates.io/crates/unicode-segmentation), [unicode-width](https://crates.io/crates/unicode-width), [uuid](https://crates.io/crates/uuid), [vello_common](https://crates.io/crates/vello_common), [vello_cpu](https://crates.io/crates/vello_cpu), [web-time](https://crates.io/crates/web-time), [weezl](https://crates.io/crates/weezl), [wgpu](https://crates.io/crates/wgpu), [wgpu-core](https://crates.io/crates/wgpu-core), [wgpu-core-deps-windows-linux-android](https://crates.io/crates/wgpu-core-deps-windows-linux-android), [wgpu-hal](https://crates.io/crates/wgpu-hal), [wgpu-naga-bridge](https://crates.io/crates/wgpu-naga-bridge), [wgpu-types](https://crates.io/crates/wgpu-types), [windows](https://crates.io/crates/windows), [windows-collections](https://crates.io/crates/windows-collections), [windows-core](https://crates.io/crates/windows-core), [windows-future](https://crates.io/crates/windows-future), [windows-link](https://crates.io/crates/windows-link), [windows-numerics](https://crates.io/crates/windows-numerics), [windows-result](https://crates.io/crates/windows-result), [windows-strings](https://crates.io/crates/windows-strings), [windows-sys](https://crates.io/crates/windows-sys), [windows-targets](https://crates.io/crates/windows-targets), [windows-threading](https://crates.io/crates/windows-threading), [windows_x86_64_msvc](https://crates.io/crates/windows_x86_64_msvc), [zerocopy](https://crates.io/crates/zerocopy), [zmij](https://crates.io/crates/zmij), [zune-core](https://crates.io/crates/zune-core), [zune-heic](https://crates.io/crates/zune-heic), [zune-inflate](https://crates.io/crates/zune-inflate), [zune-isobmff](https://crates.io/crates/zune-isobmff), [zune-jpeg](https://crates.io/crates/zune-jpeg) |
| Apache-2.0 | 7 | [codespan-reporting](https://crates.io/crates/codespan-reporting), [cpal](https://crates.io/crates/cpal), [glutin_wgl_sys](https://crates.io/crates/glutin_wgl_sys), [self_cell](https://crates.io/crates/self_cell), [spirv](https://crates.io/crates/spirv), [unicode-general-category](https://crates.io/crates/unicode-general-category), [winit](https://crates.io/crates/winit) |
| BSD-3-Clause | 4 | [moxcms](https://crates.io/crates/moxcms), [pxfm](https://crates.io/crates/pxfm), [tiny-skia](https://crates.io/crates/tiny-skia), [tiny-skia-path](https://crates.io/crates/tiny-skia-path) |
| BSD-2-Clause | 2 | [arrayref](https://crates.io/crates/arrayref), [re_rav1d](https://crates.io/crates/re_rav1d) |
| BSL-1.0 | 2 | [clipboard-win](https://crates.io/crates/clipboard-win), [error-code](https://crates.io/crates/error-code) |
| MIT AND Unicode-3.0 | 2 | [unicode-ident](https://crates.io/crates/unicode-ident), [unicode-properties](https://crates.io/crates/unicode-properties) |
| Unicode-3.0 | 2 | [yoke](https://crates.io/crates/yoke), [zerofrom](https://crates.io/crates/zerofrom) |
| Zlib | 2 | [foldhash](https://crates.io/crates/foldhash), [slotmap](https://crates.io/crates/slotmap) |
| CC0-1.0 | 1 | [to_method](https://crates.io/crates/to_method) |
| ISC | 1 | [libloading](https://crates.io/crates/libloading) |
| MIT AND Apache-2.0 | 1 | [dpi](https://crates.io/crates/dpi) |
| MIT AND OFL-1.1 AND Ubuntu-font-1.0 | 1 | [epaint_default_fonts](https://crates.io/crates/epaint_default_fonts) |
| MPL-2.0 | 1 | [avif-parse](https://crates.io/crates/avif-parse) |
<!-- rust_licenses.py: end -->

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
