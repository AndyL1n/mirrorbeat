#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define MB_OK 0
#define MB_ERR_INPUT (-1)
#define MB_ERR_PANIC (-2)

typedef struct MbSpan {
    double start;
    double end;
} MbSpan;

typedef struct MbPlanResult {
    MbSpan *spans;
    size_t len;
    char *notice;
    char *error;
} MbPlanResult;

typedef struct MbBeatsResult {
    double bpm;
    double duration;
    double *beats;
    size_t len;
    char *error;
} MbBeatsResult;

typedef struct MbPlacementResult {
    uint32_t width;
    uint32_t height;
    int64_t x;
    int64_t y;
    /** 0 = Original, 1 = Area, 2 = Lanczos4 */
    uint8_t sampling;
    char *error;
} MbPlacementResult;

typedef struct MbDetectResult {
    bool found;
    double x;
    double y;
    double radius;
    double confidence;
    char *error;
} MbDetectResult;

/**
 * 回傳核心版本字串（UTF-8、以 NUL 結尾，靜態生命週期）。
 * 呼叫端不可對回傳指標呼叫 free() 或任何釋放函式。
 */
const char *mb_core_version(void);

/** 回傳拍點分析方法的版本，可和已儲存的拍點一起記錄。 */
uint32_t mb_beats_version(void);

/**
 * 分析單聲道 float 波形的速度（BPM）與拍點時間（秒）。
 *
 * - 取樣率固定為 22,050 Hz（單聲道 f32 PCM）。
 * - 拍點會跟著歌曲中途的變速走；bpm 是整首的代表速度。
 * - bpm_override 是速度的參考，用來避免抓成半速或倍速，局部速度仍然可以不同。
 * - out 可指向未初始化記憶體；若重複使用同一個 MbBeatsResult，再次呼叫前必須先呼叫
 *   mb_free_beats_result()，否則會造成記憶體洩漏。
 * - 使用完畢後（無論成功或失敗，只要 out 非 NULL）須呼叫 mb_free_beats_result() 釋放
 *   beats 與 error；不可直接對內部欄位呼叫系統 free()。
 */
int32_t mb_analyze_beats(
    const float *samples,
    size_t len,
    bool has_bpm_override,
    double bpm_override,
    MbBeatsResult *out
);

/**
 * 依拍點時間表（秒）計算每張照片的起訖時間。
 *
 * - out 可指向未初始化記憶體；若重複使用同一個 MbPlanResult，再次呼叫前必須先呼叫
 *   mb_free_plan_result()，否則會造成記憶體洩漏。
 * - 使用完畢後須呼叫 mb_free_plan_result() 釋放 spans、notice 與 error；
 *   不可直接對內部欄位呼叫系統 free()。
 */
int32_t mb_plan_beats(
    double duration,
    size_t photos,
    uint32_t beats_per_photo,
    const uint32_t *holds,
    size_t holds_len,
    bool fill_audio,
    const double *beats,
    size_t beats_len,
    ptrdiff_t offset,
    bool fit,
    MbPlanResult *out
);

/**
 * 依固定節奏（BPM 或每張秒數）計算每張照片的起訖時間。
 *
 * - out 可指向未初始化記憶體；若重複使用同一個 MbPlanResult，再次呼叫前必須先呼叫
 *   mb_free_plan_result()，否則會造成記憶體洩漏。
 * - 使用完畢後須呼叫 mb_free_plan_result() 釋放 spans、notice 與 error；
 *   不可直接對內部欄位呼叫系統 free()。
 */
int32_t mb_plan_uniform(
    double duration,
    size_t photos,
    uint32_t beats_per_photo,
    const uint32_t *holds,
    size_t holds_len,
    bool fill_audio,
    bool has_bpm,
    double bpm,
    bool has_step,
    double step,
    double offset_seconds,
    MbPlanResult *out
);

/**
 * 計算主體等比對齊後的整數像素放置位置與縮放尺寸。
 *
 * - out 可指向未初始化記憶體；若重複使用同一個 MbPlacementResult，再次呼叫前必須先呼叫
 *   mb_free_placement_result()，否則會造成記憶體洩漏。
 * - 使用完畢後須呼叫 mb_free_placement_result() 釋放 error；
 *   不可直接對內部欄位呼叫系統 free()。
 */
int32_t mb_compute_placement(
    uint32_t source_width,
    uint32_t source_height,
    uint32_t canvas_width,
    uint32_t canvas_height,
    double subject_x,
    double subject_y,
    double subject_radius,
    bool has_target,
    double target_x,
    double target_y,
    double target_radius,
    MbPlacementResult *out
);

/**
 * 從緊密排列的 RGBA8888 原始像素自動偵測圓形主體。
 *
 * - rgba 為緊密排列的 sRGB RGBA8888 像素緩衝區（每像素 4 位元組，依序為 R、G、B、A，無列尾填充），
 *   len 必須等於 width * height * 4；單邊上限為 65,535、總像素上限為 178,956,970。
 * - 找不到圓形主體時仍回傳 MB_OK，並將 out->found 設為 false。
 * - out 可指向未初始化記憶體；若重複使用同一個 MbDetectResult，再次呼叫前必須先呼叫
 *   mb_free_detect_result()，否則會造成記憶體洩漏。
 * - 使用完畢後須呼叫 mb_free_detect_result() 釋放 error；
 *   不可直接對內部欄位呼叫系統 free()。
 */
int32_t mb_detect_circle(
    const uint8_t *rgba,
    size_t len,
    uint32_t width,
    uint32_t height,
    MbDetectResult *out
);

/** 釋放 MbBeatsResult 內部由核心配置的記憶體並將欄位歸零；傳入 NULL 或重複呼叫皆安全。 */
void mb_free_beats_result(MbBeatsResult *result);
/** 釋放 MbPlanResult 內部由核心配置的記憶體並將欄位歸零；傳入 NULL 或重複呼叫皆安全。 */
void mb_free_plan_result(MbPlanResult *result);
/** 釋放 MbPlacementResult 內部由核心配置的記憶體並將欄位歸零；傳入 NULL 或重複呼叫皆安全。 */
void mb_free_placement_result(MbPlacementResult *result);
/** 釋放 MbDetectResult 內部由核心配置的記憶體並將欄位歸零；傳入 NULL 或重複呼叫皆安全。 */
void mb_free_detect_result(MbDetectResult *result);

#ifdef __cplusplus
}
#endif
