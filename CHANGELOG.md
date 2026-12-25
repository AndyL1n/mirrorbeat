# Changelog / 更新紀錄

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### English

**New**

- Gate desktop-only Rust modules, dependencies, binary, and CLI/desktop tests behind the default `desktop` feature so the pure algorithm core builds without image, font, or media-decoding crates under `--no-default-features --lib`.
- Add the opt-in `ffi` feature with a panic-safe C ABI (`src/ffi.rs`, `ffi/include/mirrorbeat_core.h`) and a Swift wrapper (`ffi/swift/MirrorBeatCore.swift`) for native mobile apps.

**Changed**

- A yellow line at the top of the list on the left or of the timeline shows where the arrow keys, `Home`, `End`, `Ctrl+A` and
  `Delete` go.
- When the photos are listed in one column, `←` and `→` move the playhead. They did nothing before.
- `Home` and `End` go to the first and the last entry of the music library.
- Imported music is always added to the timeline as another song: from a file, by dropping, from YouTube, and with a double-click,
  `Enter` or "new clip" in the music library. It used to replace the main song without asking and take over its volume and fade.
  The first song starts at the beginning, later ones at the playhead.
- "More → Replace the main song…" in the music library replaces it after a confirmation.
- Several songs dropped at once are placed one after the other. They used to go only into the library.
- A click outside the window for choosing a clip closes it, like `Esc`.
- Every song on the timeline has its own switch for fading in and out. The seconds are kept while it is off. This raises the
  project format to version 6: older projects open as before, but MirrorBeat 2.0 cannot open projects saved by this version.
- Transitions have their own switch and no longer need 「節拍動態效果」. This raises the project format to
  version 7: older projects open with their transitions as they were, but earlier versions of MirrorBeat cannot open projects
  saved by this one.
- 「固定節奏」 keeps the seconds that were typed for each photo. A button recalculates them from the BPM.
- The switches for fast output and GPU encoding moved to the settings, because they belong to the computer. 「畫面」 shows their state
  and links to them.
- Paused, stepping frame by frame and after dragging the playhead, the preview shows the effects and the transition of that
  moment. If the last picture of the video before is not ready, there is no transition and a note says so.
- The preview says when a clip is set not to be exported, when the music is too short for it, and when the playhead is after
  the end of the video. Unrelated titles and picture-in-pictures are no longer drawn over such a clip.
- A button on the preview folds and unfolds the original picture.
- With the magnet off, `S` splits a photo or video exactly at the playhead instead of on the nearest beat.
- Dragging the playhead pauses playback until it is released, snaps to the clips on every track and shows a yellow line. The
  playhead can also be placed after the end of the video, where music or titles go on.
- Tracks that do not fit get a scroll bar, and the wheel, the buttons and the slider zoom within the same limits.
- "No problem", "Do not export" and "Show in Explorer" in the photo menu act on every selected photo.

**Fixed**

- After a song was dragged from the music library onto the timeline, `Delete` asked to delete the file from the library, and
  `Space` played the library entry.
- `Delete`, `Ctrl+A`, `Home` and `End` no longer change the project while the music library is in use and nothing is selected
  there, and the arrow keys no longer change songs that the search has hidden.
- A click on an empty part of the photo list, or a change to the photo tab, now releases the title, picture-in-picture or song
  that was selected on the timeline, so `Delete` does not remove it.
- A collapsed panel on the left no longer receives keys.
- A new name in the music library is kept when its row disappears from the list while it is being typed.
- `F3` and `F4` no longer change photos while text or a number is being typed.
- `Ctrl+Z` and `Ctrl+Y` in the search and name fields of the music library change the typed text, not the project.
- Every press of `S`, `Delete`, `T` or `F4` is its own undo step. Fast presses used to be undone together.
- Undo names the latest edit immediately, and splitting a title, picture-in-picture or song is no longer called adding one.
- `Enter` and `Esc` answer only the dialog on top, not also the question about unsaved work or the backup below it.
- Music chosen with "add music files…" while FFmpeg is missing is added after the installation. It used to be forgotten.
- Library music with known beats can be used without FFmpeg.
- Choosing another part of the same song keeps the length of the photos that was typed in for a fixed rhythm.
- In the window for choosing a clip:
  - The length needed for all photos follows the tempo of the song being chosen, not of the song already on the timeline.
  - A song that is too short for all photos can no longer be locked, which used to leave nothing that could be moved.
  - While the length is fixed, the start and the end fields move the whole part, as `I` and `O` do. They used to switch it off.
  - A start behind the end no longer moves both ends.
  - A click on the waveform while listening to the chosen part no longer switches to listening to the whole song.
  - The two buttons for listening do the same as `Space` and `Shift+Space`.
  - The explanation above the waveform tells what the mouse does right now.
