# MirrorBeat

把一疊「主體是圓形」的照片（例如對著凸面鏡的自拍）自動對齊大小與位置，再依音樂拍點剪成影片。
照片、影片、標題和音樂都放在多軌時間軸上，像一般的剪輯軟體一樣拖曳編輯。

![MirrorBeat 主畫面](docs/media/overview.png)

| 成品示意 | 特色 |
|---|---|
| ![成品示意](docs/media/result.gif) | <ul><li>自動找出每張照片的圓形主體，等比對齊，絕不變形</li><li>自動分析拍點，切換點落在拍子上</li><li>多軌時間軸：影片、子畫面、標題與好幾首音樂一起編輯</li><li>按下播放就能即時預覽，不必先輸出</li><li>節拍放大、閃光、轉場、標題與拍攝日期</li><li>可使用顯示卡編碼，不支援時自動改用處理器</li><li>音樂素材庫：匯入過的音樂和剪好的片段都能重複使用</li><li>當機後可以還原，專案連同素材一起保存</li></ul> |

> 本頁的照片、音樂與文字全部由[程式](scripts/make_media.py)產生，不含任何真人或實際素材。

## 目錄

- [安裝](#安裝)：[影音元件](#影音元件一鍵安裝)・[更新](#更新)
- [操作教學](#操作教學)：[加入素材](#1-加入照片與影片)・[調整主體](#2-調整主體位置)・[音樂](#3-選擇音樂片段)・[YouTube](#從-youtube-匯入)・[音樂素材庫](#音樂素材庫重複使用音樂)・[時間軸](#4-在時間軸上剪輯)・[預覽](#5-邊聽邊看)・[文字](#6-加上文字)・[輸出](#7-輸出影片)
- [功能細節](#功能細節)：[節奏](#節奏模式)・[個別照片](#個別照片停幾拍暫時不輸出)・[效果](#節拍效果與音樂淡化)・[清晰度](#解析度與清晰度)・[快速輸出](#快速輸出與顯示卡編碼)・[專案檔](#專案檔)・[設定](#設定)
- [快捷鍵](#快捷鍵)
- [命令列](#命令列)
- [隱私與安全](#隱私與安全)
- [防毒軟體跳出警告](#防毒軟體跳出警告)
- [開發](#開發)・[授權](#授權)

---

## 安裝

需要 64 位元的 Windows，目前只在 Windows 11 上測試過。macOS 與 Linux 暫時沒有提供。

1. 到 [Releases](../../releases/latest) 下載 `MirrorBeat-<版本>-windows-x64.zip`，把整個資料夾解壓縮到喜歡的位置。
2. 執行 `MirrorBeat.exe`。不必安裝，也不需要另外準備執行環境。Windows 跳出警告時，見[防毒軟體跳出警告](#防毒軟體跳出警告)。
3. 程式第一次開啟時會詢問要不要安裝 FFmpeg，按「一鍵安裝」就可以開始使用。電腦上已經有 FFmpeg 就不會詢問。

### 影音元件一鍵安裝

讀取音樂和輸出影片要靠 FFmpeg，從 YouTube 匯入音樂還需要 yt-dlp 與 Deno。它們是各自獨立的免費開放原始碼程式，沒有包在 MirrorBeat 裡，
但**不必自己安裝**：FFmpeg 在第一次開啟時裝好，其餘兩個在第一次從 YouTube 下載時一起裝好，都不必重新開啟程式。

| 元件 | 下載大小 | 裝好後 | 官方的發行頁 | 授權 |
|---|---|---|---|---|
| [FFmpeg](https://ffmpeg.org/) | 約 100 MB | 約 235 MB | [gyan.dev 的 9.1 版](https://github.com/GyanD/codexffmpeg/releases/tag/9.1)，列在 [FFmpeg 官網](https://ffmpeg.org/download.html#build-windows) | GPL-3.0 |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | 約 23 MB | 約 40 MB | [最新版](https://github.com/yt-dlp/yt-dlp/releases/latest) | GPL-3.0 |
| [Deno](https://deno.com/) | 約 42 MB | 約 97 MB | [最新版](https://github.com/denoland/deno/releases/latest) | MIT |

- 檔案放在 `%LOCALAPPDATA%\MirrorBeat\tools`，不需要系統管理員，不改 `PATH`，電腦上其他地方的版本也不會動到。
  不想留著時，關閉程式後刪掉這個資料夾就好；清除快取不會刪掉它們。
- 電腦上已經有的會直接使用。[設定](#設定)的「影音元件」可以看到目前用的是哪一個，也能安裝、更新或換成自己的。
- YouTube 常常改版，過一陣子舊的 yt-dlp 就不能用。由 MirrorBeat 安裝的會自動更新並再試一次；
  是電腦上原有的，會先詢問要不要改用最新版。自己安裝的 yt-dlp 要 2025.11.12 以上。
- 沒有裝好時會說明原因。這台電腦連不上 GitHub 的話，可以在別的電腦從上面的發行頁下載，把整個壓縮檔解開後，
  按「指定位置…」選裡面的執行檔。Deno 不必指定，把 `deno.exe` 放在 `MirrorBeat.exe` 旁邊就會找到。

### 更新

把新版解壓縮到**新的**資料夾，再刪掉舊的那個。設定、專案和音樂素材庫都不在程式的資料夾裡，不會受影響。各版本的變動見[更新紀錄](CHANGELOG.md)。

從 1.1 版更新時：

- 專案檔、音樂素材庫與當機備份都直接沿用。新版存的專案不能再用 1.1 版開啟，還要用舊版的話請另存新檔。
- 「設定」裡的偏好會回到預設值，需要重新設定一次。
- 原本安裝的 FFmpeg 會自動找到。yt-dlp 不再包在程式裡，第一次從 YouTube 下載時會詢問要不要安裝。
- 新版沒有 `_internal` 資料夾，舊資料夾可以整個刪除。

---

## 操作教學

### 1. 加入照片與影片

![加入照片與影片](docs/media/01-add-photos.gif)

1. 把照片、影片或資料夾拖進視窗，或按「加入照片與影片…」。素材會依拍攝時間排在主畫面，並自動偵測圓形主體。
2. 在時間軸或左側的清單上拖曳，就能調整順序。
3. 標示 `⚠` 的是信心偏低的素材。用清單上方的按鈕處理：**需檢查 N 張**只列出這些，**下一張**（`F3`）跳到下一張要檢查的，
   **✓ 沒問題**（`F4`）標記後自動跳下一張。

支援 JPEG、PNG、WebP、BMP、TIFF、HEIC、AVIF 照片，以及 MP4、MOV、M4V、MKV、WebM、AVI 影片。
有檔案讀不出來時會說明原因，其他的照樣加入。

影片裡找不到圓形主體時，會整張放進畫面，之後可以在「剪輯」分頁改成對齊主體。影片原本的聲音預設是關閉的，勾選「播放影片原本的聲音」就會打開。

### 2. 調整主體位置

![調整主體位置](docs/media/02-align.gif)

- **左邊是原圖**：在紅色圓圈內拖曳可以移動，在圓周上拖曳或用滾輪可以縮放。
- **右邊是成品**：青色虛線圓是主體在影片裡的位置與大小，操作方式相同，所有照片都會對齊到這裡。
- 靠近畫面中線時會自動吸住，按住 `Alt` 可以暫時不吸。「置中 X」只調左右，「置中 Y」只調上下。
- 背景太雜而抓錯時，按「點選主體位置」，再到左圖點一下主體中心。

拖曳預覽和時間軸之間的邊緣可以調整高度，拖曳兩個預覽中間的分隔可以調整比例，雙擊就恢復自動。原圖也可以收起來，讓成品更大。

### 3. 選擇音樂片段

![選擇音樂片段](docs/media/03-music.gif)

1. 按「音樂檔…」選擇檔案，或直接把檔案拖進視窗。影片檔也可以，只會使用它的聲音。
2. 在波形上拖曳選出片段。拖兩側可以微調，在選取區內拖曳可以整段平移。
3. 滑鼠滾輪放大或縮小時間軸，最細可以到 0.25 秒滿版；按住 `Shift` 或滑鼠中鍵拖曳可以左右平移。
4. 勾選「固定長度」後，選取範圍會鎖定為剛好放完所有照片的長度，只需要決定從哪裡開始。

之後想換段落，按「音樂」分頁的「重新選取片段…」，會用同一個音源並帶回上次的起訖點，選好的段落另存成新的片段。

#### 從 YouTube 匯入

先複製影片的連結，再按「從 YouTube…」，連結會自動填好。按「下載」後會取回這支影片的聲音，接著一樣選取片段。
第一次使用時，還缺少的[元件](#影音元件一鍵安裝)會列在下面，按鈕是「安裝並下載」，按一次就全部完成。

- 只接受 YouTube 的連結，每次下載一支影片。播放清單、直播與超過 500 MB 的影片會被拒絕。
- 聲音保留原本的編碼，不會再壓縮一次。下載過的影片會直接使用素材庫裡的檔案，不再下載。

> 請自行確認你有權使用該音樂，並遵守 [YouTube 服務條款](https://www.youtube.com/t/terms)。

#### 音樂素材庫：重複使用音樂

![音樂素材庫](docs/media/07-library.gif)

匯入的音樂會自動存進左側的「音樂素材庫」分頁（`Ctrl+M`），選取片段時按取消也會留著。
上層是**完整的原始音樂**，下層是從它剪出來的**片段**，一首歌可以有很多個片段，每個專案都能使用。

| 想做的事 | 作法 |
|---|---|
| 放到時間軸 | 把歌曲或片段拖到音樂軌，或按「加到時間軸」放在播放頭的位置 |
| 換掉主要的音樂 | 雙擊片段，或按「使用這段」。分析過的拍點會記住，不必重新分析 |
| 再剪一段 | 雙擊歌名，或按「新增片段…」 |
| 調整片段 | 按「編輯片段…」。預設覆蓋原本的片段，取消勾選「覆蓋原本的片段」就會另存一份 |
| 只收藏、先不用 | 在選取片段的視窗按「只存到素材庫」 |
| 一次加入很多首 | 按「加入音樂檔…」複選，或把多個檔案一起拖進視窗 |
| 改名、刪除 | `F2`、`Delete`，或按右鍵。刪除整首會連同底下的片段一起刪除 |
| 收藏舊專案的音樂 | 開啟專案後，按「＋ 收藏目前專案的音樂」 |

- 內容相同的音樂只會存一份。
- 專案使用的是自己的一份副本，所以在素材庫編輯或刪除，不會影響目前或已經存檔的專案。
- 音樂以原始格式保存，不會再壓縮；影片檔只保留聲音。清除快取不會動到素材庫，占用的空間可以在「設定」查看。

### 4. 在時間軸上剪輯

![在時間軸上剪輯](docs/media/08-timeline.gif)

| 軌道 | 內容 |
|---|---|
| **文字** | 標題，可以設定從什麼時候顯示到什麼時候 |
| **子畫面** | 疊在主畫面上的照片或影片，可以有好幾條，上面的蓋住下面的 |
| **主畫面** | 依序播放的照片與影片，預設跟著音樂的拍點切換 |
| **音樂** | 可以有好幾條，時間重疊的音樂會混在一起 |

| 想做的事 | 作法 |
|---|---|
| 搬動、換順序 | 拖曳片段。時間重疊時會自動放到另一條軌道 |
| 裁切、拉長 | 拖曳片段的兩端。主畫面一次改一拍，按住 `Alt` 就不對拍，改成自訂的秒數 |
| 分割 | 選取片段，把播放頭移到要切的地方，按 `S` |
| 疊成子畫面 | 把主畫面的片段拖到上面的子畫面軌，按住 `Ctrl` 會兩邊都保留。再到右側的成品上拖曳位置、拉四個角縮放 |
| 淡入、淡出 | 選取音樂後，拖曳左上角與右上角的圓點 |
| 靜音 | 按軌道名稱旁的喇叭 |
| 縮放時間軸 | 在軌道上轉動滾輪，按 `\` 顯示整條 |

- 拖曳時會吸住拍點、切點、播放頭和其他片段的邊緣，按 `N` 開關，按住 `Alt` 暫時不吸，拖到一半按 `Esc` 就取消。
- 照片跟著哪一首歌的拍點換，由那首歌的「照片跟著這首的節拍」決定。短的音效加進來時預設不影響切點。
- 右側的面板會跟著選取的片段，顯示可以調整的項目。

### 5. 邊聽邊看

![即時預覽](docs/media/04-live-preview.gif)

按 `Space` 播放，右側預覽會跟著音樂換畫面，影片、子畫面、效果、文字和淡入淡出也一起呈現。播放中修改設定會立刻反映。
在時間軸上點一下或拉動播放頭，就能看任何一刻的畫面。

BPM 旁的音波圖示會跟著拍子跳動。改了「指定 BPM」但還沒重新分析時，會先照指定的速度跳，方便確認合不合。

### 6. 加上文字

![加上文字](docs/media/05-text.gif)

按文字軌的「＋」或 `T`，會在播放頭的位置加入標題，直接打字就好。標題可以有很多個，在軌道上決定出現的時間，在右側預覽上拖曳位置。
標題和拍攝日期可以各自設定字型、大小、粗體和顏色。大小與位置以畫面比例記錄，更換解析度時構圖不變。
日期只使用相機寫進檔案的拍攝時間；沒有這項資料的不顯示日期。

### 7. 輸出影片

![輸出影片](docs/media/06-export.gif)

按右上角的「輸出影片」（`Ctrl+E`），選擇存檔位置後就會開始，成品是 MP4。

進度視窗會顯示目前階段、已用時間與剩餘時間，可以隨時取消。影片先寫到暫存檔，成功後才換成正式檔名，
所以取消或失敗都不會毀掉同名的舊影片。

---

## 功能細節

### 節奏模式

| 模式 | 說明 | 適合 |
|---|---|---|
| **拍點對齊** | 切點落在偵測到的拍點上，每段長度跟著演奏微幅浮動 | 大部分的音樂 |
| **固定節奏** | 每張照片與每段影片都等長：`60 ÷ BPM × 每張幾拍`，也可以直接輸入秒數 | 想要整齊的快切，或拍點不明顯時 |

- 切換到「固定節奏」時，已經調整過的長度會取消。之後仍可單獨調整某一段，按「全部改成等長」就會改回來；比較短的影片只能放到播完。
- 速度抓成一半或兩倍時，用 **BPM ×2 / ÷2** 修正，或輸入「指定 BPM」再按「分析拍點」。
- 「略過前幾拍」可以避開前奏；「鋪滿整首」把拍點分配給所有照片；「最後一張撐到結尾」讓影片和音樂一起結束。
- 音樂太短、有照片用不到時，會提示建議長度。

### 個別照片：停幾拍、暫時不輸出

選取一張或多張，在右側的「剪輯」分頁設定：

- **長度**：停幾拍，或勾選「自訂秒數」。勾選「鋪滿整首」時總長固定，改為依比例分配。
- **不輸出**：不出現在影片裡，但照片和定位都保留。

在照片上按右鍵，可以重新偵測、標記沒問題、設為不輸出、在檔案總管中顯示或移除。

### 節拍效果與音樂淡化

都可以個別開關，關閉後參數仍會保留。

- **節拍動態效果**：在每一拍或換照片時放大主體、閃光，以及淡化或滑動轉場。
  為了避免造成對光敏感的觀眾不適，閃光每秒不到 3 次（參考 [WCAG 2.3.1](https://www.w3.org/WAI/WCAG22/Understanding/three-flashes-or-below-threshold.html)）。
- **音樂淡入淡出**：可以設定整支影片的，也可以每段音樂各自設定。

### 解析度與清晰度

原圖的像素就是 100%。「成品中的主體位置與大小」下方會顯示目前這張與所有照片的縮放比例，有照片被縮小時會提示。

- **原始大小 100%**：讓目前這張以原圖像素呈現。
- **依原圖解析度**：構圖不變，把輸出畫布放大到沒有任何一張被縮小，寬高最多 7680。
- **補邊**：照片填不滿畫面的地方，可以用模糊底圖、黑邊或邊緣延伸。

### 快速輸出與顯示卡編碼

「畫面」分頁最下方的兩個開關屬於這台電腦的偏好，不會存進專案。

- **快速輸出**：改用較快的編碼設定，畫質略低一點點。
- **使用顯示卡編碼**：依序試 NVIDIA NVENC、AMD AMF、Intel Quick Sync、Vulkan。
  程式不看顯示卡型號，而是實際試編一小段，成功才使用；輸出途中失敗會自動改用處理器重來。

實際速度依電腦與素材而異，可以用 [`bench_render.py`](python/tests/bench_render.py) 自行測量比較。

> NVENC、AMF 與 Quick Sync 的參數已備好，但還沒有在這些顯示卡上實機測試。

### 專案檔

專案存成 `.mbproj`（JSON 文字檔），內容包含時間軸上的每個片段、主體的定位、輸出設定與分析好的拍點，
開啟時不必重新偵測。把專案檔拖進視窗，或拖到 `MirrorBeat.exe` 上，也可以開啟。存檔時預設會把素材**原封不動地複製**到旁邊的資料夾，原始檔案搬走或刪除後仍然可以編輯：

```
my-video.mbproj
my-video_assets/
    0001_photo_01.jpg
    0002_photo_02.jpg
    0003_song.mp3   ← 完整的原始音樂，之後可以重新選取
```

要把專案搬到別的電腦，請連同 `_assets` 資料夾一起複製。不想複製素材可以在設定裡關閉，
但原始檔案一移動，專案就會找不到素材。

**不會弄丟草稿**

- 標題列的 `*` 表示有變動還沒存。關閉程式、開新專案或開啟別的專案時會詢問是否儲存；
  如果這次已經輸出過影片，就直接自動存檔。
- 有未存的變動時，每分鐘自動備份一次。上次沒有正常結束的話，下次啟動會詢問要還原、捨棄或稍後再說。
- 復原與重做最多 100 步，一次拖曳算一步，每按一次分割、移除、加入標題或「沒問題」的快捷鍵也各算一步。

### 設定

右上角的齒輪：

- **輸出檔名**：`yyyy MM dd HH mm ss` 會換成時間，其他文字原樣保留。預設是 `yyyy_MM_dd_HH_mm`，儲存專案時的預設檔名也用同一個格式。
- **專案存檔**：是否把照片與音樂一起複製到專案旁邊，預設開啟。
- **顯示卡編碼**：查看檢查結果或重新檢查。
- **影音元件**：查看 [FFmpeg、yt-dlp 與 Deno](#影音元件一鍵安裝) 目前使用哪一個，安裝或更新，用「指定位置…」換成自己的，或按「改回自動」交給程式決定。
- **暫存與快取**：顯示可以清除多少，以及音樂素材庫占用的空間。清除時不會動到目前的作品、其他開著的視窗、專案與音樂素材庫。
  程式每次啟動也會自動清掉當機留下的暫存。

兩側的面板可以拖曳邊緣調整寬度，按 `«`、`»` 或 `Ctrl+B`、`Ctrl+I` 收起。「工具 → 工作紀錄…」可以看剛才做過的事。照片有詳細清單、精簡清單、小縮圖與大縮圖四種檢視方式。
這些偏好記在這台電腦，不會寫進專案檔。

---

## 快捷鍵

| 主視窗 | | 時間軸 | |
|---|---|---|---|
| `Ctrl+N` / `Ctrl+O` | 開新專案 / 開啟專案 | `Space` | 播放 / 暫停 |
| `Ctrl+S` / `Ctrl+Shift+S` | 儲存 / 另存新檔 | `S` / `Delete` | 在播放頭分割 / 移除 |
| `Ctrl+E` | 輸出影片 | `T` | 加入標題 |
| `Ctrl+Z` / `Ctrl+Y` | 復原 / 重做 | `N` / 按住 `Alt` | 開關吸附 / 暫時不吸 |
| `Ctrl+B` / `Ctrl+I` | 收起或展開左側 / 右側面板 | `←` `→` | 移動一格，加 `Shift` 一次一拍 |
| `Ctrl+M` | 音樂素材庫 | `Home` / `End` | 開頭 / 結尾 |
| `Ctrl+1`～`Ctrl+4` | 清單檢視方式 | `+` `-` / `\` | 縮放 / 顯示整條 |
| `F3` / `F4` | 下一張需檢查的 / 沒問題 | 滾輪 | 放大或縮小時間軸 |

| 選取音樂片段 | | 音樂素材庫 | |
|---|---|---|---|
| `Space` / `Shift+Space` | 試聽選取範圍 / 從游標開始 | `Enter` / `Space` | 使用片段 / 試聽 |
| `I` / `O` | 把游標設為起點 / 終點 | `F2` / `Delete` | 重新命名 / 刪除 |
| `Enter` / `Esc` | 使用這段 / 取消 | | |
| 滾輪 / `Shift`＋拖曳 | 縮放 / 左右平移 | | |

左側清單或時間軸的上緣有一條黃線，表示方向鍵、`Home`、`End`、`Ctrl+A` 和 `Delete` 現在用在哪一邊；點哪一邊、把東西拖到哪一邊，
就換到哪一邊。照片排成一欄時，`←` `→` 仍然移動播放頭。左側面板收起來時，按鍵都給時間軸。

正在輸入文字或數字時，`F3`、`F4` 和不搭配 `Ctrl` 的按鍵都留給輸入框，按 `Enter` 或 `Esc` 離開後才有作用。`Ctrl+Z` 仍然復原整個專案，
只有在音樂素材庫的搜尋欄和改名時，復原的是正在打的字。

按住 `Shift` 點選會選取一整段，按住 `Ctrl` 可以逐張加選。

---

## 命令列

`mirrorbeat.exe` 可以不開視窗就完成同樣的工作，適合放進批次檔。它沒有放在發行的壓縮檔裡，需要[從原始碼建置](#從原始碼建置)。

```powershell
# 安裝 FFmpeg，已經在視窗裡裝好就不會再下載
mirrorbeat.exe install-tools ffmpeg

# 把存好的專案輸出成影片，規則和視窗裡的「輸出影片」相同，不會覆寫已經存在的檔案
mirrorbeat.exe render-project "$env:LOCALAPPDATA\MirrorBeat\tools\ffmpeg\ffmpeg.exe" my-video.mbproj my-video.mp4

# 列出專案內容，包含找不到的素材
mirrorbeat.exe project-info my-video.mbproj

# 把專案連同照片與音樂另存成完整的一份，適合備份或搬到別的電腦
mirrorbeat.exe project-copy my-video.mbproj D:\Backup\my-video.mbproj
```

FFmpeg 要寫完整路徑，使用電腦上原有的時，用 `(Get-Command ffmpeg).Source` 可以查到。`render-project` 加上 `--fast` 就是快速輸出，加上 `--encoder auto` 會使用這台電腦能用的顯示卡編碼，不能用時改用處理器。

| 命令 | 用途 |
|---|---|
| `render-project`、`project-info`、`project-copy` | 輸出、檢查與複製專案 |
| `install-tools` | 安裝或更新 `ffmpeg`、`yt-dlp` 與 `deno`，可以一次寫好幾個。放在和桌面程式相同的位置，或用 `--folder` 指定。只支援 Windows |
| `library-info`、`library-add`、`library-clip` | 列出音樂素材庫、存入整首音樂、剪出片段並分析拍點 |
| `photo-info`、`detect`、`detect-near` | 照片的尺寸與拍攝時間、自動找出圓形主體、在指定的位置附近尋找 |
| `analyse-wave` | 分析 WAV 的速度與每一個拍點 |
| `render-stills` | 不用專案檔，直接把指定的照片與主體圓形依秒數或拍點輸出成影片 |
| `plan` | 只計算每張照片的起訖時間 |
| `backups`、`restore-backup`、`leftovers` | 列出或還原當機前的備份、清理殘留的暫存 |
| `align-photo`、`align-raw`、`encode-raw`、`project-frames` | 輸出或編碼原始畫格，用來檢查畫質 |

完整的參數用 `mirrorbeat.exe --help` 查看。

桌面程式也有兩個選項：`MirrorBeat.exe --version` 印出版本，`MirrorBeat.exe --selftest report.json`
用自動產生的素材[檢查這台電腦能不能正常使用](docs/building.md#自檢與結束碼)，過程不開視窗、不出聲，也不碰你的設定。

---

## 隱私與安全

- 照片、音樂和專案都只在你的電腦上處理。只有下面的按鈕，以及它們失敗後的「再試一次」會連線到網路，而且要按下去才開始：

  | 按鈕 | 連到哪裡 | 說明 |
  |---|---|---|
  | 「從 YouTube…」的「下載」 | YouTube | 由 yt-dlp 取回這支影片的聲音，不使用你的 YouTube 帳號、瀏覽器 Cookie 或 yt-dlp 設定檔。下載失敗而且可能是 MirrorBeat 安裝的 yt-dlp 太舊時，會先到 GitHub 更新再試一次 |
  | 「一鍵安裝」「更新」「安裝並下載」 | GitHub | 從[官方的發行頁](#影音元件一鍵安裝)下載 FFmpeg、yt-dlp 或 Deno，只告訴網站程式的名稱是 `MirrorBeat`，不附上你或作品的任何資料。「安裝並下載」裝好後會接著連到 YouTube |

- 開啟「從 YouTube…」視窗時會看一次剪貼簿，不是影片連結就丟掉。
- **分享專案前請留意**：`.mbproj` 會記錄素材的原始完整路徑，其中可能包含你的使用者名稱；
  `_assets` 裡的照片是原檔，保留了拍攝時間與地點等資訊。
- **開啟別人的專案時**，檔案內容一律當成不可信任的資料：
  - 只讀取照片、影片與音訊格式的檔案，相對路徑不能跳出專案資料夾，數值都會檢查範圍。
  - 指向網路磁碟（`\\伺服器\…`）的路徑會被略過，避免 Windows 自動送出登入資訊。
    專案本身就放在同一台伺服器上時不受影響。
  - 清理素材時，只刪除檔名符合本程式命名規則的檔案。
  - 放在專案旁邊的 DLL 和同名程式不會被載入或執行。
- 一鍵安裝的檔案先核對 SHA-256，和官方公布的相同才會解開與執行。FFmpeg 固定使用測試過的版本，檢查碼寫在程式裡。
- FFmpeg 只從 MirrorBeat 自己的資料夾、程式旁邊、`PATH` 與 WinGet 的安裝位置尋找，不會執行目前資料夾裡的同名程式。它只能讀取本機檔案。

設定、音樂素材庫、還沒存檔的備份與一鍵安裝的程式都放在 `%LOCALAPPDATA%\MirrorBeat`。要完全移除 MirrorBeat，刪掉程式的資料夾和這個資料夾就好；
音樂素材庫也會一起刪除，專案檔則不受影響。

發現安全問題時，請用 [GitHub 的私下回報功能](../../security/advisories/new)，不要公開細節。

---

## 防毒軟體跳出警告

執行檔**沒有數位簽章**，剛發行時也還沒有多少人用過，防毒軟體會因為「不認識」而提出警告。
這是信譽評分，不代表偵測到惡意程式。有些防毒軟體會先檢查新的程式，第一次啟動被擋住時，等幾秒再開一次。

目前的作法：

| 可能引起警告的原因 | 處理方式 |
|---|---|
| 啟動時自行解壓縮並執行 | 不這麼做。執行檔就是程式本身 |
| 沒有版本與產品資訊 | 寫入版本資源 |
| 附帶用不到的元件 | 只有一個執行檔，除了 Windows 內建的 DLL 不需要別的 |
| 沒有數位簽章 | 還沒有取得[憑證](docs/building.md#程式碼簽章) |

在取得簽章以前，仍然可能看到 [Microsoft Defender SmartScreen](https://learn.microsoft.com/windows/security/operating-system-security/virus-and-threat-protection/microsoft-defender-smartscreen/) 或防毒軟體的提示。
每個發行版都由 [GitHub Actions](.github/workflows/release.yml) 從公開的原始碼打包，可以自行驗證下載的檔案：

```powershell
Get-FileHash MirrorBeat-<版本>-windows-x64.zip          # 與 .sha256 檔的內容比對
gh attestation verify MirrorBeat-<版本>-windows-x64.zip --repo AndyL1n/mirrorbeat
```

有些防毒軟體會保護文件或特定的資料夾，不讓還不認識的程式寫入。輸出影片等了很久才失敗時，先看防毒軟體的通知，
確認是它擋下剛安裝的 FFmpeg 或 MirrorBeat，再從它的設定允許，或把影片存到別的資料夾。

確定是誤判時，可以向廠商回報，作法見[打包說明](docs/building.md#回報誤判)。**不建議關閉防毒軟體。**

### Code signing policy

程式簽章的規則，以及誰能核准，見 [Code signing policy](docs/code-signing-policy.md)。

---

## 開發

| 文件 | 內容 |
|---|---|
| [docs/how-it-works.md](docs/how-it-works.md) | 對齊、偵測、拍點與效能的作法 |
| [docs/building.md](docs/building.md) | 打包、自檢、簽章、發行與回報誤判 |
| [docs/status.md](docs/status.md) | 驗證過什麼、還沒驗證什麼、已知的限制、量測，以及 macOS 版的計畫 |
| [CHANGELOG.md](CHANGELOG.md) | 各版本的變動 |
| [AGENTS.md](AGENTS.md) | 給 AI 工具與貢獻者的專案規則，包含 commit 格式 |

### 從原始碼建置

需要 [Rust](https://www.rust-lang.org/tools/install) 1.95 以上和 [C 編譯器](docs/building.md#需要的工具)。

```powershell
cargo build --workspace --release --locked
.\target\release\mirrorbeat-desktop.exe      # 桌面程式，打包後叫 MirrorBeat.exe
.\target\release\mirrorbeat.exe --help       # 命令列
```

`python scripts/build.py` 會打包成資料夾與壓縮檔，見[打包說明](docs/building.md)。

### 原始碼

| 位置 | 內容 |
|---|---|
| [`src/`](src) | 不需要視窗的核心，桌面程式與命令列共用 |
| ├ [`photo`](src/photo/mod.rs)、[`alignment`](src/alignment.rs)、[`resample`](src/resample.rs) | 讀取照片與色彩、等比對齊與補邊、縮放 |
| ├ [`detect`](src/detect.rs)、[`vision`](src/vision.rs) | 找出圓形主體 |
| ├ [`audio`](src/audio.rs)、[`onset`](src/onset.rs)、[`tempo`](src/tempo.rs) | 讀取音樂、起音強度、速度與拍點 |
| ├ [`video`](src/video.rs)、[`mix`](src/mix.rs)、[`peaks`](src/peaks.rs) | 讀取影片、混音、畫波形用的摘要 |
| ├ [`planner`](src/planner.rs)、[`score`](src/score.rs)、[`timeline`](src/timeline.rs)、[`job`](src/job.rs) | 每張照片的起訖時間、逐格的內容、輸出的規則 |
| ├ [`fx`](src/fx.rs)、[`overlay`](src/overlay.rs)、[`text`](src/text.rs) | 節拍效果與轉場、標題與日期、文字排版 |
| ├ [`export`](src/export.rs)、[`encode`](src/encode.rs)、[`encoders`](src/encoders.rs) | 輸出影片、編碼、顯示卡編碼器 |
| ├ [`tools`](src/tools.rs)、[`ffmpeg`](src/ffmpeg.rs)、[`youtube`](src/youtube.rs) | 一鍵安裝影音元件、執行 FFmpeg 與 yt-dlp |
| ├ [`project`](src/project.rs)、[`library`](src/library.rs)、[`housekeeping`](src/housekeeping.rs) | 專案檔、音樂素材庫、當機備份與暫存清理 |
| ├ [`files`](src/files.rs)、[`lock`](src/lock.rs) | 安全地寫入與鎖定檔案 |
| ├ [`ffi`](src/ffi.rs) | 給原生 App（例如 iOS Swift）呼叫的 C ABI 介面（需啟用 `ffi` feature） |
| └ [`main`](src/main.rs) | 命令列 |
| [`ffi/`](ffi) | C 標頭檔、module map 與 Swift 封裝 |
| [`desktop/src/`](desktop/src) | 桌面程式。[`app`](desktop/src/app.rs) 是主視窗，[`app/timeline`](desktop/src/app/timeline.rs) 是多軌時間軸，[`reels`](desktop/src/reels.rs) 準備影片的即時預覽，[`trim`](desktop/src/trim.rs) 是選取片段的視窗，[`selftest`](desktop/src/selftest.rs) 是自檢 |
| [`tests/`](tests) | 核心的測試 |
| [`scripts/`](scripts) | [打包](scripts/build.py)、[第三方授權清單](scripts/licenses.py)、[程式圖示](scripts/make_icon.py)與[說明用的圖片](scripts/make_media.py) |
| [`python/`](python) | [前一版](#前一版python)，只用來對照結果 |

### 測試

```powershell
cargo test --workspace --release --locked
```

測試使用自動產生的素材，不會動到你的設定與專案，也不會播放聲音或顯示視窗。沒有安裝 FFmpeg 時，會略過需要它的項目。

另外有九支腳本拿同一份輸入比較目前的程式和前一版，作法見[對照測試](python/README.md#對照測試)。

每次推送到 `main` 與 pull request，都會在 Windows 上[自動執行](.github/workflows/tests.yml)全部的測試，再打包並自檢。

### 前一版（Python）

MirrorBeat 原本用 Python 寫成，最後的發行版是 [v1.1.0](../../releases/tag/v1.1.0)，不會再更新。
原始碼在 [`python/`](python/README.md)，留著當作對照測試的基準，也還能執行。

### 使用的專案

[egui](https://github.com/emilk/egui)・[wgpu](https://wgpu.rs/)・[image](https://github.com/image-rs/image)・[zune-image](https://github.com/etemesi254/zune-image)・[rav1d](https://github.com/memorysafety/rav1d)・[Little CMS](https://www.littlecms.com/)・[Rayon](https://github.com/rayon-rs/rayon)・[tiny-skia](https://github.com/linebender/tiny-skia)・[rodio](https://github.com/RustAudio/rodio)・[FFmpeg](https://ffmpeg.org/)・[yt-dlp](https://github.com/yt-dlp/yt-dlp)・[Deno](https://deno.com/)

### 授權

原始碼與發行的執行檔都採用 [MIT 授權](LICENSE)，不含 GPL 或 LGPL 的元件。使用到的套件與各自的授權見[第三方元件](THIRD_PARTY_NOTICES.md)，
授權全文附在壓縮檔的 `licenses` 資料夾。

[一鍵安裝](#影音元件一鍵安裝)的 FFmpeg、yt-dlp 與 Deno 不在發行檔裡，是按下按鈕才從官方下載的獨立程式，各自有自己的授權，其中 FFmpeg 與 yt-dlp 的 Windows 版是 GPL-3.0。
