#include "imgui_shim.h"

#include "imgui.h"
#include "imgui_impl_null.h"

#include <cstring>
#include <exception>
#include <new>
#include <string>

static_assert(sizeof(ImGuiShimVec2) == 8, "ImGuiShimVec2 size mismatch");
static_assert(sizeof(ImGuiShimRect) == 16, "ImGuiShimRect size mismatch");
static_assert(sizeof(ImGuiShimDrawStats) == 24, "ImGuiShimDrawStats size mismatch");
static_assert(sizeof(ImGuiShimDrawVertex) == 20, "ImGuiShimDrawVertex size mismatch");

namespace {

inline void write_i32(uint8_t *dst, int32_t value) noexcept {
    if (dst != nullptr) {
        std::memcpy(dst, &value, sizeof(value));
    }
}

inline int32_t read_i32(const uint8_t *src) noexcept {
    int32_t value = 0;
    std::memcpy(&value, src, sizeof(value));
    return value;
}

inline void write_f32(uint8_t *dst, float value) noexcept {
    if (dst != nullptr) {
        std::memcpy(dst, &value, sizeof(value));
    }
}

inline float read_f32(const uint8_t *src) noexcept {
    float value = 0.0f;
    std::memcpy(&value, src, sizeof(value));
    return value;
}

inline ImGuiContext *to_ctx(uint8_t *raw) noexcept {
    return reinterpret_cast<ImGuiContext *>(raw);
}

inline std::string to_zstring(const uint8_t *bytes, uintptr_t len) {
    if (len == 0) {
        return std::string();
    }
    return std::string(reinterpret_cast<const char *>(bytes), static_cast<size_t>(len));
}

template <typename Fn>
int32_t guard_status(Fn &&fn) noexcept {
    try {
        return fn();
    } catch (const std::bad_alloc &) {
        return IMGUI_SHIM_ALLOC_FAIL;
    } catch (const std::exception &) {
        return IMGUI_SHIM_CPP_EXCEPTION;
    } catch (...) {
        return IMGUI_SHIM_CPP_EXCEPTION;
    }
}

}  // namespace

extern "C" {

int32_t imgui_shim_version_num(void) {
    return IMGUI_VERSION_NUM;
}

uint8_t *imgui_shim_create_context(uint8_t *out_status) {
    try {
        IMGUI_CHECKVERSION();
        ImGuiContext *ctx = ImGui::CreateContext();
        if (ctx == nullptr) {
            write_i32(out_status, IMGUI_SHIM_ALLOC_FAIL);
            return nullptr;
        }
        ImGui::SetCurrentContext(ctx);
        ImGuiIO &io = ImGui::GetIO();
        // Disable imgui.ini disk reads/writes for deterministic headless runs.
        io.IniFilename = nullptr;
        ImGui::StyleColorsDark();
        if (!ImGui_ImplNull_Init()) {
            ImGui::DestroyContext(ctx);
            write_i32(out_status, IMGUI_SHIM_ALLOC_FAIL);
            return nullptr;
        }
        write_i32(out_status, IMGUI_SHIM_OK);
        return reinterpret_cast<uint8_t *>(ctx);
    } catch (const std::bad_alloc &) {
        write_i32(out_status, IMGUI_SHIM_ALLOC_FAIL);
        return nullptr;
    } catch (...) {
        write_i32(out_status, IMGUI_SHIM_CPP_EXCEPTION);
        return nullptr;
    }
}

void imgui_shim_destroy_context(uint8_t *ctx) {
    if (ctx == nullptr) {
        return;
    }
    try {
        ImGuiContext *imgui_ctx = to_ctx(ctx);
        ImGui::SetCurrentContext(imgui_ctx);
        ImGui_ImplNull_Shutdown();
        ImGui::DestroyContext(imgui_ctx);
    } catch (...) {
    }
}

int32_t imgui_shim_set_theme(uint8_t *ctx, int32_t theme) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        if (theme == 0) {
            ImGui::StyleColorsDark();
            return IMGUI_SHIM_OK;
        }
        if (theme == 1) {
            ImGui::StyleColorsLight();
            return IMGUI_SHIM_OK;
        }
        return IMGUI_SHIM_INVALID_ARG;
    });
}

int32_t imgui_shim_add_mouse_pos(uint8_t *ctx, float x, float y) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::GetIO().AddMousePosEvent(x, y);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_add_mouse_button(uint8_t *ctx, int32_t button, int32_t down) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || button < 0 || button > 2) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::GetIO().AddMouseButtonEvent(button, down != 0);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_new_frame(uint8_t *ctx, float width, float height, float dt) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || width <= 0.0f || height <= 0.0f || dt <= 0.0f) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui_ImplNull_NewFrame();
        ImGuiIO &io = ImGui::GetIO();
        io.DisplaySize = ImVec2(width, height);
        io.DeltaTime = dt;
        ImGui::NewFrame();
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_end_frame_discard(uint8_t *ctx) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::EndFrame();
        return IMGUI_SHIM_OK;
    });
}