- A BPM that was entered for a song stays when another part of it is chosen.
- After a project is opened again, its music is recognized in the music library. MirrorBeat no longer offers to add songs that
  are already there, and "choose the clip again" can overwrite the original clip.
- Saving the same part of a song under another name adds a clip. It used to rename the existing one, even with "overwrite the
  original clip" switched off.
- `Enter` after typing the start or the end of a clip confirms the number. It used to accept the clip and close the window.
- 「時機」 is disabled while both the beat zoom and the flash are 0, because it has nothing to act on.
- Muting the sound of a video and turning it on again keeps its volume. It used to go back to 100%.
- The speaker of the main track ignores videos that are not exported.
- A clip that stays for more than 64 beats and a volume above 200% are no longer cut back when the project is opened again.
- The fade for the whole video fades only the music, not the sound of the videos. Where it overlaps the fade of a single song, the
  quieter one counts; they used to be multiplied.
- The advice below 「節奏」 fits the problem. When the music was longer than the photos, it said to make the music longer, and the
  command line said to raise 「每張幾拍」 when there were too few beats.
- Rhythm options that have no effect are disabled or explained: 「拍點對齊」 without beats to follow, 「每張幾拍」 with 「鋪滿整首」, and
  「最後一張撐到結尾」 when the last clip is a video or has its own seconds.
- Clips on the timeline show seconds instead of beats when there is no music or 「固定節奏」 is used.
- Two distant clips of the same song longer than 20 minutes no longer make the background analysis run forever.
- The BPM next to the play button belongs to the song at the playhead instead of always the first one, and it follows 「指定 BPM」
  while it is being changed. The number of beats counts only the part that is used.
- Without FFmpeg, the panel no longer claims that the computer has no usable GPU encoder.
- Changing the length of a clip in the inspector no longer changes the length of the others when “fill the whole song” is on: it works like trimming and splitting on the timeline, and all of them say that the option was turned off. Custom seconds stop at the end of the video, and with no clip or several clips selected the inspector describes the clips that are really selected.
- The scale shown on the result is orange when the subject is made smaller, as in the 「畫面」 page, instead of when it is enlarged. 「依原圖解析度」 no longer makes a canvas below 64 pixels and says that the canvas can also get smaller, and 「原始大小 100%」 explains why it cannot be used.
- Typing the start or length of an overlay or a song no longer puts it on top of another one: it moves to a free track, as it does on the timeline. Overlays have separate 「置中 X」 and 「置中 Y」 buttons, and overlay videos show where they start and how long the original is.
- The number and the switch of a title were both called 「顯示」; they are now 「顯示時間」 and 「顯示這個標題」, and a title cannot be shorter than 0.05 seconds.
- The panel also switches to the right page when a title, the date or an overlay is clicked on the result, and when photos are selected with the keyboard, F3, F4 or Ctrl+A.
- With only music and picture-in-picture videos, a click on the preview pauses playback and the videos play smoothly.
- The circle of the subject can no longer be moved while it is hidden, and its centre stays inside the picture. `Alt` also turns
  off snapping to the original size.
- Picking the subject can be cancelled with `Esc`, ignores the black bars, and ends when the clip is fitted whole or others are
  selected. For videos, picking and detecting again use the frame on screen.
- The original picture follows playback, and a clip chosen during playback stays chosen after pausing.
- Dragging a clip to the filtered list of photos to check no longer moves it to a wrong place, "Clear the main track" removes all
  clips and not only the listed ones, and `F4` on the last photo says that all have been checked.
- `Ctrl`+dragging a clip that was not selected copies that clip, not the earlier selection.
- Moving a clip between the main track and the picture-in-picture track keeps its trimming, its circle and whether it is fitted
  whole, and `Ctrl` keeps both in either direction. The outline shown while dragging is where the clip lands.
