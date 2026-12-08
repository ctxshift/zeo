#include "imgui_host.hpp"

namespace imgui_host {

void text_frame_rate(float fps) {
    ImGui::Text("Frame rate: %.1f FPS", static_cast<double>(fps));
}

void text_steps_run(int steps) {
    ImGui::Text("Steps run: %d", steps);
}

}  // namespace imgui_host

#ifdef _WIN32

#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif

#include <windows.h>
#include <d3d11.h>
#include <dxgi.h>

#include <atomic>
#include <cstdint>
#include <cstdlib>
#include <string>

#ifdef _MSC_VER
#pragma comment(lib, "user32")
#pragma comment(lib, "gdi32")
#pragma comment(lib, "dwmapi")
#pragma comment(lib, "d3d11")
#pragma comment(lib, "dxgi")
#pragma comment(lib, "d3dcompiler")
#endif

#include "imgui_impl_dx11.h"
#include "imgui_impl_win32.h"

extern IMGUI_IMPL_API LRESULT ImGui_ImplWin32_WndProcHandler(
    HWND hWnd,
    UINT msg,
    WPARAM wParam,
    LPARAM lParam
);

#include "imgui_impl_dx11.cpp"
#include "imgui_impl_win32.cpp"

namespace imgui_host {

struct HostImpl {
    HWND hwnd = nullptr;
    HINSTANCE hinstance = nullptr;
    std::wstring class_name;
    bool class_registered = false;
    ID3D11Device *device = nullptr;
    ID3D11DeviceContext *device_ctx = nullptr;
    IDXGISwapChain *swap_chain = nullptr;
    ID3D11RenderTargetView *rtv = nullptr;
    ImGuiContext *imgui_ctx = nullptr;
    int client_width = 0;
    int client_height = 0;
    UINT pending_width = 0;
    UINT pending_height = 0;
    bool win32_init = false;
    bool dx11_init = false;
    bool swap_chain_occluded = false;
    int max_frames = 0;
    int frames_presented = 0;
};

namespace {

std::atomic<uint64_t> g_class_seq{0};

std::wstring utf8_to_wide(std::string_view text) {
    if (text.empty()) {
        return L"Zeo + Dear ImGui";
    }
    const int needed = ::MultiByteToWideChar(
        CP_UTF8,
        0,
        text.data(),
        static_cast<int>(text.size()),
        nullptr,
        0
    );
    if (needed <= 0) {
        return L"Zeo + Dear ImGui";
    }
    std::wstring wide(static_cast<size_t>(needed), L'\0');
    ::MultiByteToWideChar(
        CP_UTF8,
        0,
        text.data(),
        static_cast<int>(text.size()),
        wide.data(),
        needed
    );
    return wide;
}

int read_max_frames_env() noexcept {
    char buf[64] = {};
    const DWORD len = ::GetEnvironmentVariableA("ZEO_IMGUI_MAX_FRAMES", buf, sizeof(buf));
    if (len == 0 || len >= sizeof(buf)) {
        return 0;
    }
    char *end = nullptr;
    const long parsed = std::strtol(buf, &end, 10);
    if (end == buf || parsed <= 0) {
        return 0;
    }
    return static_cast<int>(parsed);
}

void release_render_target(HostImpl *impl) noexcept {
    if (impl->rtv != nullptr) {
        impl->rtv->Release();
        impl->rtv = nullptr;
    }
}

bool create_render_target(HostImpl *impl) noexcept {
    ID3D11Texture2D *back_buffer = nullptr;
    const HRESULT buf_hr = impl->swap_chain->GetBuffer(
        0,
        IID_PPV_ARGS(&back_buffer)
    );
    if (FAILED(buf_hr) || back_buffer == nullptr) {
        return false;
    }
    const HRESULT view_hr = impl->device->CreateRenderTargetView(
        back_buffer,
        nullptr,
        &impl->rtv
    );
    back_buffer->Release();
    return SUCCEEDED(view_hr) && impl->rtv != nullptr;
}

void cleanup_impl(HostImpl *impl) noexcept {
    if (impl == nullptr) {
        return;
    }
    if (impl->imgui_ctx != nullptr) {
        ImGui::SetCurrentContext(impl->imgui_ctx);
    }
    if (impl->dx11_init) {
        ImGui_ImplDX11_Shutdown();
        impl->dx11_init = false;
    }
    if (impl->win32_init) {
        ImGui_ImplWin32_Shutdown();
        impl->win32_init = false;
    }
    if (impl->imgui_ctx != nullptr) {
        ImGui::DestroyContext(impl->imgui_ctx);
        impl->imgui_ctx = nullptr;
    }
    release_render_target(impl);
    if (impl->swap_chain != nullptr) {
        impl->swap_chain->Release();
        impl->swap_chain = nullptr;
    }
    if (impl->device_ctx != nullptr) {
        impl->device_ctx->Release();
        impl->device_ctx = nullptr;
    }
    if (impl->device != nullptr) {
        impl->device->Release();
        impl->device = nullptr;
    }
    if (impl->hwnd != nullptr) {
        ::SetWindowLongPtrW(impl->hwnd, GWLP_USERDATA, 0);
        ::DestroyWindow(impl->hwnd);
        impl->hwnd = nullptr;
    }
    if (impl->class_registered && impl->hinstance != nullptr) {
        ::UnregisterClassW(impl->class_name.c_str(), impl->hinstance);
        impl->class_registered = false;
    }
    delete impl;
}

LRESULT WINAPI wnd_proc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_NCCREATE) {
        const auto *cs = reinterpret_cast<const CREATESTRUCTW *>(lParam);
        if (cs != nullptr && cs->lpCreateParams != nullptr) {
            ::SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                reinterpret_cast<LONG_PTR>(cs->lpCreateParams)
            );
        }
    }

    auto *impl = reinterpret_cast<HostImpl *>(
        ::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
    );
    if (impl != nullptr && impl->imgui_ctx != nullptr) {
        ImGui::SetCurrentContext(impl->imgui_ctx);
    }
    if (ImGui_ImplWin32_WndProcHandler(hwnd, msg, wParam, lParam)) {
        return TRUE;
    }

    switch (msg) {
        case WM_SIZE:
            if (impl != nullptr && wParam != SIZE_MINIMIZED) {
                impl->pending_width = static_cast<UINT>(LOWORD(lParam));
                impl->pending_height = static_cast<UINT>(HIWORD(lParam));
            }
            return 0;
        case WM_SYSCOMMAND:
            if ((wParam & 0xfff0u) == SC_KEYMENU) {
                return 0;
            }
            break;
        case WM_DESTROY:
            ::PostQuitMessage(0);
            return 0;
        default:
            break;
    }
    return ::DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace

Win32Dx11Host::Win32Dx11Host(std::string_view title, int width, int height)
    : impl_(nullptr) {
    session_.owner_ = this;
    if (width <= 0 || height <= 0) {
        throw HostError("Win32Dx11Host requires positive width and height");
    }

    auto *impl = new HostImpl();
    impl->client_width = width;
    impl->client_height = height;
    impl->max_frames = read_max_frames_env();
    impl->hinstance = ::GetModuleHandleW(nullptr);
    impl->class_name =
        L"ZeoImGuiWin32Dx11_" + std::to_wstring(g_class_seq.fetch_add(1) + 1);

    try {
        ImGui_ImplWin32_EnableDpiAwareness();

        WNDCLASSEXW wc = {};
        wc.cbSize = sizeof(wc);
        wc.style = CS_CLASSDC;
        wc.lpfnWndProc = wnd_proc;
        wc.hInstance = impl->hinstance;
        wc.lpszClassName = impl->class_name.c_str();
        if (::RegisterClassExW(&wc) == 0) {
            throw HostError("RegisterClassExW failed");
        }
        impl->class_registered = true;

        RECT rect = {0, 0, width, height};
        ::AdjustWindowRectEx(&rect, WS_OVERLAPPEDWINDOW, FALSE, 0);
        const std::wstring wide_title = utf8_to_wide(title);
        impl->hwnd = ::CreateWindowExW(
            0,
            impl->class_name.c_str(),
            wide_title.c_str(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            nullptr,
            nullptr,
            impl->hinstance,
            impl
        );
        if (impl->hwnd == nullptr) {
            throw HostError("CreateWindowExW failed");
        }

        DXGI_SWAP_CHAIN_DESC sd = {};
        sd.BufferCount = 2;
        sd.BufferDesc.Width = 0;
        sd.BufferDesc.Height = 0;
        sd.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        sd.BufferDesc.RefreshRate.Numerator = 60;
        sd.BufferDesc.RefreshRate.Denominator = 1;
        sd.Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH;
        sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        sd.OutputWindow = impl->hwnd;
        sd.SampleDesc.Count = 1;
        sd.SampleDesc.Quality = 0;
        sd.Windowed = TRUE;
        sd.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;

        D3D_FEATURE_LEVEL feature_level = D3D_FEATURE_LEVEL_11_0;
        const D3D_FEATURE_LEVEL levels[2] = {
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_0,
        };
        HRESULT hr = ::D3D11CreateDeviceAndSwapChain(
            nullptr,
            D3D_DRIVER_TYPE_HARDWARE,
            nullptr,
            0,
            levels,
            2,
            D3D11_SDK_VERSION,
            &sd,
            &impl->swap_chain,
            &impl->device,
            &feature_level,
            &impl->device_ctx
        );
        if (hr == DXGI_ERROR_UNSUPPORTED) {
            hr = ::D3D11CreateDeviceAndSwapChain(
                nullptr,
                D3D_DRIVER_TYPE_WARP,
                nullptr,
                0,
                levels,
                2,
                D3D11_SDK_VERSION,
                &sd,
                &impl->swap_chain,
                &impl->device,
                &feature_level,
                &impl->device_ctx
            );
        }
        if (FAILED(hr) || impl->swap_chain == nullptr || impl->device == nullptr ||
            impl->device_ctx == nullptr) {
            throw HostError("D3D11CreateDeviceAndSwapChain failed");
        }

        if (!create_render_target(impl)) {
            throw HostError("CreateRenderTargetView failed");
        }

        IMGUI_CHECKVERSION();
        impl->imgui_ctx = ImGui::CreateContext();
        if (impl->imgui_ctx == nullptr) {
            throw HostError("ImGui::CreateContext failed");
        }
        ImGui::SetCurrentContext(impl->imgui_ctx);
        ImGuiIO &io = ImGui::GetIO();
        io.IniFilename = nullptr;
        io.ConfigFlags |= ImGuiConfigFlags_NavEnableKeyboard;
        ImGui::StyleColorsDark();

        if (!ImGui_ImplWin32_Init(impl->hwnd)) {
            throw HostError("ImGui_ImplWin32_Init failed");
        }
        impl->win32_init = true;

        if (!ImGui_ImplDX11_Init(impl->device, impl->device_ctx)) {
            throw HostError("ImGui_ImplDX11_Init failed");
        }
        impl->dx11_init = true;

        ::ShowWindow(impl->hwnd, SW_SHOWDEFAULT);
        ::UpdateWindow(impl->hwnd);
        impl_ = impl;
    } catch (...) {
        cleanup_impl(impl);
        session_.owner_ = nullptr;
        throw;
    }
}

Win32Dx11Host::~Win32Dx11Host() {
    session_.owner_ = nullptr;
    cleanup_impl(impl_);
    impl_ = nullptr;
}

bool HostSession::begin_frame() noexcept {
    if (owner_ == nullptr || owner_->impl_ == nullptr) {
        return false;
    }
    HostImpl *impl = owner_->impl_;
    if (impl->max_frames > 0 && impl->frames_presented >= impl->max_frames) {
        return false;
    }

    try {
        ImGui::SetCurrentContext(impl->imgui_ctx);

        MSG msg = {};
        while (::PeekMessageW(&msg, nullptr, 0U, 0U, PM_REMOVE)) {
            ::TranslateMessage(&msg);
            ::DispatchMessageW(&msg);
            if (msg.message == WM_QUIT) {
                return false;
            }
        }

        if (impl->swap_chain_occluded &&
            impl->swap_chain->Present(0, DXGI_PRESENT_TEST) == DXGI_STATUS_OCCLUDED) {
            ::Sleep(10);
        }
        impl->swap_chain_occluded = false;

        if (impl->pending_width != 0 && impl->pending_height != 0) {
            const UINT w = impl->pending_width;
            const UINT h = impl->pending_height;
            impl->pending_width = 0;
            impl->pending_height = 0;
            release_render_target(impl);
            if (FAILED(impl->swap_chain->ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, 0)) ||
                !create_render_target(impl)) {
                return false;
            }
            impl->client_width = static_cast<int>(w);
            impl->client_height = static_cast<int>(h);
        }

        ImGui_ImplDX11_NewFrame();
        ImGui_ImplWin32_NewFrame();
        ImGui::NewFrame();
        return true;
    } catch (...) {
        return false;
    }
}

