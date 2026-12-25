# 目前的狀態

[← 回到 README](../README.md)

給接手的人看的摘要：驗證過什麼、還沒驗證什麼、已知的限制，以及怎麼開始。改寫的結果與量測見[改寫紀錄](rust-roadmap.md)，專案規則見 [AGENTS.md](../AGENTS.md)。

## 驗證過的部分

每次推送到 `main` 與 pull request，[Tests 流程](../.github/workflows/tests.yml)都會在 Windows 上：

- 執行全部的 Rust 測試，包含[不開視窗的介面操作](../desktop/src/tests.rs)。
- 用九支[對照測試](../python/README.md#對照測試)和前一版比較，包含第 1 至 3 版的舊專案、受損的檔案、不可信任的路徑，以及兩個版本同時使用。
- 檢查[第三方授權清單](../THIRD_PARTY_NOTICES.md)、打包，再把壓縮檔解開執行自檢。

## 還沒驗證的部分

自動測試不出聲、不開視窗，也不連線到 YouTube，GitHub 的電腦也沒有顯示卡編碼器。這些要靠人在實機上確認：

- 在[乾淨的 Windows 11](building.md#在乾淨的-windows-11-驗收) 與 Windows 10 上執行。
- 真正的播放與拖曳手感、多個不同縮放比例的螢幕。
- 從 YouTube 實際下載。[測試](../tests/youtube.rs)使用假的 yt-dlp。
- NVIDIA NVENC、AMD AMF 與 Intel Quick Sync。
- 手機直接拍攝的 HEIC。測試只用過合成的檔案。
- Windows 登出、關機與磁碟空間不足時的當機備份。

## 已知的限制

- 沒有數位簽章，可能出現 [SmartScreen 或防毒軟體的提示](../README.md#防毒軟體跳出警告)。
- AVIF 不支援分塊儲存的檔案。
- 選取片段的視窗會把整首歌解碼到記憶體，每小時的音樂約需 1 GB。
- 只有 64 位元的 Windows 版本，macOS [暫緩](rust-roadmap.md#macos-計畫)。

## 怎麼開始

1. 準備[需要的工具](building.md#需要的工具)，再依[從原始碼建置](../README.md#從原始碼建置)執行。
2. 改動前先跑一次[測試](../README.md#測試)，確認環境沒有問題。
3. 一個主題一個 commit，格式見 [AGENTS.md](../AGENTS.md#2-commits)。合併、發行與推送 `v*` 標籤由維護者決定。
4. 想讓 GitHub 打包一份來試用，見[下載 CI 打包的版本](building.md#下載-ci-打包的版本)。
