//! 給原生 App（例如 iOS Swift）呼叫的穩定 C ABI。
//!
//! 只暴露純演算法核心（圓形偵測、拍點偵測、排程、對齊計算），不帶入檔案系統、影像解碼或 FFmpeg。
//! 每個進入點都攔截 panic，避免跨越 C ABI 邊界導致未定義行為。

use crate::alignment::{self, Circle, Sampling, Size};
use crate::beats::{self, Analysis};
use crate::detect;
use crate::planner::{self, Schedule, Span};
use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::slice;

pub const MB_OK: i32 = 0;
pub const MB_ERR_INPUT: i32 = -1;
pub const MB_ERR_PANIC: i32 = -2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MbSpan {
    pub start: f64,
    pub end: f64,
}

#[repr(C)]
#[derive(Debug)]
pub struct MbPlanResult {
    pub spans: *mut MbSpan,
    pub len: usize,
    pub notice: *mut c_char,
    pub error: *mut c_char,
}

impl Default for MbPlanResult {
    fn default() -> Self {
        Self {
            spans: ptr::null_mut(),
            len: 0,
            notice: ptr::null_mut(),
            error: ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct MbBeatsResult {
    pub bpm: f64,
    pub duration: f64,
    pub beats: *mut f64,
    pub len: usize,
    pub error: *mut c_char,
}

impl Default for MbBeatsResult {
    fn default() -> Self {
        Self {
            bpm: 0.0,
            duration: 0.0,
            beats: ptr::null_mut(),
            len: 0,
            error: ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct MbPlacementResult {
    pub width: u32,
    pub height: u32,
    pub x: i64,
    pub y: i64,
    /// 0 = Original, 1 = Area, 2 = Lanczos4
    pub sampling: u8,
    pub error: *mut c_char,
}

impl Default for MbPlacementResult {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            x: 0,
            y: 0,
            sampling: 0,
            error: ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct MbDetectResult {
    pub found: bool,
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub confidence: f64,
    pub error: *mut c_char,
}

impl Default for MbDetectResult {
    fn default() -> Self {
        Self {
            found: false,
            x: 0.0,
            y: 0.0,
            radius: 0.0,
            confidence: 0.0,
            error: ptr::null_mut(),
        }
    }
}

fn to_c_string(message: impl AsRef<str>) -> *mut c_char {
    // 若訊息意外包含 NUL 字元，改以取代字元避免 CString 建構失敗。
    let text = message.as_ref();
    CString::new(text)
        .or_else(|_| CString::new(text.replace('\0', " ")))
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

/// 將外部傳入的指標與長度轉為 Rust slice，並驗證非空、對齊與總位元組長度上限。
///
/// # Safety
/// 若 `len > 0`，`ptr` 必須指向至少 `len` 個已初始化、生命週期涵蓋 `'a` 且期間不會被修改的 `T`。
unsafe fn slice_from_raw<'a, T>(ptr: *const T, len: usize) -> Result<&'a [T], &'static str> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err("傳入的陣列指標為空");
    }
    if !ptr.is_aligned() {
        return Err("傳入的陣列指標未對齊");
    }
    if !len
        .checked_mul(std::mem::size_of::<T>())
        .is_some_and(|bytes| bytes <= isize::MAX as usize)
    {
        return Err("傳入的陣列長度超出範圍");
    }
    // SAFETY: 已確認 len > 0、ptr 非空且對齊、總位元組數不超過 isize::MAX，
    // 其餘記憶體有效性由呼叫端依 Safety 契約保證。
    Ok(unsafe { slice::from_raw_parts(ptr, len) })
}

fn boxed_slice_into_raw<T>(values: Vec<T>) -> (*mut T, usize) {
    if values.is_empty() {
        return (ptr::null_mut(), 0);
    }
    let len = values.len();
    let ptr = Box::into_raw(values.into_boxed_slice()) as *mut T;
    (ptr, len)
}

unsafe fn free_boxed_slice<T>(ptr: *mut T, len: usize) {
    if !ptr.is_null() && len > 0 {
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(ptr, len)));
    }
}

unsafe fn free_c_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

fn write_plan(out: &mut MbPlanResult, result: Result<planner::Plan, &'static str>) -> i32 {
    match result {
        Ok(plan) => {
            let spans: Vec<MbSpan> = plan
                .spans
                .into_iter()
                .map(|Span { start, end }| MbSpan { start, end })
                .collect();
            let (ptr, len) = boxed_slice_into_raw(spans);
            *out = MbPlanResult {
                spans: ptr,
                len,
                notice: plan.notice.map(to_c_string).unwrap_or(ptr::null_mut()),
                error: ptr::null_mut(),
            };
            MB_OK
        }
        Err(message) => {
            *out = MbPlanResult {
                error: to_c_string(message),
                ..MbPlanResult::default()
            };
            MB_ERR_INPUT
        }
    }
}

/// 回傳核心版本字串（靜態生命週期，呼叫端不可釋放）。
#[no_mangle]
pub extern "C" fn mb_core_version() -> *const c_char {
    static VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
    VERSION.as_ptr().cast()
}

/// 回傳拍點分析方法的版本，供呼叫端判斷已儲存的拍點是否需要重算。
#[no_mangle]
pub extern "C" fn mb_beats_version() -> u32 {
    beats::VERSION
}

/// 分析 22,050 Hz 單聲道 f32 波形的速度與拍點時間（秒）。拍點會跟著歌曲中途的變速走，
/// `bpm_override` 是速度的參考，用來避免抓成半速或倍速。
///
/// # Safety
/// 若 `len > 0`，`samples` 必須指向至少 `len` 個已初始化且對齊的 `f32`。
/// `out` 必須是可寫且對齊的有效指標（可指向未初始化記憶體；重複使用前須先呼叫 `mb_free_beats_result`）。
#[no_mangle]
pub unsafe extern "C" fn mb_analyze_beats(
    samples: *const f32,
    len: usize,
    has_bpm_override: bool,
    bpm_override: f64,
    out: *mut MbBeatsResult,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return MB_ERR_INPUT;
    }
    // 先以 ptr::write 初始化，避免對呼叫端未初始化的 out 建立 &mut 引用。
    out.write(MbBeatsResult::default());
    let out = &mut *out;
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: 呼叫端依 mb_analyze_beats 的 Safety 契約保證 samples 有效。
        let waveform = unsafe { slice_from_raw(samples, len) }?;
        beats::analyse(waveform, has_bpm_override.then_some(bpm_override))
    }));
    match status {
        Ok(Ok(Analysis { bpm, duration, beats })) => {
            let (ptr, len) = boxed_slice_into_raw(beats);
            *out = MbBeatsResult {
                bpm,
                duration,
                beats: ptr,
                len,
                error: ptr::null_mut(),
            };
            MB_OK
        }
        Ok(Err(message)) => {
            out.error = to_c_string(message);
            MB_ERR_INPUT
        }
        Err(_) => {
            out.error = to_c_string("核心執行發生非預期錯誤");
            MB_ERR_PANIC
        }
    }
}