ImGuiShimDrawStats imgui_shim_render(uint8_t *ctx, uint8_t *out_status) {
    ImGuiShimDrawStats stats = {};
    const int32_t status = guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::Render();
        ImDrawData *dd = ImGui::GetDrawData();
        if (dd != nullptr) {
            ImGui_ImplNullRender_RenderDrawData(dd);
            stats.valid = dd->Valid ? 1 : 0;
            stats.cmd_list_count = dd->CmdListsCount;
            stats.total_vtx_count = dd->TotalVtxCount;
            stats.total_idx_count = dd->TotalIdxCount;
            stats.display_size.x = dd->DisplaySize.x;
            stats.display_size.y = dd->DisplaySize.y;
        }
        return IMGUI_SHIM_OK;
    });
    write_i32(out_status, status);
    return stats;
}

ImGuiShimDrawVertex imgui_shim_get_draw_vertex(
    uint8_t *ctx,
    int32_t list_index,
    int32_t vertex_index,
    uint8_t *out_status
) {
    ImGuiShimDrawVertex out = {};
    const int32_t status = guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        const ImDrawData *dd = ImGui::GetDrawData();
        if (dd == nullptr || !dd->Valid) {
            return IMGUI_SHIM_OUT_OF_RANGE;
        }
        if (list_index < 0 || list_index >= dd->CmdListsCount) {
            return IMGUI_SHIM_OUT_OF_RANGE;
        }
        const ImDrawList *cmd_list = dd->CmdLists[list_index];
        if (cmd_list == nullptr || vertex_index < 0 || vertex_index >= cmd_list->VtxBuffer.Size) {
            return IMGUI_SHIM_OUT_OF_RANGE;
        }
        const ImDrawVert &v = cmd_list->VtxBuffer[vertex_index];
        out.pos.x = v.pos.x;
        out.pos.y = v.pos.y;
        out.uv.x = v.uv.x;
        out.uv.y = v.uv.y;
        out.col = static_cast<uint32_t>(v.col);
        return IMGUI_SHIM_OK;
    });
    write_i32(out_status, status);
    return out;
}

int32_t imgui_shim_set_next_window(uint8_t *ctx, ImGuiShimVec2 pos, ImGuiShimVec2 size) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || size.x <= 0.0f || size.y <= 0.0f) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::SetNextWindowPos(ImVec2(pos.x, pos.y), ImGuiCond_Always);
        ImGui::SetNextWindowSize(ImVec2(size.x, size.y), ImGuiCond_Always);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_begin_window(
    uint8_t *ctx,
    const uint8_t *title,
    uintptr_t title_len,
    uint8_t *out_visible
) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || title_len == 0 || title == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        std::string title_str = to_zstring(title, title_len);
        const bool visible = ImGui::Begin(title_str.c_str());
        write_i32(out_visible, visible ? 1 : 0);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_end_window(uint8_t *ctx) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::End();
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_text(uint8_t *ctx, const uint8_t *text, uintptr_t text_len) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || (text_len > 0 && text == nullptr)) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        if (text_len == 0) {
            ImGui::TextUnformatted("", "");
        } else {
            const char *begin = reinterpret_cast<const char *>(text);
            ImGui::TextUnformatted(begin, begin + static_cast<size_t>(text_len));
        }
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_separator(uint8_t *ctx) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        ImGui::Separator();
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_button(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    ImGuiShimVec2 size,
    uint8_t *out_clicked
) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || label_len == 0 || label == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        std::string label_str = to_zstring(label, label_len);
        const bool clicked = ImGui::Button(label_str.c_str(), ImVec2(size.x, size.y));
        write_i32(out_clicked, clicked ? 1 : 0);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_checkbox(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    uint8_t *inout_checked,
    uint8_t *out_changed
) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || label_len == 0 || label == nullptr || inout_checked == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        std::string label_str = to_zstring(label, label_len);
        bool value = read_i32(inout_checked) != 0;
        const bool changed = ImGui::Checkbox(label_str.c_str(), &value);
        write_i32(inout_checked, value ? 1 : 0);
        write_i32(out_changed, changed ? 1 : 0);
        return IMGUI_SHIM_OK;
    });
}

int32_t imgui_shim_slider_f32(
    uint8_t *ctx,
    const uint8_t *label,
    uintptr_t label_len,
    uint8_t *inout_value,
    float v_min,
    float v_max,
    uint8_t *out_changed
) {
    return guard_status([&]() -> int32_t {
        if (ctx == nullptr || label_len == 0 || label == nullptr || inout_value == nullptr ||
            v_min >= v_max) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        std::string label_str = to_zstring(label, label_len);
        float value = read_f32(inout_value);
        const bool changed = ImGui::SliderFloat(label_str.c_str(), &value, v_min, v_max);
        write_f32(inout_value, value);
        write_i32(out_changed, changed ? 1 : 0);
        return IMGUI_SHIM_OK;
    });
}

ImGuiShimRect imgui_shim_last_item_rect(uint8_t *ctx, uint8_t *out_status) {
    ImGuiShimRect rect = {};
    const int32_t status = guard_status([&]() -> int32_t {
        if (ctx == nullptr) {
            return IMGUI_SHIM_INVALID_ARG;
        }
        ImGui::SetCurrentContext(to_ctx(ctx));
        const ImVec2 mn = ImGui::GetItemRectMin();
        const ImVec2 mx = ImGui::GetItemRectMax();
        rect.min.x = mn.x;
        rect.min.y = mn.y;
        rect.max.x = mx.x;
        rect.max.y = mx.y;
        return IMGUI_SHIM_OK;
    });
    write_i32(out_status, status);
    return rect;
}

}  // extern "C"
