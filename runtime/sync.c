/* Synchronization primitives: OS-backed on hosted targets, no-op/trap on single-threaded targets. */
#if defined(ZEO_SINGLE_THREADED) || (!defined(_WIN32) && !defined(__unix__) && !defined(__APPLE__))
#if defined(__wasm__) && !defined(__wasi__)
static inline void zeo_sync_trap(void) { __builtin_trap(); }
#else
#include <stdlib.h>
static inline void zeo_sync_trap(void) { abort(); }
#endif
static inline void zeo_sync_abort(void) { zeo_sync_trap(); }

typedef struct {
    unsigned char locked;
} zeo_mutex;
static inline zeo_mutex zeo_mutex_init(void) {
    zeo_mutex m = {0};
    return m;
}
static inline void zeo_mutex_lock(const zeo_mutex *m) {
    ((zeo_mutex *)m)->locked = 1;
}
static inline bool zeo_mutex_try_lock(const zeo_mutex *m) {
    if (((zeo_mutex *)m)->locked != 0) return false;
    ((zeo_mutex *)m)->locked = 1;
    return true;
}
static inline void zeo_mutex_unlock(const zeo_mutex *m) {
    ((zeo_mutex *)m)->locked = 0;
}
static inline void zeo_mutex_destroy(zeo_mutex m) {
    (void)m;
}

typedef struct {
    unsigned char state;
} zeo_rwlock;
static inline zeo_rwlock zeo_rwlock_init(void) {
    zeo_rwlock r = {0};
    return r;
}
static inline void zeo_rwlock_read_lock(const zeo_rwlock *r) {
    (void)r;
}
static inline bool zeo_rwlock_try_read_lock(const zeo_rwlock *r) {
    return ((const zeo_rwlock *)r)->state == 0;
}
static inline void zeo_rwlock_read_unlock(const zeo_rwlock *r) {
    (void)r;
}
static inline void zeo_rwlock_write_lock(const zeo_rwlock *r) {
    ((zeo_rwlock *)r)->state = 1;
}
static inline bool zeo_rwlock_try_write_lock(const zeo_rwlock *r) {
    if (((zeo_rwlock *)r)->state != 0) return false;
    ((zeo_rwlock *)r)->state = 1;
    return true;
}
static inline void zeo_rwlock_write_unlock(const zeo_rwlock *r) {
    ((zeo_rwlock *)r)->state = 0;
}
static inline void zeo_rwlock_destroy(zeo_rwlock r) {
    (void)r;
}

typedef struct {
    unsigned char unused;
} zeo_condvar;
static inline zeo_condvar zeo_condvar_init(void) {
    zeo_condvar c = {0};
    return c;
}
static inline void zeo_condvar_wait(const zeo_condvar *c, const zeo_mutex *m) {
    (void)c;
    (void)m;
    zeo_sync_trap();
}
static inline bool zeo_condvar_wait_timeout(const zeo_condvar *c, const zeo_mutex *m, uint64_t timeout_ms) {
    (void)c;
    (void)m;
    (void)timeout_ms;
    zeo_sync_trap();
    return false;
}
static inline void zeo_condvar_signal(const zeo_condvar *c) {
    (void)c;
}
static inline void zeo_condvar_broadcast(const zeo_condvar *c) {
    (void)c;
}
static inline void zeo_condvar_destroy(zeo_condvar c) {
    (void)c;
}

typedef struct {
    int32_t result;
} zeo_thread_handle;
static inline zeo_thread_handle zeo_thread_spawn(int32_t (*fn)(uint8_t *), uint8_t *arg) {
    (void)fn;
    (void)arg;
    zeo_sync_trap();
    zeo_thread_handle th = {0};
    return th;
}
static inline int32_t zeo_thread_join(zeo_thread_handle th) {
    return th.result;
}
#elif defined(_WIN32)
#include <windows.h>
#include <process.h>
#include <stdlib.h>
static inline void zeo_sync_abort(void) { abort(); }