/// 依拍點時間表計算照片的起訖時間。
///
/// # Safety
/// `holds` 與 `beats` 若長度大於零，必須指向已初始化且對齊的陣列；
/// `out` 必須是可寫且對齊的有效指標（可指向未初始化記憶體；重複使用前須先呼叫 `mb_free_plan_result`）。
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mb_plan_beats(
    duration: f64,
    photos: usize,
    beats_per_photo: u32,
    holds: *const u32,
    holds_len: usize,
    fill_audio: bool,
    beats: *const f64,
    beats_len: usize,
    offset: isize,
    fit: bool,
    out: *mut MbPlanResult,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return MB_ERR_INPUT;
    }
    // 先以 ptr::write 初始化，避免對呼叫端未初始化的 out 建立 &mut 引用。
    out.write(MbPlanResult::default());
    let out = &mut *out;
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: 呼叫端依 mb_plan_beats 的 Safety 契約保證 holds 與 beats 有效。
        let holds = unsafe { slice_from_raw(holds, holds_len) }?;
        let beats = unsafe { slice_from_raw(beats, beats_len) }?;
        let schedule = Schedule {
            duration,
            photos,
            beats_per_photo,
            holds,
            fill_audio,
        };
        planner::align_to_beats(&schedule, beats, offset, fit)
    }));
    match status {
        Ok(result) => write_plan(out, result),
        Err(_) => {
            out.error = to_c_string("核心執行發生非預期錯誤");
            MB_ERR_PANIC
        }
    }
}