- Trimming can no longer go past the end of a video, and trimming a video during the intro follows the beats.
- Titles without an end no longer snap to an end that does not exist.
- Fades are never longer than the music that is left after trimming or splitting, and their handles no longer cover the name.
- `S` no longer splits a different clip when the selected one is not exported.
- A click on muted music or a hidden title moves the playhead, and a double click on a title opens its settings.
- In narrow windows the playback controls no longer cover the zoom buttons.
- `Space` after `End` starts from the beginning at low frame rates too.
- When the sound device does not say how much sound it holds back, the picture is no longer ahead of the calculated sound.
- Exporting before the beats are analysed explains what to wait for.

### 繁體中文

**新增**

- 將 Rust 桌面限定模組、依賴套件、執行檔與桌面／CLI 測試改由預設啟用的 `desktop` feature 控制，讓純演算法核心可在 `--no-default-features --lib` 下不帶入影像、字型與影音解碼套件編譯。
- 新增選用的 `ffi` feature，提供會攔截 panic 的 C ABI（`src/ffi.rs`、`ffi/include/mirrorbeat_core.h`）與 Swift 封裝（`ffi/swift/MirrorBeatCore.swift`），供原生行動端 App 呼叫純演算法核心。

**變更**

- 左側清單或時間軸的上緣會有一條黃線，標出方向鍵、`Home`、`End`、`Ctrl+A` 和 `Delete` 現在用在哪一邊。
- 照片排成一欄時，`←` `→` 會移動播放頭，以前按了沒有反應。
- `Home` 與 `End` 可以跳到音樂素材庫的第一項與最後一項。
- 匯入的音樂一律在時間軸上新增一段，不論是選擇檔案、拖進視窗、從 YouTube，或在音樂素材庫雙擊、按 `Enter`、按「新增片段…」。
  以前會直接換掉主音樂，還沿用它的音量與淡化。第一首從頭放，之後的從播放頭開始。
- 要換掉主音樂，在音樂素材庫按「更多 → 替換主音樂…」，確認後才會換。
- 一次拖進好幾首時，會一首接著一首放上時間軸，以前只存進素材庫。
- 選取音樂片段時，點視窗外面就會關閉，和按 `Esc` 一樣。
- 時間軸上的每段音樂都有自己的淡入淡出開關，關閉時秒數會留著。專案格式因此升到第 6 版：舊專案照常開啟，
  但這一版存的專案不能用 MirrorBeat 2.0 開啟。
- 轉場有自己的開關，不必再打開「節拍動態效果」。專案格式因此升到第 7 版：舊專案打開後，轉場和原本一樣；更早的 MirrorBeat 打不開這個版本存的專案。
- 切換到「固定節奏」時，自己輸入的每張秒數會留著，另外有按鈕可以照 BPM 重算。
- 「快速輸出」與「使用顯示卡編碼」移到「設定」，因為它們屬於這台電腦，不屬於專案。「畫面」分頁會顯示目前的狀態並附上連結。
- 暫停、逐格和放開播放頭之後，預覽也會顯示那一刻的效果與轉場。前一段影片的最後一格還沒準備好時不加轉場，並在預覽上註明。
- 片段設為不輸出、音樂不夠長，或播放頭在影片結束之後時，預覽會標示出來，也不會再疊上不相干的標題和子畫面。
- 預覽上有按鈕可以直接收起或展開原圖。
- 關掉吸附時，按 `S` 會把照片或影片切在播放頭上，不再強制切在最近的拍點。
- 拉動播放頭時會先暫停，放開後接著播；會吸住每條軌道上的片段，並顯示黃線。音樂或標題比影片長時，播放頭也能移到影片結束之後。
- 軌道放不下時有捲軸；滾輪、按鈕與滑桿縮放的上下限一致。
- 照片右鍵選單的「偵測沒問題」、「不輸出」與「在檔案總管中顯示」會套用到選取的每一張。

**修正**

