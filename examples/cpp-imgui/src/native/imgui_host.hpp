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

void text_frame_rate(float fps);
void text_steps_run(int steps);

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