void HostSession::render_present(float r, float g, float b, float a) noexcept {
    if (owner_ == nullptr || owner_->impl_ == nullptr || owner_->impl_->imgui_ctx == nullptr) {
        return;
    }
    HostImpl *impl = owner_->impl_;
    try {
        ImGui::SetCurrentContext(impl->imgui_ctx);
        ImGui::Render();
        if (impl->rtv != nullptr) {
            const float clear[4] = {r, g, b, a};
            impl->device_ctx->OMSetRenderTargets(1, &impl->rtv, nullptr);
            impl->device_ctx->ClearRenderTargetView(impl->rtv, clear);
        }
        ImGui_ImplDX11_RenderDrawData(ImGui::GetDrawData());
        const HRESULT hr = impl->swap_chain->Present(1, 0);
        impl->swap_chain_occluded = (hr == DXGI_STATUS_OCCLUDED);
        impl->frames_presented += 1;
    } catch (...) {
    }
}

void HostSession::end_frame_discard() noexcept {
    if (owner_ == nullptr || owner_->impl_ == nullptr || owner_->impl_->imgui_ctx == nullptr) {
        return;
    }
    HostImpl *impl = owner_->impl_;
    try {
        ImGui::SetCurrentContext(impl->imgui_ctx);
        ImGui::EndFrame();
    } catch (...) {
    }
}