typedef struct {
    SRWLOCK lock;
} zeo_mutex;
static inline zeo_mutex zeo_mutex_init(void) {
    zeo_mutex m;
    InitializeSRWLock(&m.lock);
    return m;
}
static inline void zeo_mutex_lock(const zeo_mutex *m) {
    AcquireSRWLockExclusive(&((zeo_mutex *)m)->lock);
}
static inline bool zeo_mutex_try_lock(const zeo_mutex *m) {
    return TryAcquireSRWLockExclusive(&((zeo_mutex *)m)->lock) != 0;
}
static inline void zeo_mutex_unlock(const zeo_mutex *m) {
    ReleaseSRWLockExclusive(&((zeo_mutex *)m)->lock);
}
static inline void zeo_mutex_destroy(zeo_mutex m) {
    (void)m;
}

typedef struct {
    SRWLOCK lock;
} zeo_rwlock;
static inline zeo_rwlock zeo_rwlock_init(void) {
    zeo_rwlock r;
    InitializeSRWLock(&r.lock);
    return r;
}
static inline void zeo_rwlock_read_lock(const zeo_rwlock *r) {
    AcquireSRWLockShared(&((zeo_rwlock *)r)->lock);
}
static inline bool zeo_rwlock_try_read_lock(const zeo_rwlock *r) {
    return TryAcquireSRWLockShared(&((zeo_rwlock *)r)->lock) != 0;
}
static inline void zeo_rwlock_read_unlock(const zeo_rwlock *r) {
    ReleaseSRWLockShared(&((zeo_rwlock *)r)->lock);
}
static inline void zeo_rwlock_write_lock(const zeo_rwlock *r) {
    AcquireSRWLockExclusive(&((zeo_rwlock *)r)->lock);
}
static inline bool zeo_rwlock_try_write_lock(const zeo_rwlock *r) {
    return TryAcquireSRWLockExclusive(&((zeo_rwlock *)r)->lock) != 0;
}
static inline void zeo_rwlock_write_unlock(const zeo_rwlock *r) {
    ReleaseSRWLockExclusive(&((zeo_rwlock *)r)->lock);
}
static inline void zeo_rwlock_destroy(zeo_rwlock r) {
    (void)r;
}

typedef struct {
    CONDITION_VARIABLE cond;
} zeo_condvar;
static inline zeo_condvar zeo_condvar_init(void) {
    zeo_condvar c;
    InitializeConditionVariable(&c.cond);
    return c;
}
static inline void zeo_condvar_wait(const zeo_condvar *c, const zeo_mutex *m) {
    if (!SleepConditionVariableSRW(&((zeo_condvar *)c)->cond, &((zeo_mutex *)m)->lock, INFINITE, 0)) abort();
}
static inline bool zeo_condvar_wait_timeout(const zeo_condvar *c, const zeo_mutex *m, uint64_t timeout_ms) {
    DWORD ms = timeout_ms >= 0xFFFFFFFEULL ? 0xFFFFFFFEu : (DWORD)timeout_ms;
    if (SleepConditionVariableSRW(&((zeo_condvar *)c)->cond, &((zeo_mutex *)m)->lock, ms, 0)) {
        return true;
    }
    if (GetLastError() == ERROR_TIMEOUT) {
        return false;
    }
    abort();
}
static inline void zeo_condvar_signal(const zeo_condvar *c) {
    WakeConditionVariable(&((zeo_condvar *)c)->cond);
}
static inline void zeo_condvar_broadcast(const zeo_condvar *c) {
    WakeAllConditionVariable(&((zeo_condvar *)c)->cond);
}
static inline void zeo_condvar_destroy(zeo_condvar c) {
    (void)c;
}

