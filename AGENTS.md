# Project rules for AI assistants

These rules apply to every AI tool and every contributor working in this repository.
They record decisions the maintainer has already made. Do not reopen them without being asked.

MirrorBeat is a desktop tool (PySide6 + OpenCV + ffmpeg) that aligns a round subject across many
photos and cuts them to the beat of a song. It is meant to be released as a public tool.

## 1. Communication

- Talk to the maintainer in Traditional Chinese (Taiwan usage).
- UI text, README and code comments are in Traditional Chinese. This file is in English.
- Report results honestly: say what was measured, what was not tested, and what failed.
  Correct an earlier claim as soon as it turns out to be wrong.

## 2. Commits

- Use Conventional Commits. The subject line is **English only**, imperative, at most 72 characters:
  `<type>: <summary>` or `<type>(<scope>): <summary>`.
- Allowed types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `revert`.
- The body describes the change in detail **twice**: an `English` section, then a `繁體中文`
  section with the same content.
- One topic per commit. Do not mix a fix, a feature and a build change.
- Commit or push only when the maintainer asks for it. Never rewrite published history, force-push
  or change the repository's visibility without explicit approval.

```
fix: keep the last photo from outlasting the planned end

English
- Pass the exact duration to ffmpeg, so the video stops where the plan stops.

繁體中文
- 把確切長度傳給 ffmpeg，影片會停在排定的時間。
```

## 3. Documentation

- Every change to a feature, option, shortcut, default or file format updates the README and any
  other affected document **in the same commit**.
- If the change is visible in the UI, regenerate the pictures with `python docs/make_media.py`.
- **Never use the maintainer's or any user's own photos, music, project files, file names, places,
  dates or measurements** in documents, pictures, tests, commit messages or examples.
  Use generated material only (`docs/make_media.py`, `make_test_assets.py`).
- Link to files, sections and external tools instead of only naming them.

- Add user-visible changes to `Unreleased` in `CHANGELOG.md`, in English and Traditional Chinese.

## 4. Privacy and security

- No personal paths, user names, e-mail addresses or machine-specific settings in tracked files.
- Nothing about the user or their project may be sent to an outside service without approval.
  This includes uploading builds to online virus scanners.
- Project files, media, video titles and URLs are untrusted input:
  - Read photos through `pipeline.open_image`, and pass media to ffmpeg through `pipeline.ff_input`.
  - Validate project values in `project.load`. Never touch a path from a project file before
    `_resolve` has accepted it.
  - Never let outside text reach a rich-text widget. Use `msgbox.QMessageBox`, plain-text labels
    or `html.escape`.
  - Locate executables by absolute path. Never search the current directory.
- Delete only files this program can prove it created. Check first, follow no links.
- Every security fix gets a case in `_test/test_security.py` that fails without the fix.

## 5. Portability

- Do not hard-code the environment. Detect capabilities by trying them (`encoders.detect` runs a real
  test encode) instead of checking a GPU model, a driver version or an installation path.
- Always have a fallback, and tell the user when it is used.
- Never install drivers or system software for the user. Explain, and link to the official page.
- FFmpeg, yt-dlp and Deno are the exception the maintainer asked for: when one is missing, one click installs it.
  Download only the official release and only after a click that says what will be downloaded. Compare the
  SHA-256 before anything is unpacked or run, and keep the files in MirrorBeat's own folder (`src/tools.rs`).
  Never change `PATH`, other installed copies or system settings for this, and ask before adding another program.
- State clearly which platforms and hardware have not been tested.

## 6. Image and video quality

- The original file is the reference. Do not argue about whether it is "really" original.
- Resample at most once: `INTER_AREA` down, `LANCZOS4` up, whole-pixel placement.
  At 100 % the subject must be pixel-identical to the source.
- Never stretch: x and y always share one scale factor.
- Convert photos to sRGB through their ICC profile. Encode as BT.709 and tag it.
- Previews must match the final output. They share the same code (`fx.compose`, `overlay.paint`).

## 7. UI decisions

- Say 「主體」 in the UI, not 「鏡子」.
- Both previews stay pinned above the settings, which scroll separately. The preview height is
  draggable.
- Positions are edited with the mouse on the preview. Dragging snaps to the centre lines; `Alt`
  disables snapping. 「置中 X」 and 「置中 Y」 are separate buttons.
- Preview and render are two separate buttons.
- Render progress is shown in a pop-up dialog only, not in the main window.
- Anything slow runs in the background with progress. The window must never look frozen.
- Every edit can be undone and redone. One gesture is one step.
- Effects, fades and performance options have an on/off switch and adjustable parameters.
- Closing, starting a new project and opening another one ask about unsaved work, or save automatically if a
  video was already rendered.
- Imported music is always kept in the music library: the complete original on top, any number of
  clips below it. Clips can be reused, added, edited and deleted. Never store only the trimmed part.
- The default output name is `yyyy_MM_dd_HH_mm`, configurable in Settings.
- Settings such as fast output and GPU encoding belong to the machine, not to the project file.

## 8. Project files

- Projects keep byte-for-byte copies of their media, the full original song and the selected range,
  so they stay editable after the originals are moved or deleted.
- When the format changes, raise `project.VERSION`, keep older files opening with sensible defaults,
  and test both.
- Write files through a temporary name and rename, so a crash never leaves a broken file.

- The music library lives in the user's data folder, not in the cache, and "clear cache" never touches
  it. Projects work on their own copy, so editing or deleting library items never changes a project.

## 9. Building and testing

- Release builds are folder builds (`python build_exe.py`). A single self-extracting file triggers
  antivirus heuristics and leaves files behind when it is killed.
- Package the Rust version with `python build_rust.py`. After changing Rust dependencies, run
  `python rust_licenses.py`.
- Pushing a `v*` tag publishes a release (`.github/workflows/release.yml`). Do that only when the
  maintainer asks for it. Third-party actions stay pinned to a commit hash.
- Do not try to evade antivirus software. Remove the cause: unpacking, missing version information,
  missing signature, unused components.
- Before handing over a change, run every script in `_test/`. Before handing over a build, also run
  `MirrorBeat.exe --selftest report.json`.
- Tests must not touch the user's settings, temp files or projects, must not play sound and must not
  open windows on the desktop.
- Measure before and after a performance change and report both numbers.
- Never close a running copy of the program that belongs to the user.

## 10. Code

- Comments explain *why*, not *what*. Match the style of the surrounding file.
- Keep image, audio and planning logic out of `gui.py`, so the command line can share it.
- Prefer the standard library and existing dependencies. Pin release versions in
  `requirements-build.txt`.
- The source is MIT. When a bundled dependency changes, update `THIRD_PARTY_NOTICES.md` and check that
  its license is compatible with distributing the build under GPL-3.0.
