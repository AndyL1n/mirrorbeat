# Changelog / 更新紀錄

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### English

- Add an experimental native Rust CLI for beat-aligned and fixed-tempo photo schedules.
- Add a Rust CLI command that encodes raw BGR24 frames to silent H.264 MP4.
- Add a Rust CLI command to scale and align a raw BGR24 frame to a target canvas.
- Decode local JPEG and PNG photos in the Rust CLI with EXIF orientation and embedded ICC conversion.
- Stream aligned JPEG and PNG slides to a silent MP4 at a fixed pace from the Rust CLI.
- Allow a local WAV soundtrack in Rust slideshow exports.
- Analyse local WAV tempo and beat timestamps from the Rust CLI.
- Use detected WAV beat timestamps to schedule slideshow cuts.
- Open WebP, BMP, TIFF, HEIC and AVIF photos in the Rust version and read their capture time.
- Add the blurred background to the Rust version and resample only the visible part of a photo.
- Find the round subject automatically in the Rust version, with the same result as before in less time.
- Correct half or double tempo detection with `--bpm` in the Rust beat commands.
- Add beat effects, titles, capture dates, music fades and hardware encoding to the Rust export.
- Add a first Rust desktop program: import, detection, music trimming, live preview, undo and export.
- Open and save projects in the Rust version, in the same format as before, including projects from older versions.
- Import music from YouTube in the Rust version through yt-dlp.
- Add the music library to the Rust version. Both versions share the same songs, clips and analysed beats.
- Complete the Rust desktop interface: four photo list views, drag sorting, menus, shortcuts, settings and the full
  clip window.
- The Rust version restores unsaved work after a crash and removes leftover temporary files. Both versions can clean up
  and restore what the other left behind.
- Export a project from the command line of the Rust version with `render-project`.
- Titles and dates in the Rust version now use the same font, size, weight and position as the Python version.
- Package the Rust desktop program as a folder and zip file, with license texts and a `--selftest` option.
- Keep DLLs next to an opened project from being loaded by the Rust version.
- Fix exports that never finished with FFmpeg 9.1 when a mono song had bass right after silence.
- Install missing components with one click in the Rust version. FFmpeg is offered at start-up, yt-dlp and Deno are
  installed together with the first YouTube download. Everything that waited for them goes on without a restart.
- Update yt-dlp automatically and try once more when a YouTube download fails because it is too old.
- Install FFmpeg, yt-dlp and Deno from their official releases with the Rust command `install-tools`. The SHA-256 is
  checked before anything is unpacked or run.

### 繁體中文

- 新增實驗性 Rust 原生命令列工具，可計算拍點對齊與固定節奏的照片排程。
- 新增 Rust 命令，可將 BGR24 原始畫格編碼為無聲 H.264 MP4。
- 新增 Rust 命令，可縮放 BGR24 原始畫格並對齊到指定尺寸的畫布。
- Rust 命令列可解碼本機 JPEG 和 PNG，套用 EXIF 方向並轉換內嵌 ICC 色彩。
- Rust 命令列可依固定節奏串流輸出已對齊的 JPEG 與 PNG 照片序列，產生無聲 MP4。
- Rust 照片影片輸出支援選用本機 WAV 音軌。
- Rust 命令列可分析本機 WAV 的速度與拍點時間。
- 照片影片可依本機 WAV 偵測到的拍點切換畫面。
- Rust 版可開啟 WebP、BMP、TIFF、HEIC 與 AVIF 照片，並讀取拍攝時間。
- Rust 版新增模糊底圖，縮放時只計算畫面看得到的部分。
- Rust 版可自動找出圓形主體，結果與原本相同，時間更短。
- Rust 的拍點命令可用 `--bpm` 修正半速或倍速的誤判。
- Rust 輸出新增節拍效果、標題、拍攝日期、音樂淡化與顯示卡編碼。
- 新增 Rust 桌面程式的第一版：匯入、偵測、音樂選段、即時預覽、復原與輸出。
- Rust 版可以開啟與儲存專案，格式與原本相同，也能開啟舊版本的專案。
- Rust 版可以透過 yt-dlp 從 YouTube 匯入音樂。
- Rust 版新增音樂素材庫，兩個版本共用同一份歌曲、片段與分析好的拍點。
- 補齊 Rust 桌面介面：四種照片檢視、拖曳排序、選單、快捷鍵、設定與完整的選段視窗。
- Rust 版可以在當機後還原還沒存的內容，並清掉殘留的暫存。兩個版本能清理、還原彼此留下的東西。
- Rust 版的命令列可以用 `render-project` 輸出專案。
- Rust 版的標題與日期，字型、大小、粗細與位置都和 Python 版一致。
- Rust 桌面程式可打包成資料夾版與壓縮檔，附上授權全文，並可用 `--selftest` 自我檢查。
- Rust 版不會載入放在專案旁邊的 DLL。
- 修正使用 FFmpeg 9.1 時，單聲道音樂在靜音後接低音會讓輸出永遠不結束的問題。
- Rust 版缺少的元件可以一鍵安裝：啟動時詢問要不要安裝 FFmpeg，yt-dlp 與 Deno 在第一次從 YouTube 下載時一起裝好，
  等著它們的工作不必重新開啟程式就會繼續。
- 從 YouTube 下載失敗、而且是 yt-dlp 太舊時，自動更新並再試一次。
- Rust 命令 `install-tools` 可以從官方發行頁安裝 FFmpeg、yt-dlp 與 Deno，核對 SHA-256 之後才解開與執行。

## [1.1.0] - 2026-12-24

First public release. / 首次公開發行。

### English

- Finds the round subject in every photo and aligns them by uniform scaling, never by stretching.
- Detects beats, or uses a fixed tempo, and cuts the photos to the music.
- Live preview while the music plays, with beat effects, transitions, titles and capture dates.
- Music library: every imported song keeps its complete original and any number of reusable clips.
- GPU encoding with automatic fallback to the processor, and a fast output mode.
- Projects keep copies of their media. Unsaved work is backed up and can be restored after a crash.

**Before you install**

- [FFmpeg](https://ffmpeg.org/download.html) is required: `winget install Gyan.FFmpeg`
- Unzip the whole folder and run `MirrorBeat.exe`. Keep it next to `_internal`.
- The program is not code-signed yet, so Windows SmartScreen or antivirus software may show a warning.
  See the README for the reason and for how to verify the download.
- The source code is MIT. The packaged build as a whole is distributed under GPL-3.0, see
  `licenses/THIRD_PARTY_NOTICES.md`.

### 繁體中文

- 自動找出每張照片的圓形主體並等比對齊，絕不變形。
- 自動分析拍點或使用固定節奏，依音樂切換照片。
- 播放音樂時即時預覽，包含節拍效果、轉場、標題與拍攝日期。
- 音樂素材庫：匯入的每首歌都保存完整原始檔，以及可重複使用的多個片段。
- 可使用顯示卡編碼，不支援時自動改用處理器；另有快速輸出模式。
- 專案會保存素材副本；沒存檔的內容會自動備份，當機後可以還原。

**安裝前請先看**

- 需要 [FFmpeg](https://ffmpeg.org/download.html)：`winget install Gyan.FFmpeg`
- 解壓縮整個資料夾後執行 `MirrorBeat.exe`，它必須和 `_internal` 放在一起。
- 程式還沒有數位簽章，Windows SmartScreen 或防毒軟體可能會跳出警告。原因與驗證下載檔案的方法見 README。
- 原始碼採用 MIT 授權；打包好的執行檔整包依 GPL-3.0 散布，見 `licenses/THIRD_PARTY_NOTICES.md`。
