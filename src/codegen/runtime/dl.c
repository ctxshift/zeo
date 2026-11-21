/* Dynamic library loading runtime helpers (`intrinsic.os.dlopen`/`dlsym`/`dlclose`). */
typedef struct {
    void *handle;
} zeo_dynlib;

#if defined(_WIN32)
static inline bool zeo_os_dlopen(zeo_slice path, zeo_dynlib *out_lib, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    HMODULE h = LoadLibraryA(cpath);
    DWORD err = (h == NULL) ? GetLastError() : 0;
    if (heap_path) free((void *)cpath);
    if (h == NULL) {
        *out_err = zeo_win32_io_error(err);
        return false;
    }
    out_lib->handle = (void *)h;
    return true;
}

static inline bool zeo_os_dlsym(const zeo_dynlib *lib, zeo_slice symbol, uint8_t **out_ptr) {
    if (lib->handle == NULL) return false;
    char stack_sym[512];
    bool heap_sym = false;
    const char *csym = zeo_host_cstr(symbol, stack_sym, sizeof(stack_sym), &heap_sym);
    if (csym == NULL) return false;
    FARPROC p = GetProcAddress((HMODULE)lib->handle, csym);
    if (heap_sym) free((void *)csym);
    if (p == NULL) return false;
    uint8_t *raw = NULL;
    _Static_assert(sizeof(raw) == sizeof(p), "function pointer and raw pointer sizes must match");
    memcpy(&raw, &p, sizeof(raw));
    *out_ptr = raw;
    return true;
}

static inline void zeo_os_dlclose(zeo_dynlib lib) {
    if (lib.handle != NULL) {
        FreeLibrary((HMODULE)lib.handle);
    }
}
#else
#include <dlfcn.h>

static inline bool zeo_os_dlopen(zeo_slice path, zeo_dynlib *out_lib, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    void *h = dlopen(cpath, RTLD_NOW | RTLD_LOCAL);
    if (h == NULL) {
        uint32_t mapped = 6;
        if (strchr(cpath, '/') != NULL && access(cpath, F_OK) != 0) {
            mapped = zeo_posix_io_error(errno);
        }
        if (heap_path) free((void *)cpath);
        *out_err = mapped;
        return false;
    }
    if (heap_path) free((void *)cpath);
    out_lib->handle = h;
    return true;
}

static inline bool zeo_os_dlsym(const zeo_dynlib *lib, zeo_slice symbol, uint8_t **out_ptr) {
    if (lib->handle == NULL) return false;
    char stack_sym[512];
    bool heap_sym = false;
    const char *csym = zeo_host_cstr(symbol, stack_sym, sizeof(stack_sym), &heap_sym);
    if (csym == NULL) return false;
    void *p = dlsym(lib->handle, csym);
    if (heap_sym) free((void *)csym);
    if (p == NULL) return false;
    *out_ptr = (uint8_t *)p;
    return true;
}

static inline void zeo_os_dlclose(zeo_dynlib lib) {
    if (lib.handle != NULL) {
        dlclose(lib.handle);
    }
}
#endif