/// 依固定節奏（BPM 或每張秒數）計算照片的起訖時間。
///
/// # Safety
/// `holds` 若長度大於零，必須指向已初始化且對齊的陣列；
/// `out` 必須是可寫且對齊的有效指標（可指向未初始化記憶體；重複使用前須先呼叫 `mb_free_plan_result`）。
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mb_plan_uniform(
    duration: f64,
    photos: usize,
    beats_per_photo: u32,
    holds: *const u32,
    holds_len: usize,
    fill_audio: bool,
    has_bpm: bool,
    bpm: f64,
    has_step: bool,
    step: f64,
    offset_seconds: f64,
    out: *mut MbPlanResult,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return MB_ERR_INPUT;
    }
    // 先以 ptr::write 初始化，避免對呼叫端未初始化的 out 建立 &mut 引用。
    out.write(MbPlanResult::default());
    let out = &mut *out;
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: 呼叫端依 mb_plan_uniform 的 Safety 契約保證 holds 有效。
        let holds = unsafe { slice_from_raw(holds, holds_len) }?;
        let schedule = Schedule {
            duration,
            photos,
            beats_per_photo,
            holds,
            fill_audio,
        };
        planner::uniform(
            &schedule,
            has_bpm.then_some(bpm),
            has_step.then_some(step),
            offset_seconds,
        )
    }));
    match status {
        Ok(result) => write_plan(out, result),
        Err(_) => {
            out.error = to_c_string("核心執行發生非預期錯誤");
            MB_ERR_PANIC
        }
    }
}

/// 計算主體等比對齊後的整數像素放置位置與縮放尺寸。
///
/// # Safety
/// `out` 必須是可寫且對齊的有效指標（可指向未初始化記憶體；重複使用前須先呼叫 `mb_free_placement_result`）。
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mb_compute_placement(
    source_width: u32,
    source_height: u32,
    canvas_width: u32,
    canvas_height: u32,
    subject_x: f64,
    subject_y: f64,
    subject_radius: f64,
    has_target: bool,
    target_x: f64,
    target_y: f64,
    target_radius: f64,
    out: *mut MbPlacementResult,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return MB_ERR_INPUT;
    }
    // 先以 ptr::write 初始化，避免對呼叫端未初始化的 out 建立 &mut 引用。
    out.write(MbPlacementResult::default());
    let out = &mut *out;
    let status = catch_unwind(AssertUnwindSafe(|| {
        let source = Size {
            width: source_width,
            height: source_height,
        };
        let canvas = Size {
            width: canvas_width,
            height: canvas_height,
        };
        let subject = Circle {
            x: subject_x,
            y: subject_y,
            radius: subject_radius,
        };
        let target = has_target.then_some(Circle {
            x: target_x,
            y: target_y,
            radius: target_radius,
        });
        alignment::placement(source, canvas, subject, target)
    }));
    match status {
        Ok(Ok(placement)) => {
            let sampling = match placement.sampling {
                Sampling::Original => 0,
                Sampling::Area => 1,
                Sampling::Lanczos4 => 2,
            };
            *out = MbPlacementResult {
                width: placement.size.width,
                height: placement.size.height,
                x: placement.x,
                y: placement.y,
                sampling,
                error: ptr::null_mut(),
            };
            MB_OK
        }
        Ok(Err(message)) => {
            out.error = to_c_string(message);
            MB_ERR_INPUT
        }
        Err(_) => {
            out.error = to_c_string("核心執行發生非預期錯誤");
            MB_ERR_PANIC
        }
    }
}

