# 打包與發行

[← 回到 README](../README.md)

- [打包](#打包)：[需要的工具](#需要的工具)・[選項](#選項)・[授權清單](#授權清單)
- [自檢與結束碼](#自檢與結束碼)
- [影音元件的下載位置](#影音元件的下載位置)
- [下載 CI 打包的版本](#下載-ci-打包的版本)
- [在乾淨的 Windows 11 驗收](#在乾淨的-windows-11-驗收)
- [發行新版本](#發行新版本)
- [程式碼簽章](#程式碼簽章)・[回報誤判](#回報誤判)

## 打包

```powershell
python scripts/build.py
```

| 產出 | 說明 |
|---|---|
| `dist/MirrorBeat/` | 程式本體 `MirrorBeat.exe`、使用說明、授權條款與 `licenses` 資料夾，散布時請一起保留 |
| `dist/MirrorBeat-<版本>-windows-x64.zip` | 發行用的壓縮檔 |
| `dist/MirrorBeat-<版本>-windows-x64.zip.sha256` | 壓縮檔的雜湊值 |

版本號碼只寫在 [`Cargo.toml`](../Cargo.toml) 的 `[workspace.package]`，執行檔的內容資訊與壓縮檔名稱都從那裡來。

[`build.py`](../scripts/build.py) 會確認執行檔只需要 Windows 內建的 DLL，再把壓縮檔解開，用裡面的程式執行一次[自檢](#自檢與結束碼)。
任何一步沒有通過就停止，上一次的產出不會被換掉。輸出資料夾裡不是它產生的檔案也不會更動。

程式以資料夾散布，不做成會自行解壓縮的單一檔案。那種檔案每次啟動都要先把內容解到暫存資料夾再執行，
惡意程式也常用同樣的手法，所以容易被防毒軟體攔下，被強制關閉時還會留下殘骸。

### 需要的工具

- [Rust](https://www.rust-lang.org/tools/install) 1.95 以上與 [Python](https://www.python.org/downloads/) 3.11 以上。腳本只用到 Python 的標準函式庫。
- C 編譯器。有 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 的「使用 C++ 的桌面開發」時用 MSVC，
  否則用 Rust 的 GNU 工具鏈與 `PATH` 裡的 MinGW-w64，例如 [w64devkit](https://github.com/skeeto/w64devkit)。
- [FFmpeg](https://ffmpeg.org/download.html)，自檢時使用，不會包進發行檔。放在 `PATH` 裡的，
  或用 [`mirrorbeat install-tools ffmpeg`](../README.md#命令列) 裝好的都可以。

### 選項

| 選項 | 說明 |
|---|---|
| `--dist <資料夾>` | 指定輸出位置 |
| `--target <編譯目標>` | 指定 [Rust 的編譯目標](https://doc.rust-lang.org/rustc/platform-support.html)，不自動選擇 |

Rust 會把原始碼的位置寫進執行檔，自己打包的版本因此可能含有使用者名稱，腳本發現時會提醒。
要公開發行時，請用 [CI 打包的版本](#下載-ci-打包的版本)。

### 授權清單

增加、更換或升級套件後，執行 [`python scripts/licenses.py`](../scripts/licenses.py) 更新[第三方元件](../THIRD_PARTY_NOTICES.md)的清單。
CI 用 `--check` 檢查清單有沒有過期。

遇到還沒確認過的授權時，腳本會停止。先確認它能和 MIT 一起散布，再加進腳本的 `ACCEPTED`，有條件的寫進第三方元件的說明。
套件沒有附上的聲明與標準文本放在 [`licenses`](../licenses)。

## 自檢與結束碼

`MirrorBeat.exe --selftest report.json` 用當場產生的照片與音樂，實際跑過解碼、主體偵測、拍點、音樂素材庫、專案存檔、輸出、取消、字型與顯示卡。
過程不開視窗、不出聲，也不讀取使用者的設定。報告裡的使用者名稱會換成 `%USERNAME%` 之類的寫法。

| 結束碼 | 意思 |
|---|---|
| 0 | 必要的項目都通過，報告的 `ok` 是 `true`。找不到能用的顯示卡編碼器不算失敗 |
| 1 | 有必要的項目沒有通過，原因在報告的 `error` |
| 2 | 沒有指定報告的檔名，或報告寫不進去 |

視窗程式在主控台會立刻返回，要這樣等它結束：

| 環境 | 指令 |
|---|---|
| PowerShell | `$p = Start-Process .\MirrorBeat.exe '--selftest report.json' -Wait -PassThru; $p.ExitCode` |
| 命令提示字元 | `start /wait MirrorBeat.exe --selftest report.json`，再執行 `echo %errorlevel%` |
| 批次檔、Git Bash | 直接執行就會等待 |

`MirrorBeat.exe --version` 會印出版本。

## 影音元件的下載位置

[一鍵安裝](../README.md#影音元件一鍵安裝)從哪裡下載，寫在 [`src/tools.rs`](../src/tools.rs) 的 `Tool::source`。
yt-dlp 與 Deno 永遠下載最新版；FFmpeg 固定在測試過的版本，要換新版時一起改網址、SHA-256、大小與 `Tool::page`，
再更新 README 與[第三方元件](../THIRD_PARTY_NOTICES.md#downloaded-on-request--使用者要求時才下載)的說明。
CI 也用 `install-tools` 安裝 FFmpeg，固定的網址或檢查碼失效時會馬上發現。

自動測試用本機的伺服器和假的程式，不連網路。發行前可以指定一支有權使用的影片，真的走一遍第一次使用的流程：
從官方網站安裝三個元件、檢查顯示卡編碼、更新，再匯入這支影片。不開視窗，只使用暫存資料夾，會下載約 165 MB：

```powershell
$env:MIRRORBEAT_LINK = 'https://www.youtube.com/watch?v=<影片代號>'
cargo test --release --locked -p mirrorbeat-desktop -- --ignored --nocapture official_sites
```

## 下載 CI 打包的版本

[Tests 流程](../.github/workflows/tests.yml)通過所有測試後，會用 MSVC 打包、自檢，再上傳 `MirrorBeat-windows-x64`，保留 14 天。
在 GitHub 的 Actions 頁面打開那次執行，從最下方的 Artifacts 下載，需要登入 GitHub。

本機沒有建置工具時，可在手動執行 Tests 時勾選 `media`，或執行 `gh workflow run tests.yml --ref <分支> -f media=true`。
流程會執行 [`scripts/make_media.py`](../scripts/make_media.py)，以同一份原始碼、不開視窗的介面操作與合成素材重錄說明圖，
上傳 `MirrorBeat-documentation`。下載後將圖片加入同一個修改，仍須通過最後一個 commit 的全部檢查。

推送到 `main` 或開 pull request 時會自動執行。其他分支要手動執行：在 Actions 選 Tests → Run workflow，再選好分支；
或是用 [GitHub CLI](https://cli.github.com/)：

```powershell
gh workflow run tests.yml --ref <分支>
```

行動端核心由 [iOS Core 流程](../.github/workflows/ios-core.yml)在 macOS 上測試與建置，產物是 `MirrorBeatCore-ios-xcframework`，同樣保留 14 天。
只有改到 `src/`、`ffi/`、`Cargo.toml`、`Cargo.lock` 或這個流程時才會自動執行。
日常 CI 和 [Release 流程](../.github/workflows/release.yml)預設使用 GitHub 的
[標準 Intel macOS 執行器](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories)。
流程會執行純核心測試、建置 iOS 實機與 Apple Silicon 模擬器的 arm64 版本，並驗證 Swift 封裝可以分別連結兩者。
要在 Apple Silicon 上執行相同的檢查，可至 Actions → iOS Core → Run workflow，勾選 `apple-silicon`。
行動端核心的 CI 產物包含：

| 檔案 | 說明 |
|---|---|
| `MirrorBeatCore.xcframework.zip` | 實機與 Apple Silicon 模擬器用的靜態函式庫和 C 標頭檔。發行時檔名會加上版本 |
| `MirrorBeatCore.swift` | [Swift 封裝](../ffi/swift/MirrorBeatCore.swift)，要和同一次建置的函式庫一起使用 |
| 兩個 `.sha256` | 上面兩個檔案的雜湊值 |

## 在乾淨的 Windows 11 驗收

用沒有裝過 Rust、Python 與 [Visual C++ 可轉散發套件](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)的 Windows 11 x64，
例如虛擬機器或 [Windows 沙箱](https://learn.microsoft.com/windows/security/application-security/application-isolation/windows-sandbox/)。
沙箱需要專業版、企業版或教育版，第一次要用系統管理員權限開啟功能並重新開機；每次關閉都會清空，很適合重複驗收。

1. 核對雜湊值，要和 `.sha256` 檔案裡的一樣：`(Get-FileHash .\MirrorBeat-<版本>-windows-x64.zip).Hash`
2. 解壓縮到名稱含中文與空白的資料夾。執行檔的圖示要正確，「內容 → 詳細資料」裡要有版本。
3. 從檔案總管雙擊開啟。視窗與文字要清楚，移到不同縮放比例的螢幕時也一樣。
4. 一開始就要詢問要不要安裝 FFmpeg。按「一鍵安裝」，裝好之後不必重新開啟就能匯入音樂；
   過程中不能出現系統管理員的提示或其他視窗。先中斷網路再按一次的話，要說明連不上，恢復連線後按「再試一次」就能完成。
5. 執行上面的自檢，結束碼要是 0。沙箱與虛擬機器可能改用軟體繪圖，實際用到的顯示卡寫在報告的 `adapter`。
6. 匯入 JPEG、PNG、HEIC 照片與一首音樂，確認偵測、播放、選段、文字與效果。
7. 複製一支有權使用的 YouTube 影片的連結，按「從 YouTube…」。視窗要列出還缺少的 yt-dlp 與 Deno，
   按「安裝並下載」後一次完成，接著可以選取片段。再開啟一次貼上同一個連結，按鈕要變成「直接使用」。
8. 「設定」的「影音元件」要看得到三個元件的版本與大小，按「更新」要說不需要更新。
9. 輸出影片並播放檢查。再輸出一次並中途取消，不能留下檔案。
10. 存檔後關閉程式，把整個專案資料夾搬到別處，再把專案檔拖到 `MirrorBeat.exe` 上，內容要完整。
    先前匯入的音樂也要留在音樂素材庫，可以直接再用。
11. 記下 Windows 版本、顯示卡、commit SHA 與自檢報告。

沒有簽章的版本可能出現 SmartScreen 提示，請一併記錄，不要為了測試關閉防毒軟體。

## 發行新版本

公開的檔案一律由 GitHub Actions 打包，不要上傳自己電腦上的版本：那裡面有使用者名稱，也無法證明來自哪一份原始碼。
合併到 `main` 不會發行，只有推送標籤才會。

1. **修改。** 每個功能或修正都從最新的 `main` 開一個分支，再開 pull request。GitHub 會自動測試並打包：

   ```powershell
   git fetch origin
   git switch -c fix/<簡短的名稱> --no-track origin/main
   git push -u origin fix/<簡短的名稱>
   gh pr create --base main
   ```

2. **試用。** [下載那次打包的版本](#下載-ci-打包的版本)，確認沒問題而且檢查全部通過後合併：`gh pr merge <編號> --merge`
3. **準備版本。** 同樣經過 pull request，也可以和修正放在一起：
   - 更新 [`Cargo.toml`](../Cargo.toml) 的版本，執行 `cargo update --workspace` 讓 `Cargo.lock` 跟著更新。
   - 把 [`CHANGELOG.md`](../CHANGELOG.md) 的 `Unreleased` 內容移到新版本底下，寫上日期。那段文字會成為發行說明。
4. **演練。** 功能變動較大時，在 Actions 頁面手動執行一次 [Release](../.github/workflows/release.yml)。流程會比對
   `Cargo.toml` 與更新紀錄的版本，執行 Windows 和行動端核心的測試與打包，並自檢 Windows 套件。
   下載產物，核對兩個壓縮檔和 Swift 封裝的 SHA-256，再到乾淨的 Windows 11 上[驗收](#在乾淨的-windows-11-驗收)。
5. **發行。** 維護者同意後，在 `main` 上建立並推送標籤：

   ```powershell
   git fetch origin
   git tag -a v<版本> -m "MirrorBeat <版本>" origin/main
   git push origin v<版本>
   ```

6. **確認。** 等 Release 流程結束，下載公開的檔案，核對雜湊值。發行頁面上應該有：
   - `MirrorBeat-<版本>-windows-x64.zip` 與它的 `.sha256`
   - `MirrorBeatCore-<版本>.xcframework.zip` 與它的 `.sha256`
   - `MirrorBeatCore.swift` 與它的 `.sha256`
   - `MirrorBeat-<版本>-provenance.json`，三個發行檔案共用的[建置來源證明](#驗證來源證明)

正式標籤會重跑演練的步驟，並比對標籤版本。通過後，發行工作再次核對兩個壓縮檔與 Swift 封裝的 SHA-256，
為三個檔案產生並驗證來源證明，最後用這些檔案建立 GitHub Release。這個發行工作只在推送正式標籤時執行。
Windows 版與行動端核心共用同一個 `v<版本>` 標籤，其中一邊沒有通過，兩邊都不會發行。
標籤、`Cargo.toml` 與更新紀錄的版本不一致時會停止。已經公開的標籤與檔案不再更動，有問題就發行新的版本。

| 變動 | 版本 | 例子 |
|---|---|---|
| 修正錯誤 | 最後一碼加一 | 2.0.0 → 2.0.1 |
| 新增功能 | 中間一碼加一 | 2.0.1 → 2.1.0 |
| 大改版，或和舊版不相容 | 第一碼加一 | 2.1.0 → 3.0.0 |

### 驗證來源證明

從同一個發行頁面下載檔案和來源證明後，可以用 [GitHub CLI](https://cli.github.com/) 驗證簽章、檔案內容和建置流程。
下列指令以 2.1.1 為例，將檔名換成 `MirrorBeatCore-2.1.1.xcframework.zip` 或 `MirrorBeatCore.swift` 可驗證另外兩個檔案。

```powershell
gh attestation verify MirrorBeat-2.1.1-windows-x64.zip --bundle MirrorBeat-2.1.1-provenance.json `
  --repo AndyL1n/mirrorbeat --signer-workflow AndyL1n/mirrorbeat/.github/workflows/release.yml `
  --source-ref refs/tags/v2.1.1
```

## 程式碼簽章

簽章是降低警告最有效的作法：它證明檔案來自誰、沒有被改過，信譽也能跨版本累積。目前還沒有簽章，2026 年 12 月 25 日起暫緩處理。

之後要申請時，優先考慮 [SignPath Foundation](https://signpath.org/)，規則寫在 [Code signing policy](code-signing-policy.md)：

- 免費，憑證上的發行者是 SignPath Foundation。是否接受由他們決定，[條件](https://signpath.org/terms.html)包括專案已經發行過、持續維護，GitHub 與 SignPath 帳號都開啟兩步驟驗證。
- 核准後，在 [Release 流程](../.github/workflows/release.yml)的測試與發行之間加上[簽署的步驟](https://docs.signpath.io/trusted-build-systems/github)。
  每次發行要由核准者手動同意，簽好的執行檔要重新壓縮並計算雜湊值。

沒有採用的作法：

- [Azure Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/quickstart)：公開信任的憑證只開放給特定國家，個人僅限美國與加拿大（2026 年 12 月查詢）。
- 向憑證機構購買：每年付費，個人憑證會公開本人的姓名。

剛開始簽署的程式仍可能短暫出現 SmartScreen 提示，要累積一定的下載量才會消失。

## 回報誤判

回報需要上傳檔案，請只上傳公開發行的版本，不要附上自己的專案或照片。

- [Microsoft 檔案提交](https://www.microsoft.com/wdsi/filesubmission)
- [Trend Micro 重新評估](https://www.trendmicro.com/en_us/about/legal/detection-reevaluation.html)

每次重新打包，檔案的雜湊值都會改變，沒有簽章的版本要重新累積信譽。
