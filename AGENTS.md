# Project rules for AI assistants

These rules apply to every AI tool and every contributor working in this repository.
They record decisions the maintainer has already made. Do not reopen them without being asked.

MirrorBeat is a Windows desktop tool that aligns a round subject across many photos and cuts them to
the beat of a song. It is written in Rust and meant to be used by the public.

- The core crate in [`src/`](src) contains everything that needs no window and builds the command line
  tool `mirrorbeat.exe`. The crate in [`desktop/`](desktop) contains the interface (egui) and builds
  `MirrorBeat.exe`.
- FFmpeg, yt-dlp and Deno are separate programs. They are not part of the package; the program installs them
  when they are missing and the user agrees (section 5).
- [`python/`](python) contains the previous version, 1.1.0. It gets no further updates. It stays as the
  reference for `python/tests/test_rust_*.py`, so do not change what it produces.
- [`scripts/`](scripts) packages the program and generates the license list, the icon and the pictures.
- Keep the root folder tidy: only files that have to be there. Everything else goes into a folder.
- The macOS desktop build is paused since 2026-12-24; do not work on it until the maintainer asks for it.
  The iOS core (`ffi` feature and C ABI in [`src/ffi.rs`](src/ffi.rs) and [`ffi/`](ffi)) is active and may
  continue to be developed.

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
- Add user-visible changes to `Unreleased` in `CHANGELOG.md`, in English and Traditional Chinese.
- If the change is visible in the UI, regenerate the pictures with `python scripts/make_media.py`. The steps
  it records are in `desktop/src/tests/media.rs`.
- **Never use the maintainer's or any user's own photos, music, project files, file names, places,
  dates or measurements** in documents, pictures, tests, commit messages or examples.
  Use generated material only (`scripts/make_media.py`, `desktop/src/selftest.rs`).
- Link to files, sections and external tools instead of only naming them.

## 4. Privacy and security

- No personal paths, user names, e-mail addresses or machine-specific settings in tracked files.
- Nothing about the user or their project may be sent to an outside service without approval.
  This includes uploading builds to online virus scanners.
- Project files, media, video titles and URLs are untrusted input:
  - Read photos through `photo::open_photo`, and pass media to FFmpeg through `ffmpeg::media_input`.
  - Validate project values in `project::load`. Never touch a path from a project file before
    `resolve` in `src/project.rs` has accepted it.
  - Show text from outside as plain text, and never build a shell command from it.
  - Locate executables by absolute path. Never search the current directory.
- Delete only files this program can prove it created. Check first, follow no links.
- Every security fix gets a test that fails without the fix.

## 5. Portability

- Do not hard-code the environment. Detect capabilities by trying them (`encoders::detect` runs a real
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
- Resample at most once: area averaging down, Lanczos4 up (`src/resample.rs`), whole-pixel placement.
  At 100 % the subject must be pixel-identical to the source.
- Never stretch: x and y always share one scale factor.
- Convert photos to sRGB through their ICC profile. Encode as BT.709 and tag it.
- Previews must match the final output. They share the same code (`src/fx.rs`, `src/overlay.rs`).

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
  video was already rendered and nothing has changed since.
- Imported music is always kept in the music library: the complete original on top, any number of
  clips below it. Clips can be reused, added, edited and deleted. Never store only the trimmed part.
- The default output name is `yyyy_MM_dd_HH_mm`, configurable in Settings.
- Settings such as fast output and GPU encoding belong to the machine, not to the project file.

## 8. Project files

- Projects keep byte-for-byte copies of their media, the full original song and the selected range,
  so they stay editable after the originals are moved or deleted.
- When the format changes, raise `VERSION` in `src/project.rs`, keep older files opening with sensible
  defaults, and test both.
- Write files through a temporary name and rename, so a crash never leaves a broken file.
- The music library lives in the user's data folder, not in the cache, and "clear cache" never touches
  it. Projects work on their own copy, so editing or deleting library items never changes a project.

## 9. Building and testing

- Release builds are folder builds (`python scripts/build.py`), described in
  [docs/building.md](docs/building.md). A single self-extracting file triggers antivirus heuristics and
  leaves files behind when it is killed.
- The version number is written in one place: `[workspace.package]` in `Cargo.toml`.
- Third-party actions in the workflows stay pinned to a commit hash.
- Do not try to evade antivirus software. Remove the cause: unpacking, missing version information,
  missing signature, unused components.
- Before handing over a change, run `cargo test --workspace --release --locked`,
  `cargo clippy --workspace --all-targets` and every `python/tests/test_rust_*.py`. Before handing over
  a build, also run `MirrorBeat.exe --selftest report.json`; `scripts/build.py` does that with the package
  it made.
- The other scripts in `python/tests/` test the previous version. They only matter when its files change.
- Tests must not touch the user's settings, temp files or projects, must not play sound and must not
  open windows on the desktop.
- Measure before and after a performance change and report both numbers.
- Never close a running copy of the program that belongs to the user.

## 10. Code

- Comments explain *why*, not *what*. Match the style of the surrounding file.
- Keep image, audio, project and planning logic in the core crate, so the interface and the command line
  share it.
- Prefer the standard library and existing dependencies. `Cargo.lock` fixes every version; build with
  `--locked`.
- The source and the package are MIT, so nothing that would put the package under the GPL or LGPL may be
  linked in. After changing a dependency, run `python scripts/licenses.py`: it updates
  `THIRD_PARTY_NOTICES.md` and stops at licenses nobody has checked yet.

## 11. Changes and releases

Follow these steps in this order. The commands are in [docs/building.md](docs/building.md#發行新版本).

1. **Change:** start a branch from an up-to-date `main` for every feature or fix, and open a pull request.
   Never commit to `main` directly. The pull request is tested and packaged by GitHub Actions.
2. **Try:** give the maintainer the package from that run (artifact `MirrorBeat-windows-x64`), and say what
   changed and what was not tested. Merge with a merge commit, and only when every check has passed.
3. **Prepare:** raise the version in `Cargo.toml` and `Cargo.lock`, and move `Unreleased` in `CHANGELOG.md` to the new
   version with today's date. This also goes through a pull request.
4. **Publish:** push the tag `v<version>` on `main` **only after the maintainer has explicitly agreed to publish that
   version**. Agreement to a change, a merge or an earlier version does not count. Merging never publishes.
5. **Check:** wait for the Release workflow, then confirm that the release has the zip and its `.sha256` and that they match.

- Versions: a fix raises the last number (2.0.**1**), a new feature the middle one (2.**1**.0), and a redesign or
  incompatible change the first (**3**.0.0). A higher project file format alone is at least a new feature.
- Published files come from GitHub Actions only. Never upload a local build: it contains the builder's user name and
  cannot be traced to the source code.
- Never move or reuse a published tag, and never replace its files. Fix a bad release with a new version.
- Releases are not signed. Code signing is on hold since 2026-12-25; do not work on it until the maintainer asks for it.
- Remove build caches, test leftovers and merged branches afterwards. Look before deleting.
