#ifndef ZEO_EXAMPLES_IMGUI_HOST_HPP
#define ZEO_EXAMPLES_IMGUI_HOST_HPP

#include "imgui.h"

#include <stdexcept>
#include <string_view>

namespace imgui_host {

struct HostError : std::runtime_error {
    using std::runtime_error::runtime_error;
};

struct UnsupportedPlatformError : std::runtime_error {
    using std::runtime_error::runtime_error;
};

// Bounds-checked read of one rendered vertex for Zeo verification and tests.
inline bool draw_vertex_at(
    const ImDrawData *draw_data,
    int list_index,
    int vertex_index,
    ImDrawVert *out_vertex
) noexcept {
    if (draw_data == nullptr || !draw_data->Valid || out_vertex == nullptr) {
        return false;
    }
    if (list_index < 0 || list_index >= draw_data->CmdListsCount) {
        return false;
    }
    const ImDrawList *cmd_list = draw_data->CmdLists[list_index];
    if (cmd_list == nullptr || vertex_index < 0 || vertex_index >= cmd_list->VtxBuffer.Size) {
        return false;
    }
    *out_vertex = cmd_list->VtxBuffer[vertex_index];
    return true;
}

class Win32Dx11Host;
struct HostImpl;

class HostSession {
public:
    bool begin_frame() noexcept;
    void render_present(float r, float g, float b, float a) noexcept;
    void end_frame_discard() noexcept;

    ImGuiContext *context() const noexcept;
    int width() const noexcept;
    int height() const noexcept;

private:
    friend class Win32Dx11Host;
    HostSession() noexcept = default;
    Win32Dx11Host *owner_ = nullptr;
};

class Win32Dx11Host {
public:
    Win32Dx11Host(std::string_view title, int width, int height);
    ~Win32Dx11Host();

    Win32Dx11Host(const Win32Dx11Host &) = delete;
    Win32Dx11Host &operator=(const Win32Dx11Host &) = delete;

    HostSession &session() noexcept {
        return session_;
    }

    ImGuiContext *context() const noexcept {
        return session_.context();
    }

private:
    friend class HostSession;
    HostImpl *impl_;
    HostSession session_;
};

}  // namespace imgui_host

#endif
