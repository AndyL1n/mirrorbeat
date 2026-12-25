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

const char *mb_core_version(void);

int32_t mb_analyze_beats(
    const float *samples,
    size_t len,
    bool has_bpm_override,
    double bpm_override,
    MbBeatsResult *out
);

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

void mb_free_beats_result(MbBeatsResult *result);
void mb_free_plan_result(MbPlanResult *result);
void mb_free_placement_result(MbPlacementResult *result);

#ifdef __cplusplus
}
#endif
