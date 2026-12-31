/* Explicit hosted threads: caller owns task/executor memory; the OS owns stacks. */
#include <stdlib.h>
#if defined(_WIN32)
#include <windows.h>
#include <process.h>
typedef HANDLE zeo_thread;
#elif defined(__unix__) || defined(__APPLE__)
#include <pthread.h>
typedef pthread_t zeo_thread;
#else
#error "hosted CPU executor is unsupported on this target"
#endif
typedef struct {
    void *frame;
    bool (*poll)(void *);
    zeo_atomic_i32 done;
    zeo_thread thread;
    bool active;
} zeo_worker;
#if defined(_WIN32)
static unsigned __stdcall zeo_worker_entry(void *context) {
#else
static void *zeo_worker_entry(void *context) {
#endif
    zeo_worker *worker = (zeo_worker *)context;
#ifdef ZEO_HAS_FLOAT_ENV
    zeo_float_environment();
#endif
    while (!worker->poll(worker->frame)) { }
    zeo_atomic_store(&worker->done, 1);
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
static inline bool zeo_worker_start(zeo_worker *worker, void *frame, bool (*poll)(void *)) {
    worker->frame = frame; worker->poll = poll; worker->done.value = 0;
#if defined(_WIN32)
    uintptr_t handle = _beginthreadex(NULL, 0, zeo_worker_entry, worker, 0, NULL);
    if (handle == 0) return false;
    worker->thread = (HANDLE)handle;
#else
    if (pthread_create(&worker->thread, NULL, zeo_worker_entry, worker) != 0) return false;
#endif
    worker->active = true;
    return true;
}
static inline void zeo_worker_join(zeo_worker *worker) {
#if defined(_WIN32)
    if (WaitForSingleObject(worker->thread, INFINITE) != WAIT_OBJECT_0) abort();
    if (!CloseHandle(worker->thread)) abort();
#else
    if (pthread_join(worker->thread, NULL) != 0) abort();
#endif
    worker->active = false;
}
static inline void zeo_worker_shutdown(zeo_worker *worker) {
    if (worker->active) abort();
}