/// 從緊密排列的 RGBA8888 原始像素自動偵測圓形主體。
///
/// # Safety
/// 若 `len > 0`，`rgba` 必須指向至少 `len` 個已初始化的 `u8`（且須等於 `width * height * 4`）。
/// `out` 必須是可寫且對齊的有效指標（可指向未初始化記憶體；重複使用前須先呼叫 `mb_free_detect_result`）。
#[no_mangle]
pub unsafe extern "C" fn mb_detect_circle(
    rgba: *const u8,
    len: usize,
    width: u32,
    height: u32,
    out: *mut MbDetectResult,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return MB_ERR_INPUT;
    }
    // 先以 ptr::write 初始化，避免對呼叫端未初始化的 out 建立 &mut 引用。
    out.write(MbDetectResult::default());
    let out = &mut *out;
    let status = catch_unwind(AssertUnwindSafe(|| {
        if rgba.is_null() {
            return Err("傳入的陣列指標為空");
        }
        if width == 0 || height == 0 {
            return Err("影像尺寸必須大於零");
        }
        if width > detect::MAX_SIDE
            || height > detect::MAX_SIDE
            || u64::from(width) * u64::from(height) > detect::MAX_PIXELS
        {
            return Err("影像尺寸超出上限");
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|&bytes| bytes <= isize::MAX as usize)
            .ok_or("影像尺寸超出上限")?;
        if len != expected {
            return Err("像素緩衝區長度與尺寸不符");
        }
        // SAFETY: 已確認 len == width * height * 4 > 0、rgba 非空且總位元組數不超過 isize::MAX，
        // slice_from_raw 會再檢查對齊與長度上限；其餘記憶體有效性由呼叫端依 Safety 契約保證。
        let pixels = unsafe { slice_from_raw(rgba, len) }?;
        detect::detect_rgba(pixels, Size { width, height })
    }));
    match status {
        Ok(Ok(Some(found))) => {
            *out = MbDetectResult {
                found: true,
                x: found.circle.x,
                y: found.circle.y,
                radius: found.circle.radius,
                confidence: found.confidence,
                error: ptr::null_mut(),
            };
            MB_OK
        }
        Ok(Ok(None)) => MB_OK,
        Ok(Err(message)) => {
            out.error = to_c_string(message);
            MB_ERR_INPUT
        }
        Err(_) => {
            out.error = to_c_string("核心執行發生非預期錯誤");
            MB_ERR_PANIC
        }
    }
}

/// 釋放 `MbBeatsResult` 內部配置的記憶體並將欄位歸零。
///
/// # Safety
/// `result` 必須為空指標或先前由 `mb_analyze_beats` 填寫的結構。
#[no_mangle]
pub unsafe extern "C" fn mb_free_beats_result(result: *mut MbBeatsResult) {
    if result.is_null() {
        return;
    }
    let result = &mut *result;
    free_boxed_slice(result.beats, result.len);
    free_c_string(result.error);
    *result = MbBeatsResult::default();
}

/// 釋放 `MbPlanResult` 內部配置的記憶體並將欄位歸零。
///
/// # Safety
/// `result` 必須為空指標或先前由 `mb_plan_beats` 或 `mb_plan_uniform` 填寫的結構。
#[no_mangle]
pub unsafe extern "C" fn mb_free_plan_result(result: *mut MbPlanResult) {
    if result.is_null() {
        return;
    }
    let result = &mut *result;
    free_boxed_slice(result.spans, result.len);
    free_c_string(result.notice);
    free_c_string(result.error);
    *result = MbPlanResult::default();
}