- 把歌曲從音樂素材庫拖到時間軸之後，按 `Delete` 會變成詢問要不要刪除素材庫的檔案，按空白鍵會變成試聽素材庫。
- 正在使用音樂素材庫、但沒有選取東西時，`Delete`、`Ctrl+A`、`Home` 與 `End` 不會再動到專案；方向鍵也不會再動到被搜尋濾掉的歌曲。
- 點照片清單的空白處，或切換到照片分頁，會取消選取時間軸上的標題、子畫面或音樂，按 `Delete` 不會再刪到它。
- 左側面板收起來之後不會再收走按鍵。
- 在音樂素材庫改名到一半，那一列從清單上消失時，打好的名稱會留著。
- 正在輸入文字或數字時，`F3` 與 `F4` 不會再動到照片。
- 在音樂素材庫的搜尋欄和改名時，`Ctrl+Z` 與 `Ctrl+Y` 復原的是正在打的字，不是專案。
- 每按一次 `S`、`Delete`、`T` 或 `F4` 都是獨立的一步。以前按得快會一起被復原。
- 復原會立刻顯示最新一步的名稱；分割標題、子畫面或音樂不會再顯示成「加入」。
- `Enter` 與 `Esc` 只回答最上面的對話框，不會連底下的「尚未儲存」或「還原上次的內容」一起回答。
- 還沒有 FFmpeg 時，用「加入音樂檔…」選好的檔案會在裝好之後接著加入，以前會不見。
- 已經知道拍點的素材庫音樂，沒有 FFmpeg 也能使用。
- 固定節奏時自己輸入的每張秒數，不會因為同一首歌換了段落就被改掉。
- 選取音樂片段的視窗：
  - 放完所有照片需要的長度，照正在選的這首歌的速度計算，不再用時間軸上原本那一首的。
  - 整首都不夠放完照片時不能固定長度，以前會鎖成整首而且動不了。
  - 固定長度時，修改起點或終點會移動整段，和 `I`、`O` 一樣，以前會悄悄取消固定。
  - 起點超過終點時，不會再兩端一起跳走。
  - 試聽選取的這段時點波形，不會再變成試聽全曲。
  - 兩個試聽按鈕和空白鍵、`Shift`＋空白鍵的作用完全相同。
  - 波形上方的說明會寫出現在用滑鼠會怎麼樣。
- 同一首歌換了段落之後，指定過的 BPM 會留著。
- 重新開啟專案後，認得出已經在音樂素材庫裡的音樂：不會再一直顯示「收藏目前專案的音樂」，「重新選取片段…」也能覆蓋原本的片段。
- 用別的名稱存同一段音樂會多一個片段。以前就算取消勾選「覆蓋原本的片段」，也會改掉原本的名稱。
- 選取片段時，在起點或終點輸入數字後按 `Enter` 只確認數字，以前會直接採用並關掉視窗。
- 「拍點放大」與「閃光」都是 0 時，「時機」會停用，因為沒有效果可以觸發。
- 影片的原聲關掉再打開，音量會留著，以前會回到 100%。
- 主畫面軌道的喇叭不再把「不輸出」的影片算進去。
- 停留超過 64 拍的片段和超過 200% 的音量，重新開啟專案後不會再被改小。
- 整支影片的「音樂淡入淡出」只影響音樂，不會連影片的原聲一起變小；和單段音樂的淡化重疊時取比較小聲的那個，以前會疊加。
- 「節奏」下方的建議符合實際情況。以前音樂比照片長時也叫人把音樂拉長，命令列在拍點不夠時則叫人加大「每張幾拍」。
- 沒有作用的節奏選項會停用或說明：沒有拍點可以跟時的「拍點對齊」、「鋪滿整首」時的「每張幾拍」，以及最後一段是影片或自訂秒數時的「最後一張撐到結尾」。
- 沒有音樂或使用「固定節奏」時，時間軸的片段顯示秒數，不再寫「X 拍」。
- 超過 20 分鐘的同一首音樂用了相距很遠的兩段時，背景不會再不停地重新分析。
- 播放鍵旁的 BPM 是播放頭這裡的那一首，不再固定是第一首，調整「指定 BPM」時也會馬上跟著變；拍點數只計算用到的這一段。
- 還沒有 FFmpeg 時，不會再說這台電腦沒有可用的顯示卡編碼器。
- 開著「鋪滿整首」時在屬性面板改一個片段的長度，不再連帶改變其他片段：做法和在時間軸上修剪、分割一樣，而且都會說明這個選項已取消。自訂秒數最長到影片結尾；沒有選取或選取多個片段時，屬性面板說的就是真正選取的那些。
- 成品上的縮放比例改成主體被縮小時才顯示橘色，和「畫面」分頁一致，不再是放大時。「依原圖解析度」不會再算出小於 64 像素的畫布，也說明畫布可能變小；「原始大小 100%」不能用時會說明原因。
- 在面板輸入子畫面或音樂的開始、長度時，不會再和同一軌的其他片段疊在一起，會像在時間軸上一樣換到空著的軌道。子畫面的「置中」拆成「置中 X」和「置中 Y」，影片子畫面可以調整從影片的第幾秒開始，並顯示整支的長度。
- 標題的秒數和開關原本都叫「顯示」，現在分別是「顯示時間」和「顯示這個標題」；標題最短 0.05 秒。
- 在成品預覽上點標題、日期或子畫面，以及用方向鍵、F3、F4 或 Ctrl+A 選取照片時，屬性面板也會換到對應的分頁。
- 只有音樂和子畫面影片時，點預覽可以暫停，影片也會順暢播放。
- 主體的圓沒有顯示時不會再被拖動或縮放，圓心也不會跑出畫面。按住 `Alt` 時不再吸住原始大小。
- 「點選主體位置」可以按 `Esc` 取消，點到黑邊不算，改成整張放進畫面或選取別張時會結束。影片的點選和重新偵測都使用目前看到的那一格。
- 原圖會跟著播放換；播放中挑了別張來看，暫停後會留在那一張。
- 把片段拖到「需檢查」的清單，不會再移到錯的位置；「清空主畫面」會清掉全部，不是只有列出來的；看完最後一張按 `F4` 會說明都看完了。
- 按住 `Ctrl` 拖曳沒有選取的片段時，複製的是那一段，不是原本選取的。
- 片段在主畫面和子畫面之間搬動時，會保留裁切、主體的圓和「整張放進畫面」，兩個方向按住 `Ctrl` 都會兩邊保留。拖曳時的外框就是放下的位置。
- 裁切不會再超過影片的結尾，前奏中的影片也會照拍子裁切。
- 沒有結束時間的標題，不會再吸到不存在的終點。
- 修剪或分割音樂之後，淡入淡出不會比剩下的還長，圓點也不會再蓋住名稱。
- 選取的片段不輸出時，按 `S` 不會再切到別張。
- 點靜音的音樂或隱藏的標題也會移動播放頭；雙擊標題會展開右側的設定。
- 視窗很窄時，播放的按鈕不會再蓋住縮放按鈕。
- 每秒格數很低時，按 `End` 再按 `Space` 也會從頭播放。
- 音效裝置沒有說明會延後多少聲音時，畫面不會再比推算的聲音早。
- 拍點還沒分析完就輸出時，會說明要等什麼。

