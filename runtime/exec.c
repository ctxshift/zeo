/* Executable virtual memory allocation for JIT code generation. */
#if !(defined(__wasm__) && !defined(__wasi__))
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#if !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE
#endif
#include <sys/mman.h>
#if !defined(MAP_ANONYMOUS) && defined(MAP_ANON)
#define MAP_ANONYMOUS MAP_ANON
#endif
#endif

typedef struct {
    uint8_t *data;
    uintptr_t size;
    bool executable;
} zeo_exec_buffer;

static inline bool zeo_alloc_exec(uintptr_t size, zeo_exec_buffer *output) {
    if (size == 0) return false;
#if defined(_WIN32)
    void *ptr = VirtualAlloc(NULL, (SIZE_T)size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!ptr) return false;
#else
    void *ptr = mmap(NULL, (size_t)size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (ptr == MAP_FAILED) return false;
    if (ptr == NULL) {
        munmap(ptr, (size_t)size);
        return false;
    }
#endif
    output->data = (uint8_t *)ptr;
    output->size = size;
    output->executable = false;
    return true;
}

static inline zeo_slice_mut zeo_exec_slice_mut(zeo_exec_buffer *buf, const char *file, int line) {
    if (buf->executable) {
        zeo_runtime_panic("Zeo panic: exec_slice_mut called on protected ExecBuffer\n", file, line);
    }
    zeo_slice_mut slice = { buf->data, buf->size };
    return slice;
}

static inline bool zeo_protect_exec(zeo_exec_buffer *buf) {
    if (!buf->data || buf->size == 0) return false;
#if defined(_WIN32)
    DWORD old_protect = 0;
    if (!VirtualProtect(buf->data, (SIZE_T)buf->size, PAGE_EXECUTE_READ, &old_protect)) {
        return false;
    }
    FlushInstructionCache(GetCurrentProcess(), buf->data, (SIZE_T)buf->size);
#else
    if (mprotect(buf->data, (size_t)buf->size, PROT_READ | PROT_EXEC) != 0) {
        return false;
    }
#if defined(__GNUC__) || defined(__clang__)
    __builtin___clear_cache((char *)buf->data, (char *)(buf->data + buf->size));
#endif
#endif
    buf->executable = true;
    return true;
}

static inline void zeo_free_exec(zeo_exec_buffer buf) {
    if (!buf.data) return;
#if defined(_WIN32)
    VirtualFree(buf.data, 0, MEM_RELEASE);
#else
    if (buf.size > 0) {
        munmap(buf.data, (size_t)buf.size);
    }
#endif
}
#endif