/// 釋放 `MbPlacementResult` 內的錯誤字串並將欄位歸零。
///
/// # Safety
/// `result` 必須為空指標或先前由 `mb_compute_placement` 填寫的結構。
#[no_mangle]
pub unsafe extern "C" fn mb_free_placement_result(result: *mut MbPlacementResult) {
    if result.is_null() {
        return;
    }
    let result = &mut *result;
    free_c_string(result.error);
    *result = MbPlacementResult::default();
}

/// 釋放 `MbDetectResult` 內的錯誤字串並將欄位歸零。
///
/// # Safety
/// `result` 必須為空指標或先前由 `mb_detect_circle` 填寫的結構。
#[no_mangle]
pub unsafe extern "C" fn mb_free_detect_result(result: *mut MbDetectResult) {
    if result.is_null() || !result.is_aligned() {
        return;
    }
    let result = &mut *result;
    free_c_string(result.error);
    *result = MbDetectResult::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onset;
    use std::ffi::CStr;

    #[test]
    fn exposes_package_version() {
        let version = unsafe { CStr::from_ptr(mb_core_version()) }.to_str().unwrap();
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn exposes_beats_version_for_saved_analysis() {
        assert_eq!(mb_beats_version(), beats::VERSION);
    }

    #[test]
    fn analysed_tempo_change_reaches_the_beat_plan() {
        let rate = f64::from(onset::SAMPLE_RATE);
        let mut samples = vec![0.0; (32.0 * rate) as usize];
        let mut time = 0.3;
        while time < 31.9 {
            let start = (time * rate) as usize;
            for (i, sample) in samples[start..].iter_mut().take(512).enumerate() {
                let t = i as f32 / 512.0;
                *sample = (std::f32::consts::TAU * 32.0 * t).sin() * (-5.0 * t).exp();
            }
            time += if time < 10.0 { 0.75 } else { 0.375 };
        }
        let mut beats = MbBeatsResult::default();
        let mut plan = MbPlanResult::default();
        // SAFETY: 輸入陣列和輸出結構在兩次呼叫期間有效，用完才釋放。
        let cuts = unsafe {
            assert_eq!(mb_analyze_beats(samples.as_ptr(), samples.len(), true, 80.0, &mut beats), MB_OK);
            assert_eq!(mb_plan_beats(
                32.0, 33, 2, ptr::null(), 0, false, beats.beats, beats.len, 0, false, &mut plan,
            ), MB_OK);
            let cuts = std::slice::from_raw_parts(plan.spans, plan.len).to_vec();
            mb_free_plan_result(&mut plan);
            mb_free_beats_result(&mut beats);
            cuts
        };
        assert_eq!(cuts.len(), 33);
        for (window, length) in [(2.0..8.0, 1.5), (13.0..28.0, 0.75)] {
            let inside: Vec<_> = cuts.iter().filter(|span| window.contains(&span.start)).collect();
            assert!(!inside.is_empty());
            assert!(inside.iter().all(|span| (span.end - span.start - length).abs() < 0.07));
        }
    }

    #[test]
    fn plans_beats_and_uniform_and_frees_safely() {
        let beats = [0.5, 1.0, 1.5, 2.0, 2.5];
        let mut result = MbPlanResult::default();
        let code = unsafe {
            mb_plan_beats(
                4.0,
                2,
                2,
                ptr::null(),
                0,
                true,
                beats.as_ptr(),
                beats.len(),
                0,
                true,
                &mut result,
            )
        };
        assert_eq!(code, MB_OK);
        assert!(result.error.is_null());
        let spans = unsafe { slice::from_raw_parts(result.spans, result.len) };
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start, spans[0].end), (0.0, 1.5));
        assert_eq!((spans[1].start, spans[1].end), (1.5, 4.0));
        unsafe {
            mb_free_plan_result(&mut result);
            mb_free_plan_result(&mut result);
        }

        let holds = [0_u32, 4];
        let code = unsafe {
            mb_plan_uniform(
                4.0,
                2,
                2,
                holds.as_ptr(),
                holds.len(),
                false,
                false,
                0.0,
                true,
                1.0,
                0.0,
                &mut result,
            )
        };
        assert_eq!(code, MB_OK);
        let spans = unsafe { slice::from_raw_parts(result.spans, result.len) };
        assert_eq!((spans[0].start, spans[0].end), (0.0, 1.0));
        assert_eq!((spans[1].start, spans[1].end), (1.0, 3.0));
        assert!(!result.notice.is_null());
        unsafe { mb_free_plan_result(&mut result) };
    }

    #[test]
    fn analyzes_silence_and_rejects_null_nonempty_input() {
        let mut result = MbBeatsResult::default();
        let code = unsafe { mb_analyze_beats(ptr::null(), 10, false, 0.0, &mut result) };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!result.error.is_null());
        unsafe { mb_free_beats_result(&mut result) };

        let silence = vec![0.0_f32; onset::SAMPLE_RATE as usize];
        let code = unsafe {
            mb_analyze_beats(silence.as_ptr(), silence.len(), false, 0.0, &mut result)
        };
        assert_eq!(code, MB_OK);
        assert_eq!(result.bpm, 120.0);
        assert!((result.duration - 1.0).abs() < 1e-6);
        assert_eq!(result.len, 0);
        unsafe { mb_free_beats_result(&mut result) };
    }

    #[test]
    fn computes_placement_and_reports_invalid_circle() {
        let mut result = MbPlacementResult::default();
        let code = unsafe {
            mb_compute_placement(
                1000,
                1000,
                1080,
                1920,
                500.0,
                500.0,
                250.0,
                false,
                0.0,
                0.0,
                0.0,
                &mut result,
            )
        };
        assert_eq!(code, MB_OK);
        assert!(result.width > 1000 && result.height > 1000);
        assert_eq!(result.sampling, 2); // Lanczos4
        unsafe { mb_free_placement_result(&mut result) };

        let code = unsafe {
            mb_compute_placement(
                1000,
                1000,
                1080,
                1920,
                500.0,
                500.0,
                0.0,
                false,
                0.0,
                0.0,
                0.0,
                &mut result,
            )
        };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!result.error.is_null());
        unsafe { mb_free_placement_result(&mut result) };
    }

    #[test]
    fn rejects_unaligned_and_oversized_raw_slices() {
        let mut raw_bytes = [0_u8; 32];
        let unaligned_f32 = unsafe { raw_bytes.as_ptr().add(1) }.cast::<f32>();
        assert!(!unaligned_f32.is_aligned());
        assert!(unsafe { slice_from_raw(unaligned_f32, 1) }.is_err());

        let mut beats_result = MbBeatsResult::default();
        let code = unsafe { mb_analyze_beats(unaligned_f32, 1, false, 0.0, &mut beats_result) };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!beats_result.error.is_null());
        unsafe { mb_free_beats_result(&mut beats_result) };

        let valid_sample = 0.0_f32;
        let oversized_len = (isize::MAX as usize / std::mem::size_of::<f32>()) + 1;
        assert!(unsafe { slice_from_raw(&valid_sample, oversized_len) }.is_err());
        assert!(unsafe { slice_from_raw(&valid_sample, usize::MAX) }.is_err());

        let code = unsafe {
            mb_analyze_beats(&valid_sample, oversized_len, false, 0.0, &mut beats_result)
        };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!beats_result.error.is_null());
        unsafe { mb_free_beats_result(&mut beats_result) };

        let unaligned_f64 = unsafe { raw_bytes.as_ptr().add(1) }.cast::<f64>();
        assert!(!unaligned_f64.is_aligned());
        let mut plan_result = MbPlanResult::default();
        let code = unsafe {
            mb_plan_beats(
                4.0,
                2,
                2,
                ptr::null(),
                0,
                true,
                unaligned_f64,
                2,
                0,
                true,
                &mut plan_result,
            )
        };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!plan_result.error.is_null());
        unsafe { mb_free_plan_result(&mut plan_result) };

        let unaligned_out = unsafe { raw_bytes.as_mut_ptr().add(1) }.cast::<MbPlacementResult>();
        assert!(!unaligned_out.is_aligned());
        let code = unsafe {
            mb_compute_placement(
                1000,
                1000,
                1080,
                1920,
                500.0,
                500.0,
                250.0,
                false,
                0.0,
                0.0,
                0.0,
                unaligned_out,
            )
        };
        assert_eq!(code, MB_ERR_INPUT);
    }

    #[test]
    fn initializes_uninitialized_out_structs_safely() {
        use std::mem::MaybeUninit;

        let silence = vec![0.0_f32; onset::SAMPLE_RATE as usize];
        let mut beats_out = MaybeUninit::<MbBeatsResult>::uninit();
        let code = unsafe {
            mb_analyze_beats(
                silence.as_ptr(),
                silence.len(),
                false,
                0.0,
                beats_out.as_mut_ptr(),
            )
        };
        assert_eq!(code, MB_OK);
        let mut beats_result = unsafe { beats_out.assume_init() };
        assert_eq!(beats_result.bpm, 120.0);
        unsafe { mb_free_beats_result(&mut beats_result) };

        let beats = [0.5, 1.0, 1.5, 2.0];
        let mut plan_out = MaybeUninit::<MbPlanResult>::uninit();
        let code = unsafe {
            mb_plan_beats(
                3.0,
                2,
                1,
                ptr::null(),
                0,
                false,
                beats.as_ptr(),
                beats.len(),
                0,
                false,
                plan_out.as_mut_ptr(),
            )
        };
        assert_eq!(code, MB_OK);
        let mut plan_result = unsafe { plan_out.assume_init() };
        assert_eq!(plan_result.len, 2);
        unsafe { mb_free_plan_result(&mut plan_result) };

        let mut uniform_out = MaybeUninit::<MbPlanResult>::uninit();
        let code = unsafe {
            mb_plan_uniform(
                3.0,
                2,
                1,
                ptr::null(),
                0,
                false,
                false,
                0.0,
                true,
                1.0,
                0.0,
                uniform_out.as_mut_ptr(),
            )
        };
        assert_eq!(code, MB_OK);
        let mut uniform_result = unsafe { uniform_out.assume_init() };
        assert_eq!(uniform_result.len, 2);
        unsafe { mb_free_plan_result(&mut uniform_result) };

        let mut placement_out = MaybeUninit::<MbPlacementResult>::uninit();
        let code = unsafe {
            mb_compute_placement(
                1000,
                1000,
                1080,
                1920,
                500.0,
                500.0,
                250.0,
                false,
                0.0,
                0.0,
                0.0,
                placement_out.as_mut_ptr(),
            )
        };
        assert_eq!(code, MB_OK);
        let mut placement_result = unsafe { placement_out.assume_init() };
        assert_eq!(placement_result.sampling, 2);
        unsafe { mb_free_placement_result(&mut placement_result) };

        let blank = vec![128_u8; 160 * 120 * 4];
        let mut detect_out = MaybeUninit::<MbDetectResult>::uninit();
        let code = unsafe {
            mb_detect_circle(
                blank.as_ptr(),
                blank.len(),
                160,
                120,
                detect_out.as_mut_ptr(),
            )
        };
        assert_eq!(code, MB_OK);
        let mut detect_result = unsafe { detect_out.assume_init() };
        assert!(!detect_result.found);
        assert!(detect_result.error.is_null());
        unsafe { mb_free_detect_result(&mut detect_result) };
    }

    #[test]
    fn detects_synthetic_circle_and_blank_image_via_ffi() {
        let (width, height) = (640_u32, 480_u32);
        let (cx, cy, radius) = (360.0_f64, 220.0_f64, 140.0_f64);
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                let distance = (f64::from(x) - cx).hypot(f64::from(y) - cy) / radius;
                let [r, g, b] = if (0.96..1.02).contains(&distance) {
                    [15, 15, 15]
                } else if distance < 1.0 {
                    let level = (150.0 + 90.0 * (1.0 - distance * distance).sqrt()) as u8;
                    [level, level, level]
                } else {
                    [65, (70.0 + 30.0 * (f64::from(x) / 120.0).sin()) as u8, 85]
                };
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }

        let mut result = MbDetectResult::default();
        let code = unsafe {
            mb_detect_circle(rgba.as_ptr(), rgba.len(), width, height, &mut result)
        };
        assert_eq!(code, MB_OK);
        assert!(result.found);
        assert!(result.error.is_null());
        assert!(result.confidence > 0.0 && result.confidence <= 1.0);
        let error = (result.x - cx)
            .hypot(result.y - cy)
            .max((result.radius - radius).abs());
        assert!(
            error <= radius * 0.1,
            "detected ({}, {}, r={}), expected ({cx}, {cy}, r={radius})",
            result.x,
            result.y,
            result.radius
        );
        unsafe {
            mb_free_detect_result(&mut result);
            mb_free_detect_result(&mut result);
        }
    }

    #[test]
    fn rejects_invalid_detect_circle_inputs() {
        let valid_pixel = [0_u8; 16];

        // out 為空指標或未對齊。
        let code = unsafe {
            mb_detect_circle(valid_pixel.as_ptr(), valid_pixel.len(), 2, 2, ptr::null_mut())
        };
        assert_eq!(code, MB_ERR_INPUT);

        let mut raw_bytes = [0_u8; 64];
        let unaligned_out = unsafe { raw_bytes.as_mut_ptr().add(1) }.cast::<MbDetectResult>();
        assert!(!unaligned_out.is_aligned());
        let code = unsafe {
            mb_detect_circle(valid_pixel.as_ptr(), valid_pixel.len(), 2, 2, unaligned_out)
        };
        assert_eq!(code, MB_ERR_INPUT);

        // rgba 為空指標。
        let mut result = MbDetectResult::default();
        let code = unsafe { mb_detect_circle(ptr::null(), 16, 2, 2, &mut result) };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!result.error.is_null());
        unsafe { mb_free_detect_result(&mut result) };

        let code = unsafe { mb_detect_circle(ptr::null(), 0, 2, 2, &mut result) };
        assert_eq!(code, MB_ERR_INPUT);
        assert!(!result.error.is_null());
        unsafe { mb_free_detect_result(&mut result) };

        // 零尺寸、超過單邊上限、超過總像素上限、超大長度與長度不符。
        let invalid_cases = [
            (valid_pixel.len(), 0, 2),
            (valid_pixel.len(), 2, 0),
            (valid_pixel.len(), detect::MAX_SIDE + 1, 1),
            (valid_pixel.len(), 20_000, 20_000),
            (usize::MAX, 2, 2),
            ((isize::MAX as usize) + 1, 2, 2),
            (12, 2, 2),
        ];
        for (len, width, height) in invalid_cases {
            let code = unsafe {
                mb_detect_circle(valid_pixel.as_ptr(), len, width, height, &mut result)
            };
            assert_eq!(code, MB_ERR_INPUT, "case len={len}, {width}x{height}");
            assert!(!result.found);
            assert!(!result.error.is_null());
            unsafe { mb_free_detect_result(&mut result) };
        }

        // 釋放函式對空指標與未對齊指標應安全忽略。
        unsafe {
            mb_free_detect_result(ptr::null_mut());
            mb_free_detect_result(unaligned_out);
        }
    }
}