## [2.0.1] - 2026-12-25

### English

**Fixed**

- 「固定節奏」 now makes every clip on the main track equally long, videos included. Lengths that were set before no longer
  stay different.

### 繁體中文

**修正**

- 「固定節奏」現在會讓主畫面的每個片段等長，包括影片。先前調整過的長度不會再留著不一樣。

## [2.0.0] - 2026-12-25

### English

MirrorBeat has been rewritten in Rust and has a new window: a traditional editor with several tracks.

**New**

- Multi-track timeline for titles, picture-in-picture, the main picture and music. Clips are moved, trimmed, stretched and
  split on their tracks and snap to beats and cuts.
- Video clips can be used next to photos, with film strips, a live preview and their own sound.
- Songs are dragged from the music library onto a track. Several songs can play together, each with its own volume and fades.
- Any number of titles, each with its own time.
- FFmpeg is installed with one click. The program asks at the first start; no terminal commands and no restart are needed.
  yt-dlp and Deno follow together with the first YouTube download. Copies that are already on the computer keep being
  used. The programs come from their official releases, and nothing is unpacked before its SHA-256 matches.
- The download is much smaller (about 9 MB instead of 108 MB) and consists of a single program file. The `_internal`
  folder is gone.
- The live preview plays at once and no longer renders a trial video first. Music does not click when it starts or stops.
- Large photos need about half the memory during the export.
- Right-click a photo to detect it again, mark it as fine, leave it out of the video, show it in Explorer or remove it.
- `Space` plays and pauses, `S` splits a clip, `Ctrl+E` exports the video.
- The new command line tool `mirrorbeat.exe` exports, checks and copies projects without opening the window, and installs
  the three programs with `install-tools`. For now it has to be built from the source code.

**Changed**