typedef struct {
    int32_t (*fn)(uint8_t *);
    uint8_t *arg;
    int32_t result;
} zeo_thread_state;
typedef struct {
    HANDLE handle;
    zeo_thread_state *state;
} zeo_thread_handle;
static unsigned __stdcall zeo_thread_entry(void *ctx) {
    zeo_thread_state *s = (zeo_thread_state *)ctx;
#ifdef ZEO_HAS_FLOAT_ENV
    zeo_float_environment();
#endif
    s->result = s->fn(s->arg);
    return 0;
}
static inline zeo_thread_handle zeo_thread_spawn(int32_t (*fn)(uint8_t *), uint8_t *arg) {
    zeo_thread_state *s = (zeo_thread_state *)malloc(sizeof(zeo_thread_state));
    if (s == NULL) abort();
    s->fn = fn;
    s->arg = arg;
    s->result = 0;
    uintptr_t h = _beginthreadex(NULL, 0, zeo_thread_entry, s, 0, NULL);
    if (h == 0) abort();
    zeo_thread_handle th = {(HANDLE)h, s};
    return th;
}
static inline int32_t zeo_thread_join(zeo_thread_handle th) {
    if (WaitForSingleObject(th.handle, INFINITE) != WAIT_OBJECT_0) abort();
    if (!CloseHandle(th.handle)) abort();
    int32_t res = th.state->result;
    free(th.state);
    return res;
}
#elif defined(__unix__) || defined(__APPLE__)
#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <time.h>
static inline void zeo_sync_abort(void) { abort(); }

typedef struct {
    pthread_mutex_t *lock;
} zeo_mutex;
static inline zeo_mutex zeo_mutex_init(void) {
    zeo_mutex m;
    m.lock = (pthread_mutex_t *)malloc(sizeof(pthread_mutex_t));
    if (m.lock == NULL || pthread_mutex_init(m.lock, NULL) != 0) abort();
    return m;
}
static inline void zeo_mutex_lock(const zeo_mutex *m) {
    if (pthread_mutex_lock(m->lock) != 0) abort();
}
static inline bool zeo_mutex_try_lock(const zeo_mutex *m) {
    int rc = pthread_mutex_trylock(m->lock);
    if (rc == 0) return true;
    if (rc == EBUSY) return false;
    abort();
}
static inline void zeo_mutex_unlock(const zeo_mutex *m) {
    if (pthread_mutex_unlock(m->lock) != 0) abort();
}
static inline void zeo_mutex_destroy(zeo_mutex m) {
    if (pthread_mutex_destroy(m.lock) != 0) abort();
    free(m.lock);
}

typedef struct {
    pthread_rwlock_t *lock;
} zeo_rwlock;
static inline zeo_rwlock zeo_rwlock_init(void) {
    zeo_rwlock r;
    r.lock = (pthread_rwlock_t *)malloc(sizeof(pthread_rwlock_t));
    if (r.lock == NULL || pthread_rwlock_init(r.lock, NULL) != 0) abort();
    return r;
}
static inline void zeo_rwlock_read_lock(const zeo_rwlock *r) {
    if (pthread_rwlock_rdlock(r->lock) != 0) abort();
}
static inline bool zeo_rwlock_try_acquired(int rc) {
    if (rc == 0) return true;
    // Darwin reports EDEADLK when the calling thread already holds the write lock.
    if (rc == EBUSY || rc == EDEADLK) return false;
    abort();
}
static inline bool zeo_rwlock_try_read_lock(const zeo_rwlock *r) {
    return zeo_rwlock_try_acquired(pthread_rwlock_tryrdlock(r->lock));
}
static inline void zeo_rwlock_read_unlock(const zeo_rwlock *r) {
    if (pthread_rwlock_unlock(r->lock) != 0) abort();
}
static inline void zeo_rwlock_write_lock(const zeo_rwlock *r) {
    if (pthread_rwlock_wrlock(r->lock) != 0) abort();
}
static inline bool zeo_rwlock_try_write_lock(const zeo_rwlock *r) {
    return zeo_rwlock_try_acquired(pthread_rwlock_trywrlock(r->lock));
}
static inline void zeo_rwlock_write_unlock(const zeo_rwlock *r) {
    if (pthread_rwlock_unlock(r->lock) != 0) abort();
}
static inline void zeo_rwlock_destroy(zeo_rwlock r) {
    if (pthread_rwlock_destroy(r.lock) != 0) abort();
    free(r.lock);
}