ImGuiContext *HostSession::context() const noexcept {
    return (owner_ != nullptr && owner_->impl_ != nullptr) ? owner_->impl_->imgui_ctx : nullptr;
}

int HostSession::width() const noexcept {
    return (owner_ != nullptr && owner_->impl_ != nullptr) ? owner_->impl_->client_width : 0;
}

int HostSession::height() const noexcept {
    return (owner_ != nullptr && owner_->impl_ != nullptr) ? owner_->impl_->client_height : 0;
}

}  // namespace imgui_host

#else

namespace imgui_host {

struct HostImpl {};

Win32Dx11Host::Win32Dx11Host(std::string_view, int, int) : impl_(nullptr) {
    session_.owner_ = nullptr;
    throw UnsupportedPlatformError("Win32 + DirectX 11 GUI target requires Windows");
}

Win32Dx11Host::~Win32Dx11Host() = default;

bool HostSession::begin_frame() noexcept {
    return false;
}

void HostSession::render_present(float, float, float, float) noexcept {}

void HostSession::end_frame_discard() noexcept {}

ImGuiContext *HostSession::context() const noexcept {
    return nullptr;
}

int HostSession::width() const noexcept {
    return 0;
}

int HostSession::height() const noexcept {
    return 0;
}

}  // namespace imgui_host

#endif
