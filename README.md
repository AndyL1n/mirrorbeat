# MirrorBeat

把一疊「主體是圓形」的照片（例如對著凸面鏡的自拍）自動對齊大小與位置，再依音樂拍點剪成影片。

![MirrorBeat 主畫面](docs/media/overview.png)

| 成品示意 | 特色 |
|---|---|
| ![成品示意](docs/media/result.gif) | <ul><li>自動找出每張照片的圓形主體，等比對齊，絕不變形</li><li>自動分析拍點，切換點落在拍子上</li><li>播放音樂就能即時預覽，不必先輸出</li><li>節拍放大、閃光、轉場、標題與拍攝日期</li><li>可使用顯示卡編碼，不支援時自動改用處理器</li><li>音樂素材庫：匯入過的音樂和剪好的片段都能重複使用</li><li>當機後可以還原，專案連同素材一起保存</li></ul> |

> 本頁的照片、音樂與文字全部由 [`docs/make_media.py`](docs/make_media.py) 產生，不含任何真人或實際素材。

## 目錄

- [安裝](#安裝)
- [操作教學](#操作教學)：[加入照片](#1-加入照片並檢查偵測結果)・[調整主體](#2-調整主體位置)・[音樂](#3-選擇音樂片段)・[音樂素材庫](#音樂素材庫重複使用音樂)・[即時預覽](#4-邊聽邊看)・[文字](#5-加上文字)・[輸出](#6-輸出影片)
- [功能細節](#功能細節)：[節奏](#節奏模式)・[個別照片](#個別照片停幾拍暫時不輸出)・[效果](#節拍效果與音樂淡化)・[快速輸出](#快速輸出與顯示卡編碼)・[專案檔](#專案檔)・[設定](#設定)
- [快捷鍵](#快捷鍵)
- [命令列](#命令列)
- [隱私與安全](#隱私與安全)
- [防毒軟體跳出警告](#防毒軟體跳出警告)
- [開發](#開發)・[授權](#授權)

---

## 安裝

[Rust 版](#rust-桌面程式測試版)會在程式裡一鍵裝好需要的東西，可以直接跳到那一節。

下面兩種方式都需要 [FFmpeg](https://ffmpeg.org/download.html)（除非執行檔打包時已內附）。Windows 可以這樣安裝，裝完請重開終端機：

```powershell
winget install Gyan.FFmpeg
```

找不到 FFmpeg 時，用選單「工具 → 設定 ffmpeg 路徑」指定，設定會記住。

### 從原始碼執行

需要 [Python](https://www.python.org/downloads/) 3.12 以上（開發時使用 3.13）。

```powershell
python -m pip install -r requirements.txt
python gui.py
```

### 執行檔

到 [Releases](../../releases/latest) 下載 Windows 版的 `.zip`，解壓縮後執行 `MirrorBeat.exe`。
旁邊的 `_internal` 資料夾是程式的一部分，**要放在一起**，不能只搬走 `.exe`。各版本的變動見[更新紀錄](CHANGELOG.md)。

> 只在 Windows 11 實際使用過。Linux 會跑自動測試，但沒有在真正的桌面上試過；macOS 還沒有測試。
> 這兩個系統請從原始碼執行。

---

## 操作教學

### 1. 加入照片並檢查偵測結果

![加入照片](docs/media/01-add-photos.gif)

1. 按「加入照片…」，或把檔案拖進視窗。照片會依拍攝時間排序，並自動偵測圓形主體。
2. 在左側素材庫拖曳可以調整順序。
3. 標示 `⚠` 的是信心偏低的照片。用清單上方的按鈕處理：**只看需檢查**、**下一張**（`F3`）、
   **✓ 沒問題**（`F4`，標記後自動跳下一張）。

### 2. 調整主體位置

![調整主體位置](docs/media/02-align.gif)

- **左邊是原圖**：在紅色圓圈內拖曳可以移動，在圓周上拖曳或用滾輪可以縮放。
- **右邊是成品**：青色虛線圓是主體在影片裡的位置與大小，操作方式相同，所有照片都會對齊到這裡。
- 靠近畫面中線時會自動吸住，按住 `Alt` 可以暫時不吸。「置中 X」只調左右，「置中 Y」只調上下。
- 背景太雜而抓錯時，按「點選主體位置」，再到左圖點一下主體中心。

兩個預覽固定在上方，不會跟著設定區捲動。拖曳預覽下緣的拉桿可以調整高度，雙擊恢復自動。

### 3. 選擇音樂片段

![選擇音樂片段](docs/media/03-music.gif)

1. 按「音樂檔…」選擇檔案，或按「從 YouTube…」貼上連結；兩種都可以直接拖進視窗。
2. 在波形上拖曳選出片段。拖兩側可以微調，在選取區內拖曳可以整段平移。
3. 滑鼠滾輪放大或縮小時間軸，最細可以到 0.25 秒滿版；`Shift` 或中鍵拖曳可以左右平移。
4. 勾選「固定長度」後，選取範圍會鎖定為剛好放完所有照片的長度，只需要決定從哪裡開始。

之後想換段落，按音樂區的「重新選取片段…」，會用同一個音源並帶回上次的起訖點，選好的段落另存成新的片段。

#### 音樂素材庫：重複使用音樂

![音樂素材庫](docs/media/07-library.gif)

匯入的音樂檔和 YouTube 音樂會自動存進左側的「音樂」分頁（`Ctrl+M`）。
上層是**完整的原始音樂**，下層是從它剪出來的**片段**，一首歌可以有很多個片段，每個專案都能使用。

| 想做的事 | 作法 |
|---|---|
| 使用片段 | 雙擊片段，或按「使用這段」。分析過的拍點會記住，不必重新分析 |
| 再剪一段 | 雙擊歌名，或按「新增片段…」 |
| 調整片段 | 按「編輯片段…」。預設覆蓋原本的片段，取消勾選「覆蓋原本的片段」就會另存一份 |
| 只收藏、先不用 | 在取樣視窗按「只存到素材庫」 |
| 一次加入很多首 | 按「加入音樂檔…」複選，或把多個檔案一起拖進視窗 |
| 改名、刪除 | `F2`、`Delete`，或按右鍵。刪除整首會連同底下的片段一起刪除 |
| 收藏舊專案的音樂 | 開啟專案後，按「收藏目前專案的音樂」 |

- 內容相同的音樂只會存一份；下載過的 YouTube 連結會直接使用素材庫裡的檔案，不再下載。
- 專案使用的是自己的一份副本，所以在素材庫編輯或刪除，不會影響目前或已經存檔的專案。
- 音樂以原始格式保存，不會再壓縮；影片檔只保留聲音。素材庫放在使用者的應用程式資料夾，清除快取不會動到，
  占用的空間可以在「⚙ 設定…」查看。

> YouTube 連結只接受 YouTube 網域，每次只下載一支影片的聲音。
> 請自行確認你有權使用該音樂，並遵守 [YouTube 服務條款](https://www.youtube.com/t/terms)。

### 4. 邊聽邊看

![即時預覽](docs/media/04-live-preview.gif)

按「▶ 播放」，右側預覽會跟著音樂換照片，效果、文字和淡入淡出也一起呈現。播放中修改設定會立刻反映。
**在畫面上點一下**就會暫停，並選到當時那張照片。照片播完而音樂還有剩時會回到編輯畫面，因為影片到那裡就結束了。

「▶ 播放」旁的音波圖示會跟著拍子跳動。改了「指定 BPM」但還沒重新分析時，會先照指定的速度跳，方便確認合不合。

### 5. 加上文字

![加上文字](docs/media/05-text.gif)

標題和拍攝日期可以各自設定字型、大小、粗體、顏色和位置，也可以直接在右側預覽上拖曳。
大小與位置以畫面比例記錄，更換解析度時構圖不變。
日期只使用相機寫進照片的拍攝時間；沒有這項資料的照片不顯示日期。

### 6. 輸出影片

![輸出影片](docs/media/06-export.gif)

- **▶ 預覽**：先試算整支影片並播放，不會留下檔案。解析度與成品相同（短邊超過 1080 時縮到 1080），只是編碼較快。
- **產生影片…**：選擇存檔位置後直接輸出。

進度視窗會顯示目前階段與剩餘時間，可以隨時取消。影片先寫到暫存檔，成功後才換成正式檔名，
所以取消或失敗都不會毀掉同名的舊影片。

---

## 功能細節

### 節奏模式

| 模式 | 說明 | 適合 |
|---|---|---|
| **拍點對齊** | 切點落在偵測到的拍點上，每段長度跟著演奏微幅浮動 | 大部分的音樂 |
| **固定節奏** | 每張等長：`60 ÷ BPM × 每張幾拍`，也可以直接輸入秒數 | 想要整齊的快切，或拍點不明顯時 |

- 速度抓成一半或兩倍時，用 **BPM ×2 / ÷2** 修正，或輸入「指定 BPM」再按「分析拍點」。
- 「略過前幾拍」可以避開前奏；「鋪滿整首」把拍點分配給所有照片。
- 音樂太短、有照片用不到時，會提示建議長度。

### 個別照片：停幾拍、暫時不輸出

選取一張或多張照片，在清單下方設定：

- **停 N 拍**：讓這幾張停得比較久或比較短。勾選「鋪滿整首」時總長固定，改為依比例分配。
- **不輸出**：不出現在影片裡，但照片和定位都保留。

### 節拍效果與音樂淡化

都可以個別開關，關閉後參數仍會保留。

- **節拍效果**：在拍點或換照片時放大主體、閃光，以及淡化或滑動轉場。
  為了避免造成對光敏感的觀眾不適，閃光每秒不到 3 次（參考 [WCAG 2.3.1](https://www.w3.org/WAI/WCAG22/Understanding/three-flashes-or-below-threshold.html)）。
- **音樂淡入淡出**：各自設定秒數。

### 解析度與清晰度

原圖的像素就是 100%。「成品中的主體位置與大小」下方會顯示目前這張與所有照片的縮放比例，有照片被縮小時會提示。

- **原始大小 100%**：讓目前這張以原圖像素呈現。
- **依原圖解析度**：構圖不變，把輸出畫布放大到沒有任何一張被縮小。

### 快速輸出與顯示卡編碼

「剪輯與輸出」最下方的兩個開關屬於這台電腦的偏好，不會存進專案。

- **快速輸出**：改用較快的編碼設定。
- **使用顯示卡編碼**：依序試 NVIDIA NVENC、AMD AMF、Intel Quick Sync、Vulkan，macOS 則是 VideoToolbox。
  程式不看顯示卡型號，而是實際試編一小段，成功才使用；輸出途中失敗會自動改用處理器重來。

以下數字來自 [`_test/bench_render.py`](_test/bench_render.py)：40 張合成照片、1080×1920、30 fps、40 秒，
在一台 8 核心處理器的 Windows 電腦上以 Vulkan 編碼測得。實際速度依電腦與素材而異，可以自行執行比較。

| | 標準 | 快速輸出 | 顯示卡 |
|---|---|---|---|
| 沒有效果 | 10.7 秒 / 27 MB | 5.3 秒 / 20 MB | 4.0 秒 / 20 MB |
| 節拍放大＋淡化 | 21.8 秒 / 40 MB | 10.1 秒 / 35 MB | 6.6 秒 / 34 MB |

> NVENC、AMF、Quick Sync 與 VideoToolbox 的參數已備好，但還沒有在 AMD、Intel 與 Mac 上實機測試。

### 專案檔

專案存成 `.mbproj`（JSON 文字檔），內容包含每張照片的定位、輸出設定、音樂片段與分析好的拍點，
開啟時不必重新偵測。存檔時預設會把素材**原封不動地複製**到旁邊的資料夾，原始檔案搬走或刪除後仍然可以編輯：

```
my-video.mbproj
my-video_assets/
    0001_photo_01.jpg
    0002_photo_02.jpg
    audio.wav       ← 實際使用的片段
    source.mp3      ← 完整的原始音源，之後可以重新選取
```

要把專案搬到別的電腦，請連同 `_assets` 資料夾一起複製。不想複製素材可以在設定裡關閉，
但原始檔案一移動，專案就會找不到素材。

**不會弄丟草稿**

- 標題列的 `*` 表示有變動還沒存。關閉程式、開新專案或開啟別的專案時會詢問是否儲存；
  如果這次已經輸出過影片，就直接自動存檔。
- 有未存的變動時，每分鐘自動備份一次。上次沒有正常結束的話，下次啟動會詢問是否還原。
- 復原與重做最多 100 步，一次拖曳算一步。

### 設定

左下角的「⚙ 設定…」：

- **輸出檔名**：`yyyy MM dd HH mm ss` 會換成時間，其他文字原樣保留。預設是 `yyyy_MM_dd_HH_mm`。
- **專案存檔時一併複製素材**：預設開啟。
- **顯示卡編碼**：查看檢查結果或重新檢查。
- **快取與暫存**：顯示影像快取、音訊快取、音樂素材庫，以及程式被強制關閉時留下的暫存檔各占多少空間。
  按「清除快取與殘留」會清掉快取和殘留，目前專案的音樂與素材庫不會動到。程式每次啟動也會自動檢查並清理殘留。

### 素材庫

分成「照片」和「[音樂](#音樂素材庫重複使用音樂)」兩個分頁。拖曳右緣可以調整寬度，按 `«` 或 `Ctrl+B` 收起。照片的檢視方式有詳細清單、精簡清單、小縮圖與大縮圖。

---

## 快捷鍵

| 主視窗 | | 音樂取樣視窗 | |
|---|---|---|---|
| `Ctrl+N` / `Ctrl+O` | 開新專案 / 開啟專案 | `Space` | 試聽選取範圍 |
| `Ctrl+S` / `Ctrl+Shift+S` | 儲存 / 另存新檔 | `Shift+Space` | 從播放游標開始試聽 |
| `Ctrl+Z` / `Ctrl+Y` | 復原 / 重做 | `I` / `O` | 把游標設為起點 / 終點 |
| `Ctrl+B` | 收起或展開素材庫 | 滾輪 | 放大或縮小時間軸 |
| `Ctrl+M` | 開啟音樂素材庫 | `Shift`＋拖曳 | 左右平移 |
| `Ctrl+1`～`Ctrl+4` | 照片檢視方式 | **音樂素材庫** | |
| `F3` / `F4` | 下一張需檢查的 / 沒問題 | `Enter` / `Space` | 使用片段 / 試聽 |
| | | `F2` / `Delete` | 重新命名 / 刪除 |

---

## 命令列

```powershell
python mirror_beat.py detect --images photos          # 偵測主體 -> circles.json + _debug/ 疊圖
python mirror_beat.py frames --size 1080x1920         # 等比對齊 -> frames/
python mirror_beat.py render --audio music.mp3 --fit --out out.mp4
python mirror_beat.py all --images photos --audio music.mp3 --out out.mp4
```

| 參數 | 說明 |
|---|---|
| `--size 1080x1920` | 輸出解析度 |
| `--mirror-frac 0.8` | 主體直徑佔畫面短邊的比例 |
| `--fill blur\|black\|edge` | 填不滿畫面時的補邊方式 |
| `--beats-per-image 2` | 每張停幾拍 |
| `--beat-offset 4` | 略過前幾個拍點 |
| `--fit` | 把拍點分配給所有照片，鋪滿整首 |
| `--fill-audio` | 最後一張撐到音樂結束 |
| `--bpm 128` | 手動指定速度 |
| `--uniform` | 固定節奏，每張等長 |
| `--step 0.5` | 搭配 `--uniform`，直接指定每張秒數 |

---

## 隱私與安全

- 照片、音樂和專案都只在你的電腦上處理。只有「從 YouTube…」和 Rust 版的安裝按鈕會連線到網路，而且要按下去才開始：

  | 按鈕 | 連到哪裡 | 說明 |
  |---|---|---|
  | 「從 YouTube…」的「下載」 | YouTube | 由 yt-dlp 取回這支影片的聲音，不使用你的 YouTube 帳號、瀏覽器 Cookie 或 yt-dlp 設定檔。下載失敗而且可能是一鍵安裝的 yt-dlp 太舊時，會先到 GitHub 更新再試一次 |
  | 「一鍵安裝」「更新」「安裝並下載」 | GitHub | 從[官方的發行頁](#影音元件一鍵安裝)下載 FFmpeg、yt-dlp 或 Deno，只告訴網站程式的名稱是 `MirrorBeat`，不附上你或作品的任何資料 |

- 開啟「從 YouTube…」視窗時會看一次剪貼簿，不是影片連結就丟掉。
- **分享專案前請留意**：`.mbproj` 會記錄素材的原始完整路徑，其中可能包含你的使用者名稱；
  `_assets` 裡的照片是原檔，保留了拍攝時間與地點等資訊。
- **開啟別人的專案時**，檔案內容一律當成不可信任的資料：
  - 只讀取照片與音訊格式的檔案，相對路徑不能跳出專案資料夾，數值都會檢查範圍。
  - 指向網路磁碟（`\\伺服器\…`）的路徑會被略過，避免 Windows 自動送出登入資訊。
    專案本身就放在同一台伺服器上時不受影響。
  - 清理素材時，只刪除檔名符合本程式命名規則的檔案。
- FFmpeg 只從安裝路徑或 `PATH` 尋找，不會執行目前資料夾裡的同名程式。FFmpeg 也只能讀取本機檔案。
- 一鍵安裝的檔案先核對 SHA-256，和官方公布的相同才會解開與執行。FFmpeg 固定使用測試過的版本，檢查碼寫在程式裡。
- Rust 版不會從啟動時所在的資料夾載入 DLL，也不會佔住那個資料夾；雙擊別人給的專案檔時，放在旁邊的 DLL 不會被執行。

相關測試在 [`_test/test_security.py`](_test/test_security.py)，Rust 版的專案檢查在 [`_test/test_rust_project.py`](_test/test_rust_project.py)。發現安全問題時，請用 [GitHub 的私下回報功能](../../security/advisories/new)，不要公開細節。

---

## 防毒軟體跳出警告

本程式的執行檔**沒有數位簽章**，剛打包出來時也沒有任何人用過，防毒軟體會因為「不認識」而提出警告。
這是信譽評分，不代表偵測到惡意程式。舊版的單一執行檔還會在每次啟動時解壓縮上百個檔案再執行，行為很像來路不明的安裝程式，更容易被攔下。

目前的作法：

| 原因 | 處理方式 |
|---|---|
| 啟動時自行解壓縮並執行 | 改為資料夾版，不再解壓縮 |
| 沒有版本與產品資訊 | 寫入版本資源 |
| 使用不需要的元件 | 移除用不到的模組與 DLL，不使用 UPX 壓縮 |
| 沒有數位簽章 | `build_exe.py --sign` 已支援，但需要自行取得憑證 |

在取得簽章以前，仍然可能看到 [Microsoft Defender SmartScreen](https://learn.microsoft.com/windows/security/operating-system-security/virus-and-threat-protection/microsoft-defender-smartscreen/) 或防毒軟體的提示。
每個發行版都由 [GitHub Actions](.github/workflows/release.yml) 從公開的原始碼打包，可以自行驗證下載的檔案：

```powershell
Get-FileHash MirrorBeat-<版本>-windows-amd64.zip          # 與 .sha256 檔的內容比對
gh attestation verify MirrorBeat-<版本>-windows-amd64.zip --repo AndyL1n/mirrorbeat
```

確定是誤判時，可以向廠商回報，
作法見[打包說明](docs/building.md#回報誤判)。**不建議關閉防毒軟體。**

---

## 開發

| 文件 | 內容 |
|---|---|
| [docs/how-it-works.md](docs/how-it-works.md) | 對齊、偵測、拍點與效能的作法 |
| [docs/building.md](docs/building.md) | 打包、簽章、發行與回報誤判 |
| [docs/rust-roadmap.md](docs/rust-roadmap.md) | Rust 改寫、雙平台驗收與 Windows 優先發行計畫 |
| [CHANGELOG.md](CHANGELOG.md) | 各版本的變動 |
| [AGENTS.md](AGENTS.md) | 給 AI 工具與貢獻者的專案規則，包含 commit 格式 |

### Rust 排程工具

改寫分支提供獨立的 Rust CLI，從已知拍點或固定節奏算出照片的起訖秒數。
建置需要 [Rust](https://www.rust-lang.org/tools/install) 1.90 以上和 C 編譯器。排程命令只需要數字參數，
對照測試另需現有 Python 專案的依賴。現行桌面介面仍由 Python 版本提供。

```sh
cargo test --locked
cargo build --release --locked
python _test/test_rust_parity.py
./target/release/mirrorbeat plan beats 4 2 0.5,1,1.5,2,2.5 --fit --fill-audio
./target/release/mirrorbeat plan uniform 4 2 --bpm 120 --holds 0,4
```

Windows 的排程工具位於 `target\release\mirrorbeat.exe`，可在 PowerShell 執行
`.\target\release\mirrorbeat.exe plan --help`。每行依序輸出起始與結束秒數，以 Tab 分隔。
正式桌面版以 Windows `MirrorBeat.exe` 資料夾版優先，macOS 暫緩。
工作項目見 [Rust 改寫計畫](docs/rust-roadmap.md)。

### Rust 桌面程式（測試版）

`desktop/` 是 Rust 版的 Windows 桌面程式，建置需要 Rust 1.95 以上：

```powershell
cargo build --workspace --release --locked
.\target\release\mirrorbeat-desktop.exe
```

Python 版的功能都已經移植，包含自動偵測、選取片段、即時預覽、音樂素材庫、YouTube 匯入、專案、當機復原與輸出。
目前還在驗收，正式發行的仍是 Python 版。

#### 影音元件一鍵安裝

讀取音樂和輸出影片要靠 FFmpeg，從 YouTube 匯入音樂還需要 yt-dlp 與 Deno。它們都是免費的開放原始碼程式，**不必自己安裝**：
第一次開啟程式時按「一鍵安裝」就會裝好 FFmpeg，其餘兩個在第一次從 YouTube 下載時一起裝好，都不必重新開啟程式。

| 元件 | 下載大小 | 裝好後 | 官方的發行頁 | 授權 |
|---|---|---|---|---|
| [FFmpeg](https://ffmpeg.org/) | 約 100 MB | 約 235 MB | [gyan.dev 的 9.1 版](https://github.com/GyanD/codexffmpeg/releases/tag/9.1)，列在 [FFmpeg 官網](https://ffmpeg.org/download.html#build-windows) | GPL-3.0 |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | 約 23 MB | 約 40 MB | [最新版](https://github.com/yt-dlp/yt-dlp/releases/latest) | GPL-3.0 |
| [Deno](https://deno.com/) | 約 42 MB | 約 97 MB | [最新版](https://github.com/denoland/deno/releases/latest) | MIT |

- 檔案放在 `%LOCALAPPDATA%\MirrorBeat\tools`，不需要系統管理員，不改 `PATH`，電腦上其他地方的版本也不會動到。
  不想留著時，關閉程式後刪掉這個資料夾就好；清除快取不會刪掉它們。
- 電腦上已經有的會直接使用，不會再詢問。「設定」的「影音元件」可以看到目前用的是哪一個，也能安裝、更新、
  用「指定位置…」換成自己的，或按「改回自動」交給程式決定。
- YouTube 常常改版，過一陣子舊的 yt-dlp 就不能用。由 MirrorBeat 安裝的會自動更新並再試一次；
  是電腦上原有的，會先詢問要不要改用最新版。
- 沒有裝好時會說明原因。這台電腦連不上 GitHub 的話，可以在別的電腦從上面的發行頁下載，整個壓縮檔解開後，
  按「指定位置…」選裡面的執行檔。Deno 不必指定，把 `deno.exe` 放在 `MirrorBeat.exe` 旁邊就會找到。

#### 和 Python 版不同的地方

介面與快捷鍵和上面的說明一致，另外：

- 在照片上按右鍵，可以重新偵測、標記沒問題、設為不輸出、在檔案總管中顯示或移除。
- 「▶ 預覽」從頭播放即時預覽，不必等整支影片先算完。
- 面板寬度、預覽高度與檢視方式記在這台電腦，不寫進專案檔；雙擊預覽下緣恢復自動高度。
- 還沒存檔的變動大約每分鐘自動備份一次。當機之後，下次啟動會詢問要還原、捨棄或稍後再說。
- 當機留下的暫存（包含寫到一半的影片）會在下次啟動時清掉。設定的「暫存與快取」會顯示可以清除多少，以及音樂素材庫占用的空間；
  清除時不會動到目前的作品、其他開著的視窗、專案與音樂素材庫。

**音樂素材庫和 Python 版是同一個**，兩邊存的音樂、片段與拍點都看得到，同時開著也不會蓋掉對方剛存的內容。
操作和[上面的說明](#音樂素材庫重複使用音樂)相同。匯入的音樂會先整首存進素材庫再選取片段，中途取消也會留著。
刪除目前專案正在使用的音樂時，程式會先替專案留一份完整的音源，之後仍然可以重新選取片段。

**專案檔和 Python 版共用同一種格式**，兩邊可以互相開啟，也能直接開啟舊版本存的專案。
選單「專案」和 `Ctrl+N`、`Ctrl+O`、`Ctrl+S`、`Ctrl+Shift+S` 的用法不變，關閉前同樣會詢問是否儲存。
存檔時只複製新加入的素材，`_assets` 裡已有的檔案不會改名或覆寫；新內容確實寫入之後，才清掉不再使用的素材。

**從 YouTube 匯入**先複製影片的連結，再按「從 YouTube…」，連結會自動填好。還缺少的[元件](#影音元件一鍵安裝)會列在下面，
按「安裝並下載」就一次完成；都裝好之後，按鈕是「下載」。自己安裝的 yt-dlp 要 2025.11.12 以上。
每次只下載一支影片的聲音，保留原本的編碼，播放清單、直播與超過 500 MB 的影片會被拒絕。
請確認你有權使用該音樂，並遵守 [YouTube 服務條款](https://www.youtube.com/t/terms)。

**打包成資料夾版**執行 `python build_rust.py`，會產生 `dist/MirrorBeat-rust/`、壓縮檔與它的 SHA-256，並收集第三方元件的授權全文，
見[打包說明](docs/building.md#rust-版)。`MirrorBeat.exe --selftest report.json` 用自動產生的素材檢查解碼、偵測、拍點、素材庫、專案、
輸出、取消、字型與顯示卡，過程不開視窗、不出聲，也不碰你的設定；必要項目失敗時以非 0 的結束碼結束。`--version` 印出版本。

### Rust 專案工具

```powershell
.\target\release\mirrorbeat.exe project-info my-video.mbproj
.\target\release\mirrorbeat.exe project-copy my-video.mbproj D:\Backup\my-video.mbproj
```

`project-info` 以 JSON 列出檢查過的專案內容，包含找不到的素材。`project-copy` 把專案連同照片與音樂另存成完整的一份，
適合備份或搬到別的電腦，不會覆寫已經存在的專案檔。兩者和桌面程式使用相同的讀寫程式，
見[專案對照測試](_test/test_rust_project.py)。

```powershell
.\target\release\mirrorbeat.exe render-project --encoder auto C:\Tools\ffmpeg.exe my-video.mbproj my-video.mp4
```

`render-project` 不開桌面程式就能輸出專案，規則和桌面版相同，也不會覆寫已經存在的檔案。`--fast` 是快速輸出，
`--encoder auto` 使用這台電腦能用的顯示卡編碼，不能用時改用處理器。
[整片輸出對照](_test/test_rust_effects.py)用兩個版本輸出同一批合成專案，逐格比較畫面、文字、聲音與 MP4：
沒有文字的畫格每個像素最多差 2（滿分 255），文字的字型、大小、粗細與位置都一致。

`library-info`、`library-add` 與 `library-clip` 可以列出音樂素材庫、存入整首音樂，以及剪出片段並分析拍點。
[素材庫對照](_test/test_rust_library.py)讓兩個版本輪流讀寫同一個資料夾，也同時寫入，確認內容一致、不會互相覆蓋。

```powershell
.\target\release\mirrorbeat.exe install-tools ffmpeg yt-dlp deno
```

`install-tools` 從官方的發行頁安裝 FFmpeg、yt-dlp 與 Deno，一次可以只裝其中幾個。下載後先核對 SHA-256 再解開，
確定能執行才換掉原本的版本；已經是最新的就不下載。檔案放在 `%LOCALAPPDATA%\MirrorBeat\tools`，和桌面版共用，
也可以用 `--folder` 指定別的位置。不需要系統管理員，不改 `PATH`，電腦上其他地方的版本也不會動到。
每行輸出名稱、版本、大小與執行檔的位置，適合寫進腳本。目前只支援 Windows。

### Rust 原始畫格輸出

`align-raw` 依來源畫格的主體圓心及半徑做等比對齊，並把單格 BGR24 寫到標準輸出。
`align-photo` 接受 JPEG、PNG、WebP、BMP、TIFF、HEIC 或 AVIF，依內容而不是副檔名辨識格式，套用 EXIF 方向並依內嵌 ICC 轉成 sRGB，再執行相同的對齊。
原本就是 sRGB 的照片不做轉換；描述檔損壞時沿用原始數值。
[像素對照測試](_test/test_rust_pixels.py) 確認結果與 Python 版相差不超過一階，100% 時逐點相同。
底圖可選模糊（`blur`，與 Python 版相差不超過兩階）、黑色（`black`）或延展邊緣（`edge`）。
指定圓心時，以套用方向後的影像為準。
參數及格式可用 `mirrorbeat --help` 查看。

`photo-info` 列出照片的尺寸與拍攝時間。沒有 EXIF 時間時改用檔案時間，最後一欄註明來源。

`detect` 找出每張照片的圓形主體，並以整組半徑的共識互相校正。每行依序是圓心 X、圓心 Y、半徑、信心與方法，
找不到時是 `none`。`detect-near` 在指定的位置附近尋找，和桌面版點選主體的功能相同。
兩者的結果都和 Python 版一致，見[偵測對照測試](_test/test_rust_detect.py)。

`render-stills` 接受多張照片與各自的主體圓形，依固定停留秒數串流寫成 MP4。
可在 FFmpeg 路徑前傳入 `--audio 音訊.wav` 加入本機 WAV 音軌。音訊較長時裁到影片結尾，
較短時用靜音補到片尾。省略時輸出無聲影片。
`analyse-wave` 可分析本機 WAV。第一行輸出 BPM 和音訊秒數，後續每行是一個拍點的秒數。
靜音輸入只輸出第一行。命令不會播放音訊。
在 `render-stills` 提供 `--audio WAV` 並把每張秒數改為 `beats`，即可用偵測的拍點安排照片。
拍點不足時會回報錯誤，並保留原本的輸出路徑狀態。
速度被估成半速或倍速時，兩個命令都可以在 FFmpeg 路徑前加上 `--bpm 數值` 指定正確速度。
[拍點對照測試](_test/test_rust_beats.py) 用合成音訊確認拍點與影片切點都和 Python 版相同。
目前使用邊緣延展背景，適合驗證照片解碼、對齊與影片輸出的串接。

`encode-raw` 將連續且尺寸相同的 BGR24 畫格編碼為無聲 H.264 MP4，色彩標記為 BT.709。
請傳入支援 libx264 的 FFmpeg 絕對路徑、完整畫格檔與新的輸出路徑。寬高須為正偶數。

```powershell
.\target\release\mirrorbeat.exe encode-raw C:\Tools\ffmpeg.exe frames.bgr output.mp4 1080 1920 30
```

輸出資料夾需位於支援硬連結的本機檔案系統（例如 NTFS）。編碼成功後才會交付指定檔案，
並保護已存在的輸出。可用 [輸出測試](_test/test_rust_encode.py) 驗證片長與色彩標記。

### 檔案

| 檔案 | 用途 |
|---|---|
| [`gui.py`](gui.py) | 圖形介面（程式進入點） |
| [`panels.py`](panels.py) | 效果、淡化、文字的設定介面 |
| [`trimdialog.py`](trimdialog.py) | 音樂取樣視窗 |
| [`musicpanel.py`](musicpanel.py) / [`musiclib.py`](musiclib.py) | 音樂素材庫的介面 / 資料與檔案 |
| [`msgbox.py`](msgbox.py) | 只顯示純文字的訊息視窗 |
| [`live.py`](live.py) | 播放音樂時的即時預覽 |
| [`pipeline.py`](pipeline.py) | 偵測、對齊、切段、組片的共用核心 |
| [`beats.py`](beats.py) | 拍點偵測 |
| [`fx.py`](fx.py) / [`overlay.py`](overlay.py) | 節拍效果 / 標題與日期文字 |
| [`encoders.py`](encoders.py) | 顯示卡編碼器的偵測與參數 |
| [`audiolib.py`](audiolib.py) | YouTube 下載、波形取樣、區間擷取 |
| [`project.py`](project.py) | 專案檔讀寫、檢查與素材保存 |
| [`housekeeping.py`](housekeeping.py) | 暫存清理與當機備份 |
| [`mirror_beat.py`](mirror_beat.py) | 命令列介面 |
| [`version.py`](version.py) | 版本號碼 |
| [`build_exe.py`](build_exe.py) / [`make_icon.py`](make_icon.py) | 打包 / 產生程式圖示 |
| [`docs/make_media.py`](docs/make_media.py) | 產生本頁的圖片與動圖 |
| [`make_test_assets.py`](make_test_assets.py) | 產生測試素材 |

### 測試

測試不會動到你的設定與專案，也不會播放聲音或顯示視窗。每次推送與 pull request 都會在 Windows 與 Linux 上[自動執行](.github/workflows/tests.yml)。

```powershell
python make_test_assets.py          # 第一次先產生素材
python _test/test_features.py       # 編碼器、效果、文字、即時預覽、當機復原、暫存清理
python _test/test_security.py       # 不可信任的專案檔、媒體、網址與暫存檔
python _test/test_gui.py            # 圖形介面端對端流程
python _test/test_trim.py           # 音樂取樣視窗
python _test/test_music.py          # 音樂素材庫
python _test/test_drag.py           # 素材庫拖曳排序
python _test/test_beats.py          # 拍點準確度（與 librosa 對照，需另外安裝）
```

執行檔可以自我檢查：`MirrorBeat.exe --selftest report.json` 會產生素材、跑完整個流程，再把結果寫成 JSON。

### 使用的專案

[PySide6](https://doc.qt.io/qtforpython-6/)・[OpenCV](https://opencv.org/)・[NumPy](https://numpy.org/)・[Pillow](https://python-pillow.org/)・[pillow-heif](https://github.com/bigcat88/pillow_heif)・[FFmpeg](https://ffmpeg.org/)・[yt-dlp](https://github.com/yt-dlp/yt-dlp)・[curl_cffi](https://github.com/lexiforest/curl_cffi)・[PyInstaller](https://pyinstaller.org/)

### 授權

原始碼採用 [MIT 授權](LICENSE)。打包好的執行檔另外包含採用其他授權的元件，整包依 GNU GPL 第 3 版散布，
詳見[第三方元件](THIRD_PARTY_NOTICES.md)。Rust 版沒有使用 GPL 或 LGPL 的套件，不受這個限制。