typedef struct {
    pthread_cond_t *cond;
} zeo_condvar;
static inline zeo_condvar zeo_condvar_init(void) {
    zeo_condvar c;
    c.cond = (pthread_cond_t *)malloc(sizeof(pthread_cond_t));
    if (c.cond == NULL) abort();
#if defined(__linux__)
    pthread_condattr_t attr;
    if (pthread_condattr_init(&attr) != 0) abort();
    if (pthread_condattr_setclock(&attr, CLOCK_MONOTONIC) != 0) abort();
    if (pthread_cond_init(c.cond, &attr) != 0) abort();
    (void)pthread_condattr_destroy(&attr);
#else
    if (pthread_cond_init(c.cond, NULL) != 0) abort();
#endif
    return c;
}
static inline void zeo_condvar_wait(const zeo_condvar *c, const zeo_mutex *m) {
    if (pthread_cond_wait(c->cond, m->lock) != 0) abort();
}
static inline bool zeo_condvar_wait_timeout(const zeo_condvar *c, const zeo_mutex *m, uint64_t timeout_ms) {
    struct timespec ts;
#if defined(__linux__)
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) abort();
#else
    if (clock_gettime(CLOCK_REALTIME, &ts) != 0) abort();
#endif
    uint64_t add_sec = timeout_ms / 1000ULL;
    long add_nsec = (long)((timeout_ms % 1000ULL) * 1000000ULL);
    ts.tv_nsec += add_nsec;
    if (ts.tv_nsec >= 1000000000L) {
        ts.tv_nsec -= 1000000000L;
        add_sec += 1ULL;
    }
    if (sizeof(time_t) >= 8) {
        if (add_sec > (uint64_t)(INT64_MAX - (int64_t)ts.tv_sec)) {
            ts.tv_sec = (time_t)INT64_MAX;
            ts.tv_nsec = 999999999L;
        } else {
            ts.tv_sec += (time_t)add_sec;
        }
    } else {
        int32_t cur = (int32_t)ts.tv_sec;
        if (add_sec > (uint64_t)(INT32_MAX - cur)) {
            ts.tv_sec = (time_t)INT32_MAX;
            ts.tv_nsec = 999999999L;
        } else {
            ts.tv_sec += (time_t)add_sec;
        }
    }
    int rc = pthread_cond_timedwait(c->cond, m->lock, &ts);
    if (rc == 0) return true;
    if (rc == ETIMEDOUT) return false;
    abort();
}
static inline void zeo_condvar_signal(const zeo_condvar *c) {
    if (pthread_cond_signal(c->cond) != 0) abort();
}
static inline void zeo_condvar_broadcast(const zeo_condvar *c) {
    if (pthread_cond_broadcast(c->cond) != 0) abort();
}
static inline void zeo_condvar_destroy(zeo_condvar c) {
    if (pthread_cond_destroy(c.cond) != 0) abort();
    free(c.cond);
}

typedef struct {
    int32_t (*fn)(uint8_t *);
    uint8_t *arg;
    int32_t result;
} zeo_thread_state;
typedef struct {
    pthread_t thread;
    zeo_thread_state *state;
} zeo_thread_handle;
static void *zeo_thread_entry(void *ctx) {
    zeo_thread_state *s = (zeo_thread_state *)ctx;
#ifdef ZEO_HAS_FLOAT_ENV
    zeo_float_environment();
#endif
    s->result = s->fn(s->arg);
    return NULL;
}
static inline zeo_thread_handle zeo_thread_spawn(int32_t (*fn)(uint8_t *), uint8_t *arg) {
    zeo_thread_state *s = (zeo_thread_state *)malloc(sizeof(zeo_thread_state));
    if (s == NULL) abort();
    s->fn = fn;
    s->arg = arg;
    s->result = 0;
    zeo_thread_handle th;
    if (pthread_create(&th.thread, NULL, zeo_thread_entry, s) != 0) abort();
    th.state = s;
    return th;
}
static inline int32_t zeo_thread_join(zeo_thread_handle th) {
    if (pthread_join(th.thread, NULL) != 0) abort();
    int32_t res = th.state->result;
    free(th.state);
    return res;
}
#endif