- [yt-dlp](https://github.com/yt-dlp/yt-dlp) is no longer built into the program, so it can be updated on its own. When a
  YouTube download fails because it is too old, the program updates its own copy and tries once more.
- The preferences in 「設定」 start with their default values and have to be set once more.
- The program runs on 64-bit Windows only. The previous version can still be started from its
  [source code](https://github.com/AndyL1n/mirrorbeat/tree/v1.1.0) on other systems.
- The Python command line (`mirror_beat.py`) gets no further updates.
- The complete package is MIT now. 1.1.0 had to be distributed under GPL-3.0 because of the HEIC decoder it contained.

**Fixed**

- With FFmpeg 9.1, the export never finished when a mono song had bass right after silence.
- A piece cut from a mono song is no longer 3 dB quieter than the song.
- DLL files lying next to an opened project are never loaded.

**Installing and upgrading**

- Unzip into a new folder and run `MirrorBeat.exe`. The folder of 1.1.0 can be deleted afterwards.
- If FFmpeg is missing, choose 「一鍵安裝」 when the program asks. An installed FFmpeg is found by itself.
- Projects, the music library and the crash backups are used as they are. 1.1.0 cannot open projects saved
  by 2.0.0, so save under a new name if you still need the old version.
- The program is not code-signed yet, so Windows SmartScreen or antivirus software may show a warning. The
  [README](https://github.com/AndyL1n/mirrorbeat#防毒軟體跳出警告) explains why and how to verify the download.

### 繁體中文

MirrorBeat 改以 Rust 寫成，視窗也換成傳統剪輯軟體的多軌版面。

**新增**

- 多軌時間軸：文字、子畫面、主畫面與音樂。片段可以在軌道上搬動、裁切、拉長與分割，並吸住拍點與切點。
- 影片可以和照片一起使用，有底片、即時預覽與自己的聲音。
- 音樂可以從素材庫拖到軌道上。好幾首可以一起播放，各自調整音量與淡入淡出。
- 標題可以有很多個，各自決定出現的時間。
- 一鍵安裝 FFmpeg：第一次開啟時會詢問，不必打指令，也不必重新開啟程式。yt-dlp 與 Deno 在第一次從 YouTube 下載時一起裝好。
  電腦上已經有的會直接沿用。這些程式都來自官方的發行頁，SHA-256 相符才會解開。
- 下載檔案小了很多（約 9 MB，原本 108 MB），程式只有一個檔案，不再有 `_internal` 資料夾。
- 即時預覽按下去就開始播放，不必先試算整支影片。音樂開始或停下來時不再有「啪」的一聲。
- 使用大尺寸照片時，輸出需要的記憶體約是原本的一半。
- 在照片上按右鍵，可以重新偵測、標記沒問題、設為不輸出、在檔案總管中顯示或移除。
- 按 `Space` 播放與暫停，按 `S` 分割片段，按 `Ctrl+E` 輸出影片。
- 新的命令列工具 `mirrorbeat.exe` 不開視窗就能輸出、檢查與複製專案，也能用 `install-tools` 安裝上面三個程式。目前需要從原始碼建置。

**變更**

- [yt-dlp](https://github.com/yt-dlp/yt-dlp) 不再包在程式裡，可以單獨更新。從 YouTube 下載失敗、而且是 yt-dlp 太舊時，
  程式會更新自己安裝的那一份，再試一次。
- 「設定」裡的偏好會回到預設值，需要重新設定一次。
- 只能在 64 位元的 Windows 上執行。其他系統仍然可以從[原始碼](https://github.com/AndyL1n/mirrorbeat/tree/v1.1.0)執行前一版。
- Python 版的命令列（`mirror_beat.py`）不再更新。
- 整個發行包都採用 MIT 授權。1.1.0 因為附帶的 HEIC 解碼器，需要依 GPL-3.0 散布。

**修正**

- 使用 FFmpeg 9.1 時，單聲道音樂在靜音後接低音會讓輸出永遠不結束。
- 從單聲道音樂剪出來的片段，音量不再比原曲小 3 dB。
- 放在專案旁邊的 DLL 不會被載入。

**安裝與更新**

- 解壓縮到新的資料夾，執行 `MirrorBeat.exe`。之後就可以刪除 1.1.0 的資料夾。
- 沒有 FFmpeg 時，在程式詢問時按「一鍵安裝」。已經安裝的會自動找到。
- 專案、音樂素材庫與當機備份都直接沿用。1.1.0 打不開 2.0.0 存的專案，還要用舊版時請另存新檔。
- 程式還沒有數位簽章，Windows SmartScreen 或防毒軟體可能會跳出警告。原因與驗證下載檔案的方法見
  [README](https://github.com/AndyL1n/mirrorbeat#防毒軟體跳出警告)。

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
