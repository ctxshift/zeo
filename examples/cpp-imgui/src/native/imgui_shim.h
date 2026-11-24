#ifndef ZEO_EXAMPLES_IMGUI_SHIM_H
#define ZEO_EXAMPLES_IMGUI_SHIM_H

#include <stdint.h>

/*
 * Reviewed C ABI shim over Dear ImGui (`imgui.h`).
 *
 * Raw `imgui.h` relies heavily on C++ function overloading, default arguments,
 * and by-value C++ value types (`ImVec2`, `ImVec4`) with user-declared
 * constructors, which sit outside Zeo's direct `cpp import` subset. Compiling
 * Dear ImGui and this shim via `[cpp].sources` keeps C++ translation units
 * cached incrementally across Zeo edits while exposing a flat, exception-safe
 * C ABI to Zeo.
 */

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ImGuiShimVec2 {
    float x;
    float y;
} ImGuiShimVec2;

typedef struct ImGuiShimRect {
    ImGuiShimVec2 min;
    ImGuiShimVec2 max;
} ImGuiShimRect;

typedef struct ImGuiShimDrawStats {
    int32_t valid;
    int32_t cmd_list_count;
    int32_t total_vtx_count;
    int32_t total_idx_count;
    ImGuiShimVec2 display_size;
} ImGuiShimDrawStats;

typedef struct ImGuiShimDrawVertex {
    ImGuiShimVec2 pos;
    ImGuiShimVec2 uv;
    uint32_t col;
} ImGuiShimDrawVertex;

enum {
    IMGUI_SHIM_OK = 0,
    IMGUI_SHIM_INVALID_ARG = 1,
    IMGUI_SHIM_ALLOC_FAIL = 2,
    IMGUI_SHIM_CPP_EXCEPTION = 3,
    IMGUI_SHIM_OUT_OF_RANGE = 4,
};

int32_t imgui_shim_version_num(void);
uint8_t *imgui_shim_create_context(uint8_t *out_status);
void imgui_shim_destroy_context(uint8_t *ctx);
int32_t imgui_shim_set_theme(uint8_t *ctx, int32_t theme);
int32_t imgui_shim_add_mouse_pos(uint8_t *ctx, float x, float y);
int32_t imgui_shim_add_mouse_button(uint8_t *ctx, int32_t button, int32_t down);
int32_t imgui_shim_new_frame(uint8_t *ctx, float width, float height, float dt);
int32_t imgui_shim_end_frame_discard(uint8_t *ctx);
ImGuiShimDrawStats imgui_shim_render(uint8_t *ctx, uint8_t *out_status);
ImGuiShimDrawVertex imgui_shim_get_draw_vertex(
    uint8_t *ctx,
    int32_t list_index,
    int32_t vertex_index,
    uint8_t *out_status
);
int32_t imgui_shim_set_next_window(uint8_t *ctx, ImGuiShimVec2 pos, ImGuiShimVec2 size);
int32_t imgui_shim_begin_window(
    uint8_t *ctx,
    const uint8_t *title,
    uintptr_t title_len,
    uint8_t *out_visible
);
int32_t imgui_shim_end_window(uint8_t *ctx);
int32_t imgui_shim_text(uint8_t *ctx, const uint8_t *text, uintptr_t text_len);
int32_t imgui_shim_separator(uint8_t *ctx);
int32_t imgui_shim_button(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    ImGuiShimVec2 size,
    uint8_t *out_clicked
);
int32_t imgui_shim_checkbox(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    uint8_t *inout_checked,
    uint8_t *out_changed
);
int32_t imgui_shim_slider_f32(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    uint8_t *inout_value,
    float v_min,
    float v_max,
    uint8_t *out_changed
);
ImGuiShimRect imgui_shim_last_item_rect(uint8_t *ctx, uint8_t *out_status);

#ifdef __cplusplus
}
#endif

#endif
