# Code signing policy

**Status:** releases are not signed yet. We plan to apply to [SignPath Foundation](https://signpath.org/), which signs
open source projects for free. This page will name the certificate once there is one.

- **What is signed:** only `MirrorBeat.exe`, built by [GitHub Actions](../.github/workflows/release.yml) from the public
  source code of this repository. FFmpeg, yt-dlp and Deno are neither included nor signed by us.
- **Who may commit and review:** [AndyL1n](https://github.com/AndyL1n). Changes from other people are reviewed before they are merged.
- **Who approves a signature:** [AndyL1n](https://github.com/AndyL1n), by hand for every release.
- **Privacy:** This program will not transfer any information to other networked systems unless specifically requested by
  the user or the person installing or operating it. [What connects to where](../README.md#隱私與安全) is listed in the README.
  When you import from YouTube, [Google's privacy policy](https://policies.google.com/privacy) applies; when you install the
  additional programs, [GitHub's](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) does.

Report a signed file that looks wrong [in private](../../../security/advisories/new).

## 繁體中文

**目前狀態：** 發行版還沒有簽章。預計向免費為開放原始碼專案簽章的 [SignPath Foundation](https://signpath.org/) 申請，取得後會在這裡寫明使用的憑證。

- **簽署的內容：** 只有 `MirrorBeat.exe`，由 [GitHub Actions](../.github/workflows/release.yml) 從這裡公開的原始碼建置。
  FFmpeg、yt-dlp 與 Deno 不包含在內，也不由我們簽署。
- **可以提交與審查的人：** [AndyL1n](https://github.com/AndyL1n)。其他人的修改要先審查才會合併。
- **核准簽章的人：** [AndyL1n](https://github.com/AndyL1n)，每次發行都要親自核准。
- **隱私：** 除非使用者主動要求，程式不會傳送任何資料到其他電腦。[會連到哪裡](../README.md#隱私與安全)都列在 README。
  從 YouTube 匯入時適用 [Google 的隱私權政策](https://policies.google.com/privacy)，安裝影音元件時適用
  [GitHub 的隱私權聲明](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement)。

已簽署的檔案有異狀時，請[私下回報](../../../security/advisories/new)。
