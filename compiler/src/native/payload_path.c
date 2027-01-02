#if defined(__linux__)
#define _GNU_SOURCE
#elif defined(__APPLE__)
#ifndef _DARWIN_C_SOURCE
#define _DARWIN_C_SOURCE
#endif
#elif !defined(_WIN32)
#define _XOPEN_SOURCE 700
#endif

#include <stdint.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <wchar.h>
#include <windows.h>
#include <winioctl.h>
#include <psapi.h>
#else
#include <errno.h>
#include <fcntl.h>
#include <sys/file.h>
#include <sys/resource.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <unistd.h>
#if defined(__linux__)
#include <dirent.h>
#include <dlfcn.h>
#include <sys/syscall.h>
#endif
#ifdef __APPLE__
#include <crt_externs.h>
#endif
#endif

// Match the hosted Std path adapter's UTF-8 limit.
enum { PATH_CAPACITY = 4096 };

#ifdef _WIN32
static int windows_utf8_path(const uint8_t *path, uintptr_t length, wchar_t name[PATH_CAPACITY]) {
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) return 0;
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)path,
                                   (int)length, name, PATH_CAPACITY - 1);
    if (units > 0) name[units] = L'\0';
    return units;
}

// Construct an absolute extended-length name before using the Win32 paths.
static int windows_path(const uint8_t *path, uintptr_t length, wchar_t output[PATH_CAPACITY]) {
    wchar_t name[PATH_CAPACITY], absolute[PATH_CAPACITY];
    int units = windows_utf8_path(path, length, name);
    if (units <= 0) return 0;
    for (int i = 0; i < units; ++i) if (name[i] == L'/') name[i] = L'\\';
    if (wcsncmp(name, L"\\\\?\\", 4) == 0) {
        memcpy(output, name, (units + 1) * sizeof(*name));
        return 1;
    }
    DWORD count = GetFullPathNameW(name, PATH_CAPACITY, absolute, NULL);
    if (!count || count >= PATH_CAPACITY - 8) return 0;
    if (absolute[0] == L'\\' && absolute[1] == L'\\') {
        wcscpy(output, L"\\\\?\\UNC\\");
        wcscpy(output + 8, absolute + 2);
    } else {
        wcscpy(output, L"\\\\?\\");
        wcscpy(output + 4, absolute);
    }
    return 1;
}
#endif

#ifdef _WIN32
enum { CACHE_READ_MAX_FILES = 128, CACHE_READ_MAX_WORKERS = 16 };

typedef struct {
    const uint8_t *path;
    uintptr_t path_length;
    uint8_t *bytes;
    uintptr_t length;
} CacheReadItem;

typedef struct {
    CacheReadItem items[CACHE_READ_MAX_FILES];
    DWORD limit;
    LONG count;
    volatile LONG next;
} CacheReadBatch;

static void cache_read_file(CacheReadItem *item, DWORD limit) {
    wchar_t name[PATH_CAPACITY];
    if (!windows_utf8_path(item->path, item->path_length, name) ||
        ((name[0] == L'\\' || name[0] == L'/') && (name[1] == L'\\' || name[1] == L'/'))) return;
    const DWORD attributes = GetFileAttributesW(name);
    if (attributes == INVALID_FILE_ATTRIBUTES ||
        (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT))) return;
    HANDLE file = CreateFileW(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                              NULL, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (file == INVALID_HANDLE_VALUE) return;
    FILE_ATTRIBUTE_TAG_INFO tag;
    LARGE_INTEGER size;
    uint8_t *data = NULL;
    int ok = GetFileType(file) == FILE_TYPE_DISK &&
        GetFileInformationByHandleEx(file, FileAttributeTagInfo, &tag, sizeof(tag)) &&
        !(tag.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT)) &&
        GetFileSizeEx(file, &size) && size.QuadPart > 0 && size.QuadPart <= limit;
    if (ok) {
        const DWORD length = (DWORD)size.QuadPart;
        DWORD got;
        uint8_t tail;
        data = malloc(length);
        ok = data && ReadFile(file, data, length, &got, NULL) && got == length &&
            ReadFile(file, &tail, 1, &got, NULL) && got == 0;
    }
    if (CloseHandle(file) && ok) {
        item->bytes = data;
        item->length = (uintptr_t)size.QuadPart;
    } else {
        free(data);
    }
}

static void cache_read_worker(CacheReadBatch *batch) {
    for (;;) {
        LONG index = InterlockedIncrement(&batch->next) - 1;
        if (index >= batch->count) return;
        cache_read_file(&batch->items[index], batch->limit);
    }
}

static VOID CALLBACK cache_read_work(PTP_CALLBACK_INSTANCE instance, PVOID context, PTP_WORK work) {
    (void)instance;
    (void)work;
    cache_read_worker(context);
}
#endif

uintptr_t zdev_cache_read_batch(uint8_t *paths, uintptr_t length, uintptr_t limit) {
#ifdef _WIN32
    if (!length || !limit || limit > 2 * 1024 * 1024) return 0;
    CacheReadBatch *batch = calloc(1, sizeof(*batch));
    if (!batch) return 0;
    batch->limit = (DWORD)limit;
    const uint8_t *cursor = paths;
    while (length && batch->count < CACHE_READ_MAX_FILES) {
        const uint8_t *end = memchr(cursor, 0, length);
        if (!end || end == cursor) break;
        CacheReadItem *item = &batch->items[batch->count++];
        item->path = cursor;
        item->path_length = (uintptr_t)(end - cursor);
        length -= item->path_length + 1;
        cursor = end + 1;
    }
    if (length || batch->count < 8 || (uintptr_t)batch->count * limit > 64 * 1024 * 1024) {
        free(batch);
        return 0;
    }
    PTP_WORK work = CreateThreadpoolWork(cache_read_work, batch, NULL);
    if (work) {
        for (LONG i = 1; i < CACHE_READ_MAX_WORKERS && i < batch->count; ++i) SubmitThreadpoolWork(work);
    }
    cache_read_worker(batch);
    if (work) {
        WaitForThreadpoolWorkCallbacks(work, FALSE);
        CloseThreadpoolWork(work);
    }
    return (uintptr_t)batch;
#else
    (void)paths; (void)length; (void)limit;
    return 0;
#endif
}

uint8_t *zdev_cache_read_bytes(uintptr_t token, uintptr_t index, uint8_t *length_output) {
    uintptr_t length = 0;
    uint8_t *bytes = NULL;
#ifdef _WIN32
    const CacheReadBatch *batch = (const CacheReadBatch *)token;
    if (batch && index < (uintptr_t)batch->count) {
        length = batch->items[index].length;
        bytes = batch->items[index].bytes;
    }
#else
    (void)token; (void)index;
#endif
    memcpy(length_output, &length, sizeof(length));
    return bytes;
}

void zdev_cache_read_close(uintptr_t token) {
#ifdef _WIN32
    CacheReadBatch *batch = (CacheReadBatch *)token;
    if (!batch) return;
    for (LONG i = 0; i < batch->count; ++i) free(batch->items[i].bytes);
    free(batch);
#else
    (void)token;
#endif
}

#ifdef _WIN32
uintptr_t zdev_formatter_disk_path(uint8_t *path, uintptr_t length,
                                   uint8_t *output, uintptr_t capacity) {
    wchar_t name[PATH_CAPACITY];
    if (capacity > INT32_MAX || !windows_path(path, length, name)) return 0;
    return (uintptr_t)WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, name,
                                         (int)wcslen(name), (char *)output,
                                         (int)capacity, NULL, NULL);
}
#endif

uintptr_t zdev_native_lexical_source(uint8_t *path, uintptr_t length,
                                    uint8_t *output, uintptr_t capacity) {
    if (!length || memchr(path, '\0', length)) return 0;
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (capacity > INT32_MAX || !windows_path(path, length, name)) return 0;
    const wchar_t *spelling = name;
    const int verbatim = length >= 4 && path[2] == '?' &&
        (path[0] == '\\' || path[0] == '/') &&
        (path[1] == '\\' || path[1] == '/') &&
        (path[3] == '\\' || path[3] == '/');
    if (!verbatim) {
        spelling = name + 4;
        if (wcsncmp(name, L"\\\\?\\UNC\\", 8) == 0) {
            name[6] = L'\\';
            spelling = name + 6;
        }
    }
    return (uintptr_t)WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, spelling,
                                         (int)wcslen(spelling), (char *)output,
                                         (int)capacity, NULL, NULL);
#else
    size_t used = 0;
    if (path[0] != '/') {
        if (!capacity || !getcwd((char *)output, capacity)) return 0;
        used = strlen((char *)output);
    } else {
        if (!capacity) return 0;
        output[used++] = '/';
        if (length > 2 && path[1] == '/' && path[2] != '/') {
            if (used == capacity) return 0;
            output[used++] = '/';
        }
    }
    // Retain parent components, which can traverse a symbolic link at runtime.
    for (size_t start = 0; start < length;) {
        while (start < length && path[start] == '/') ++start;
        size_t end = start;
        while (end < length && path[end] != '/') ++end;
        if (start == end) break;
        const size_t size = end - start;
        if (!(size == 1 && path[start] == '.')) {
            if (output[used - 1] != '/') {
                if (used == capacity) return 0;
                output[used++] = '/';
            }
            if (size > capacity - used) return 0;
            memcpy(output + used, path + start, size);
            used += size;
        }
        start = end;
    }
    if (path[length - 1] == '/' && output[used - 1] != '/') {
        if (used == capacity) return 0;
        output[used++] = '/';
    }
    return used;
#endif
}

#ifdef _WIN32
uintptr_t zdev_native_oem_filename(uint8_t *path, uintptr_t length,
                                   uint8_t *output, uintptr_t capacity) {
    wchar_t name[PATH_CAPACITY];
    if (!length || length >= PATH_CAPACITY || capacity > INT32_MAX) return 0;
    const int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)path,
                                          (int)length, name, PATH_CAPACITY);
    if (!units) return 0;
    return (uintptr_t)WideCharToMultiByte(CP_OEMCP, 0, name, units, (char *)output,
                                         (int)capacity, NULL, NULL);
}
#endif

uint32_t zdev_payload_is_regular_entry(uint8_t *path, uintptr_t length) {
    if (length == 0 || length >= PATH_CAPACITY || memchr(path, 0, length)) {
        return 0;
    }
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    const DWORD attributes = GetFileAttributesW(name);
    return attributes != INVALID_FILE_ATTRIBUTES
        && !(attributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE));
#else
    char name[PATH_CAPACITY];
    memcpy(name, path, length);
    name[length] = '\0';
    struct stat metadata;
    return lstat(name, &metadata) == 0
        && (S_ISREG(metadata.st_mode) || S_ISDIR(metadata.st_mode));
#endif
}

#ifdef _WIN32
static HANDLE open_published_entry_with_retry(const wchar_t *path, int directory, DWORD *delay) {
    const DWORD flags = FILE_FLAG_OPEN_REPARSE_POINT | (directory ? FILE_FLAG_BACKUP_SEMANTICS : 0);
    HANDLE handle;
    for (;;) {
        handle = CreateFileW(path, directory ? FILE_TRAVERSE : GENERIC_READ, FILE_SHARE_READ,
                             NULL, OPEN_EXISTING, flags, NULL);
        if (handle != INVALID_HANDLE_VALUE) break;
        if (!delay || GetLastError() != ERROR_SHARING_VIOLATION || *delay > 32) return handle;
        Sleep(*delay);
        *delay *= 2;
    }
    BY_HANDLE_FILE_INFORMATION info;
    if (!GetFileInformationByHandle(handle, &info) || GetFileType(handle) != FILE_TYPE_DISK ||
        (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)) ||
        !!(info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != directory) {
        CloseHandle(handle);
        return INVALID_HANDLE_VALUE;
    }
    return handle;
}

static HANDLE open_published_entry(const wchar_t *path, int directory) {
    return open_published_entry_with_retry(path, directory, NULL);
}

static HANDLE open_published_path(const uint8_t *path, uintptr_t length) {
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return INVALID_HANDLE_VALUE;
    wchar_t *root = wcschr(name + 4, L'\\');
    if (root && wcsncmp(name + 4, L"UNC\\", 4) == 0) {
        root = wcschr(root + 1, L'\\');
        if (root) root = wcschr(root + 1, L'\\');
    }
    if (!root) return INVALID_HANDLE_VALUE;

    // Keep the verified directories pinned without write or delete sharing
    // until the final file is open. Each prefix opens its own entry.
    HANDLE ancestors[PATH_CAPACITY / 2];
    // Share one backoff budget across the whole path, including pinned ancestors.
    DWORD delay = 1;
    size_t count = 0;
    HANDLE file = INVALID_HANDLE_VALUE;
    for (wchar_t *part = root + 1; *part;) {
        wchar_t *end = wcschr(part, L'\\');
        if (!end) {
            file = open_published_entry_with_retry(name, 0, &delay);
            break;
        }
        if (end == part || count == sizeof(ancestors) / sizeof(*ancestors)) break;
        *end = L'\0';
        HANDLE directory = open_published_entry_with_retry(name, 1, &delay);
        *end = L'\\';
        if (directory == INVALID_HANDLE_VALUE) break;
        ancestors[count++] = directory;
        part = end + 1;
    }
    while (count) CloseHandle(ancestors[--count]);
    return file;
}

#include "msvc_generated_inputs.h"

void zdev_sha256_bytes(uint8_t *input, uintptr_t length, uint8_t output[64]);

typedef struct MsvcInputHandle {
    struct MsvcInputHandle *next;
    struct MsvcInputHandle *bucket_next;
    HANDLE handle;
    int checked_case;
    int directory;
    int generated_scanned;
    size_t generated_checked_candidates;
    FILE_BASIC_INFO basic;
    uint8_t generated_digest[64];
    wchar_t path[];
} MsvcInputHandle;

typedef struct MsvcDirectoryWatch {
    struct MsvcDirectoryWatch *next;
    HANDLE directory;
    OVERLAPPED read;
    DWORD changes[2048];
    DWORD *wide_changes;
    wchar_t *missing;
    size_t generated_checked_candidates;
    wchar_t path[];
} MsvcDirectoryWatch;

typedef struct {
    MsvcInputHandle *handles;
    MsvcInputHandle **generated_buckets;
    MsvcDirectoryWatch *watches;
    unsigned watch_count;
    int wide_watches;
    GeneratedTokenSet *generated;
} MsvcInputGuard;

static int pin_msvc_input_path(MsvcInputGuard *guard, wchar_t *path, int directory,
                               int reported, unsigned junction_depth);

enum {
    GENERATED_HANDLE_BUCKETS = 2048,
    MSVC_WIDE_NOTIFICATION_BYTES = 64 * 1024,
    GENERATED_INPUT_NEW = 1,
    GENERATED_INPUT_PINNED = 2
};

static int read_msvc_directory_changes(MsvcDirectoryWatch *watch) {
    if (!ResetEvent(watch->read.hEvent)) return 0;
    return ReadDirectoryChangesW(watch->directory, watch->wide_changes ? watch->wide_changes : watch->changes,
        watch->wide_changes ? MSVC_WIDE_NOTIFICATION_BYTES : sizeof(watch->changes), !watch->missing,
        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES |
        FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_CREATION | FILE_NOTIFY_CHANGE_SECURITY,
        NULL, &watch->read, NULL);
}

static int msvc_name_equal(const wchar_t *name, DWORD length, const wchar_t *other) {
    return CompareStringOrdinal(name, length, other, -1, TRUE) == CSTR_EQUAL;
}

static int msvc_pinned_metadata_event(const MsvcInputGuard *guard, const wchar_t *directory,
                                      DWORD directory_length, const wchar_t *name, DWORD length) {
    DWORD basename = length;
    while (basename && name[basename - 1] != L'\\') --basename;
    for (const MsvcInputHandle *entry = guard->handles; entry; entry = entry->next) {
        if (entry->directory) continue;
        const wchar_t *filename = wcsrchr(entry->path, L'\\');
        if (!filename || !msvc_name_equal(name + basename, length - basename, filename + 1)) continue;
        wchar_t resolved[PATH_CAPACITY];
        const DWORD size = GetFinalPathNameByHandleW(entry->handle, resolved, PATH_CAPACITY, FILE_NAME_NORMALIZED);
        if (!size || size >= PATH_CAPACITY) return 1;
        if (size == directory_length + 1 + length && resolved[directory_length] == L'\\' &&
            CompareStringOrdinal(resolved, directory_length, directory, directory_length, TRUE) == CSTR_EQUAL &&
            msvc_name_equal(name, length, resolved + directory_length + 1)) return 1;
    }
    return 0;
}

static int msvc_observable_event(const MsvcDirectoryWatch *watch, const MsvcInputGuard *guard,
                                 const wchar_t *directory, DWORD directory_length, const wchar_t *stage,
                                 const FILE_NOTIFY_INFORMATION *event) {
    DWORD length = event->FileNameLength / sizeof(wchar_t);
    const wchar_t *name = event->FileName;
    if (watch->missing) return msvc_name_equal(name, length, watch->missing);
    if (guard->generated) {
        if (!stage) return 1;
        if (*stage) {
            const size_t stage_length = wcslen(stage);
            if (length < stage_length || CompareStringOrdinal(name, (int)stage_length, stage, -1, TRUE) != CSTR_EQUAL)
                return 1;
            if (length == stage_length) return event->Action != FILE_ACTION_MODIFIED;
            if (name[stage_length] != L'\\') return 1;
            name += stage_length + 1;
            length -= (DWORD)stage_length + 1;
        }
        // Apply the same rule to a stage-relative name from either the direct
        // watch or an ancestor search root. Driver outputs cannot be headers.
        if (length && name[0] == L'.') return 0;
        size_t first = 0, dot = 0;
        for (; first < length && name[first] != L'\\'; ++first) {
            if (name[first] == L'.') dot = first;
        }
        if (!dot) return 1;
        const wchar_t *suffix = name + dot;
        const DWORD size = (DWORD)(first - dot);
        return msvc_name_equal(suffix, size, L".h") || msvc_name_equal(suffix, size, L".c") ||
            msvc_name_equal(suffix, size, L".inl") || msvc_name_equal(suffix, size, L".inc");
    }
    if (stage) {
        const size_t stage_length = wcslen(stage);
        if (length >= stage_length &&
            CompareStringOrdinal(name, (int)stage_length, stage, (int)stage_length, TRUE) == CSTR_EQUAL) {
            if (length == stage_length) return event->Action != FILE_ACTION_MODIFIED;
            if (name[stage_length] == L'\\') return 0;
        }
    }
    return event->Action != FILE_ACTION_MODIFIED ||
           msvc_pinned_metadata_event(guard, directory, directory_length, name, length);
}

static int msvc_changes_admitted(MsvcDirectoryWatch *watch, const MsvcInputGuard *guard,
                                 DWORD count, const wchar_t *stage) {
    wchar_t directory[PATH_CAPACITY];
    DWORD length = GetFinalPathNameByHandleW(watch->directory, directory, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    if (!length || length >= PATH_CAPACITY) return 0;
    if (directory[length - 1] == L'\\') --length;
    const wchar_t *stage_entry = NULL;
    if (guard->generated && wcslen(stage) == length &&
        CompareStringOrdinal(stage, length, directory, length, TRUE) == CSTR_EQUAL)
        stage_entry = L"";
    else if (wcslen(stage) > length && stage[length] == L'\\' &&
        CompareStringOrdinal(stage, length, directory, length, TRUE) == CSTR_EQUAL)
        stage_entry = stage + length + 1;
    const uint8_t *records = (const uint8_t *)(watch->wide_changes ? watch->wide_changes : watch->changes);
    const DWORD prefix = FIELD_OFFSET(FILE_NOTIFY_INFORMATION, FileName);
    for (DWORD offset = 0; count - offset >= prefix;) {
        const FILE_NOTIFY_INFORMATION *event = (const FILE_NOTIFY_INFORMATION *)(records + offset);
        const DWORD remaining = count - offset;
        if (!event->FileNameLength || event->FileNameLength % sizeof(wchar_t) ||
            event->FileNameLength > remaining - prefix ||
            msvc_observable_event(watch, guard, directory, length, stage_entry, event)) return 0;
        if (!event->NextEntryOffset) return 1;
        if (event->NextEntryOffset % sizeof(DWORD) || event->NextEntryOffset < prefix + event->FileNameLength ||
            event->NextEntryOffset >= remaining) return 0;
        offset += event->NextEntryOffset;
    }
    return 0;
}

static int msvc_directory_unchanged(MsvcDirectoryWatch *watch, const MsvcInputGuard *guard, const wchar_t *stage) {
    enum { MAX_NOTIFICATION_BATCHES = 16 };
    for (unsigned pass = 0; pass < MAX_NOTIFICATION_BATCHES; ++pass) {
        DWORD count;
        if (!GetOverlappedResult(watch->directory, &watch->read, &count, FALSE))
            return GetLastError() == ERROR_IO_INCOMPLETE;
        // Reject overflow. The existing directory handle collects changes
        // between asynchronous reads as well as while a read is pending.
        if (!count || !msvc_changes_admitted(watch, guard, count, stage) ||
            !read_msvc_directory_changes(watch)) return 0;
    }
    return 0;
}

static int find_msvc_watch_directory(const wchar_t *name, wchar_t *directory, size_t *missing) {
    wcscpy(directory, name);
    *missing = 0;
    for (;;) {
        const DWORD attributes = GetFileAttributesW(directory);
        if (attributes != INVALID_FILE_ATTRIBUTES) return (attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        const DWORD error = GetLastError();
        if ((error != ERROR_FILE_NOT_FOUND && error != ERROR_PATH_NOT_FOUND) || wcslen(directory) <= 7) return 0;
        wchar_t *last = wcsrchr(directory, L'\\');
        *missing = (size_t)(last + 1 - directory);
        directory[*missing == 7 ? 7 : *missing - 1] = L'\0';
    }
}

static void close_msvc_directory_watch(MsvcDirectoryWatch *watch) {
    if (watch->read.hEvent) {
        DWORD count;
        CancelIoEx(watch->directory, &watch->read);
        GetOverlappedResult(watch->directory, &watch->read, &count, TRUE);
        CloseHandle(watch->read.hEvent);
    }
    CloseHandle(watch->directory);
    free(watch->wide_changes);
    free(watch);
}

static int msvc_input_case_insensitive(HANDLE directory) {
    FILE_CASE_SENSITIVE_INFO info;
    return GetFileInformationByHandleEx(directory, FileCaseSensitiveInfo, &info, sizeof(info)) &&
           !(info.Flags & FILE_CS_FLAG_CASE_SENSITIVE_DIR);
}

static MsvcInputHandle **msvc_generated_input_bucket(const MsvcInputGuard *guard, const wchar_t *path) {
    uint32_t hash = 2166136261u;
    for (const wchar_t *part = path; *part; ++part) hash = (hash ^ (uint32_t)*part) * 16777619u;
    return &guard->generated_buckets[hash % GENERATED_HANDLE_BUCKETS];
}

static MsvcInputHandle *find_msvc_input(const MsvcInputGuard *guard, const wchar_t *path) {
    if (guard->generated_buckets) {
        for (MsvcInputHandle *entry = *msvc_generated_input_bucket(guard, path); entry; entry = entry->bucket_next) {
            if (!wcscmp(entry->path, path)) return entry;
        }
    } else {
        for (MsvcInputHandle *entry = guard->handles; entry; entry = entry->next) {
            if (!wcscmp(entry->path, path)) return entry;
        }
    }
    return NULL;
}

// The junction and the directories on its target path must both stay
// pinned. A resolved filename alone would lose the junction's identity.
static int pin_msvc_junction(MsvcInputGuard *guard, HANDLE junction, int reported, unsigned depth) {
    if (depth == 0) return 0;
    union {
        wchar_t aligned[MAXIMUM_REPARSE_DATA_BUFFER_SIZE / sizeof(wchar_t)];
        uint8_t bytes[MAXIMUM_REPARSE_DATA_BUFFER_SIZE];
    } data;
    DWORD size;
    if (!DeviceIoControl(junction, FSCTL_GET_REPARSE_POINT, NULL, 0,
                         data.bytes, sizeof(data.bytes), &size, NULL) || size < 16) return 0;
    DWORD tag;
    WORD offset, length;
    memcpy(&tag, data.bytes, sizeof(tag));
    memcpy(&offset, data.bytes + 8, sizeof(offset));
    memcpy(&length, data.bytes + 10, sizeof(length));
    if (tag != IO_REPARSE_TAG_MOUNT_POINT || offset % sizeof(wchar_t) || length % sizeof(wchar_t) ||
        offset > size - 16 || length > size - 16 - offset) return 0;
    const wchar_t *target = data.aligned + (16 + offset) / sizeof(wchar_t);
    const size_t count = length / sizeof(wchar_t);
    if (count < 7 || count >= PATH_CAPACITY || wmemcmp(target, L"\\??\\", 4) ||
        target[5] != L':' || target[6] != L'\\' || wmemchr(target, L'\0', count)) return 0;
    wchar_t name[PATH_CAPACITY];
    wmemcpy(name, target, count);
    name[1] = L'\\';
    name[count] = L'\0';
    size_t end = count;
    while (end > 7 && name[end - 1] == L'\\') name[--end] = L'\0';
    return pin_msvc_input_path(guard, name, 1, reported, depth - 1);
}

static int pin_msvc_input(MsvcInputGuard *guard, const wchar_t *path, int directory,
                          int reported, unsigned junction_depth) {
    const MsvcInputHandle *pinned = find_msvc_input(guard, path);
    if (pinned && (!directory || !reported || pinned->checked_case)) return 1;
    MsvcInputHandle *entry = malloc(sizeof(*entry) + (wcslen(path) + 1) * sizeof(wchar_t));
    if (!entry) return 0;
    // Pin the directory entry against removal while allowing the driver to
    // move other translation units into the staging directory.
    const DWORD sharing = directory ? FILE_SHARE_READ | FILE_SHARE_WRITE : FILE_SHARE_READ;
    const DWORD flags = FILE_FLAG_OPEN_REPARSE_POINT | (directory ? FILE_FLAG_BACKUP_SEMANTICS : 0);
    const DWORD access = directory ? FILE_TRAVERSE | FILE_READ_ATTRIBUTES : GENERIC_READ;
    entry->handle = CreateFileW(path, access, sharing, NULL, OPEN_EXISTING, flags, NULL);
    BY_HANDLE_FILE_INFORMATION info;
    if (entry->handle == INVALID_HANDLE_VALUE || !GetFileInformationByHandle(entry->handle, &info) ||
        GetFileType(entry->handle) != FILE_TYPE_DISK || (info.dwFileAttributes & FILE_ATTRIBUTE_DEVICE) ||
        !!(info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != directory) goto failed;
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) {
        if (!directory) goto failed;
        HANDLE junction = CreateFileW(path, access, FILE_SHARE_READ, NULL, OPEN_EXISTING, flags, NULL);
        if (junction == INVALID_HANDLE_VALUE) goto failed;
        CloseHandle(entry->handle);
        entry->handle = junction;
        if (!pin_msvc_junction(guard, junction, reported, junction_depth)) goto failed;
    } else if (directory && reported && !msvc_input_case_insensitive(entry->handle)) {
        goto failed;
    }
    entry->checked_case = reported;
    entry->directory = directory;
    entry->generated_scanned = 0;
    entry->generated_checked_candidates = 0;
    if (!directory && !GetFileInformationByHandleEx(entry->handle, FileBasicInfo, &entry->basic, sizeof(entry->basic)))
        goto failed;
    wcscpy(entry->path, path);
    if (guard->generated_buckets) {
        MsvcInputHandle **bucket = msvc_generated_input_bucket(guard, path);
        entry->bucket_next = *bucket;
        *bucket = entry;
    }
    entry->next = guard->handles;
    guard->handles = entry;
    return 1;
failed:
    if (entry->handle != INVALID_HANDLE_VALUE) CloseHandle(entry->handle);
    free(entry);
    return 0;
}

static int pin_msvc_input_path(MsvcInputGuard *guard, wchar_t *path, int directory,
                               int reported, unsigned junction_depth) {
    if (reported) {
        const wchar_t first = path[7];
        path[7] = L'\0';
        int held = pin_msvc_input(guard, path, 1, reported, junction_depth);
        path[7] = first;
        if (!held) return 0;
    }
    for (wchar_t *part = path + 7; *part;) {
        wchar_t *end = wcschr(part, L'\\');
        if (!end) return pin_msvc_input(guard, path, directory, reported, junction_depth);
        if (end == part) return 0;
        *end = L'\0';
        int held = pin_msvc_input(guard, path, 1, reported, junction_depth);
        *end = L'\\';
        if (!held) return 0;
        part = end + 1;
    }
    return directory && !path[7];
}

// MSVC defaults and the Win32 imports of the hosted runtime. A search result
// outside this set cannot be recorded as an implicit dependency of a staged link.
static const wchar_t *const msvc_link_library_names[] = {
    L"advapi32.lib", L"bcrypt.lib", L"dbghelp.lib", L"delayimp.lib", L"iphlpapi.lib",
    L"kernel32.lib", L"libcmt.lib", L"libucrt.lib", L"libvcruntime.lib", L"oldnames.lib",
    L"ole32.lib", L"psapi.lib", L"shell32.lib", L"user32.lib", L"userenv.lib",
    L"uuid.lib", L"ws2_32.lib",
};
enum {
    MSVC_LINK_ROOT_LIMIT = 12,
    MSVC_LINK_DIRECTORY_LIMIT = 96,
    MSVC_LINK_LIBRARY_LIMIT = sizeof(msvc_link_library_names) / sizeof(*msvc_link_library_names),
};

typedef struct {
    HANDLE handle;
    FILE_ID_INFO identity;
    wchar_t *path;
} MsvcLinkLibrary;

typedef struct {
    HANDLE directories[MSVC_LINK_DIRECTORY_LIMIT];
    size_t directory_count;
    MsvcLinkLibrary libraries[MSVC_LINK_LIBRARY_LIMIT];
    size_t library_count;
} MsvcLinkGuard;

static void close_msvc_link_guard(MsvcLinkGuard *guard) {
    if (!guard) return;
    for (size_t i = 0; i < guard->library_count; ++i) {
        CloseHandle(guard->libraries[i].handle);
        free(guard->libraries[i].path);
    }
    while (guard->directory_count) CloseHandle(guard->directories[--guard->directory_count]);
    free(guard);
}

static int same_msvc_link_path(const wchar_t *left, const wchar_t *right) {
    return CompareStringOrdinal(left, -1, right, -1, TRUE) == CSTR_EQUAL;
}

static int same_msvc_link_identity(const FILE_ID_INFO *left, const FILE_ID_INFO *right) {
    return left->VolumeSerialNumber == right->VolumeSerialNumber &&
        !memcmp(&left->FileId, &right->FileId, sizeof(left->FileId));
}

static int msvc_link_absolute_path(const uint8_t *path, uintptr_t length) {
    // A drive-qualified local spelling keeps network and device aliases out of
    // the proof. The normal linker still handles paths this guard cannot admit.
    return length >= 3 && ((path[0] >= 'A' && path[0] <= 'Z') || (path[0] >= 'a' && path[0] <= 'z')) &&
        path[1] == ':' && (path[2] == '/' || path[2] == '\\');
}

static int pin_msvc_link_root(MsvcLinkGuard *guard, wchar_t root[PATH_CAPACITY]) {
    size_t length = wcslen(root);
    while (length > 7 && root[length - 1] == L'\\') root[--length] = L'\0';
    for (wchar_t *part = root + 7; *part;) {
        wchar_t *end = wcschr(part, L'\\');
        if (end == part || guard->directory_count == MSVC_LINK_DIRECTORY_LIMIT) return 0;
        if (end) *end = L'\0';
        HANDLE directory = open_published_entry(root, 1);
        if (end) *end = L'\\';
        if (directory == INVALID_HANDLE_VALUE) return 0;
        guard->directories[guard->directory_count++] = directory;
        if (!end) break;
        part = end + 1;
    }
    return 1;
}

static int pin_msvc_link_library(MsvcLinkGuard *guard, const wchar_t *path) {
    HANDLE file = open_published_entry(path, 0);
    if (file == INVALID_HANDLE_VALUE) return 0;
    wchar_t canonical[PATH_CAPACITY];
    FILE_ID_INFO identity;
    DWORD count = GetFinalPathNameByHandleW(file, canonical, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    if (!count || count >= PATH_CAPACITY || !same_msvc_link_path(path, canonical) ||
        !GetFileInformationByHandleEx(file, FileIdInfo, &identity, sizeof(identity))) {
        CloseHandle(file);
        return 0;
    }
    wchar_t *saved = malloc((count + 1) * sizeof(*saved));
    if (!saved) {
        CloseHandle(file);
        return 0;
    }
    memcpy(saved, canonical, (count + 1) * sizeof(*saved));
    guard->libraries[guard->library_count++] = (MsvcLinkLibrary){file, identity, saved};
    return 1;
}

static MsvcLinkGuard *open_msvc_link_guard(const uint8_t *roots, uintptr_t length) {
    MsvcLinkGuard *guard = calloc(1, sizeof(*guard));
    if (!guard) return NULL;
    wchar_t directories[MSVC_LINK_ROOT_LIMIT][PATH_CAPACITY];
    size_t root_count = 0;
    for (uintptr_t start = 0; start < length;) {
        uintptr_t end = start;
        while (end < length && roots[end] != ';') ++end;
        if (end > start) {
            if (root_count == MSVC_LINK_ROOT_LIMIT || !msvc_link_absolute_path(roots + start, end - start) ||
                !windows_path(roots + start, end - start, directories[root_count]) ||
                !pin_msvc_link_root(guard, directories[root_count])) {
                close_msvc_link_guard(guard);
                return NULL;
            }
            ++root_count;
        }
        start = end + 1;
    }
    for (size_t i = 0; i < MSVC_LINK_LIBRARY_LIMIT; ++i) {
        for (size_t root = 0; root < root_count; ++root) {
            wchar_t candidate[PATH_CAPACITY];
            if (swprintf(candidate, PATH_CAPACITY, L"%ls\\%ls", directories[root], msvc_link_library_names[i]) < 0) break;
            DWORD attrs = GetFileAttributesW(candidate);
            if (attrs == INVALID_FILE_ATTRIBUTES && GetLastError() == ERROR_FILE_NOT_FOUND) continue;
            if (attrs != INVALID_FILE_ATTRIBUTES) (void)pin_msvc_link_library(guard, candidate);
            // An unguardable earlier candidate shadows every following root.
            break;
        }
    }
    if (!guard->library_count) {
        close_msvc_link_guard(guard);
        return NULL;
    }
    return guard;
}
#else
static int open_published_path(const uint8_t *path, uintptr_t length) {
    if (!length || length >= PATH_CAPACITY || path[0] != '/' || memchr(path, 0, length)) return -1;
    char name[PATH_CAPACITY];
    memcpy(name, path, length);
    name[length] = '\0';
    const int flags = O_CLOEXEC | O_NOFOLLOW;
#if defined(O_PATH)
    const int directory = flags | O_DIRECTORY | O_PATH;
#elif defined(O_SEARCH)
    const int directory = flags | O_DIRECTORY | O_SEARCH;
#else
    const int directory = flags | O_DIRECTORY | O_RDONLY;
#endif
    int parent = open("/", directory);
    if (parent < 0) return -1;
    for (char *part = name + 1;;) {
        char *end = strchr(part, '/');
        if (end) *end = '\0';
        if (!*part || !strcmp(part, ".") || !strcmp(part, "..")) {
            close(parent);
            return -1;
        }
        int child = openat(parent, part, end ? directory : (flags | O_RDONLY | O_NONBLOCK));
        close(parent);
        if (!end || child < 0) return child;
        parent = child;
        part = end + 1;
    }
}
#endif

uintptr_t zdev_msvc_input_guard_open(void) {
#ifdef _WIN32
    return (uintptr_t)calloc(1, sizeof(MsvcInputGuard));
#else
    return 0;
#endif
}

uint32_t zdev_msvc_input_guard_hold(uintptr_t token, const uint8_t *path, uintptr_t length, uint32_t reported) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY];
    if (!guard || !msvc_link_absolute_path(path, length) || !windows_path(path, length, name)) return 0;
    return pin_msvc_input_path(guard, name, 0, reported != 0, 8);
#else
    (void)token; (void)path; (void)length; (void)reported;
    return 0;
#endif
}

uint32_t zdev_msvc_watch_directory(uintptr_t token, const uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    enum { watch_limit = 512 };
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY], directory[PATH_CAPACITY];
    if (!guard || !msvc_link_absolute_path(path, length) || !windows_path(path, length, name)) return 0;
    size_t end = wcslen(name);
    while (end > 7 && name[end - 1] == L'\\') name[--end] = L'\0';
    for (MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        if (!wcscmp(watch->path, name)) return 1;
    }
    size_t missing;
    if (guard->watch_count == watch_limit || !find_msvc_watch_directory(name, directory, &missing) ||
        !pin_msvc_input_path(guard, directory, 1, 1, 8)) return 0;
    const size_t missing_length = missing ? wcscspn(name + missing, L"\\") : 0;
    MsvcDirectoryWatch *watch = calloc(1, sizeof(*watch) + (end + missing_length + 2) * sizeof(wchar_t));
    if (!watch) return 0;
    if (missing) {
        watch->missing = watch->path + end + 1;
        wmemcpy(watch->missing, name + missing, missing_length);
    }
    watch->directory = CreateFileW(directory, FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                   NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, NULL);
    if (watch->directory == INVALID_HANDLE_VALUE) {
        free(watch);
        return 0;
    }
    if (guard->generated || guard->wide_watches) {
        watch->wide_changes = malloc(MSVC_WIDE_NOTIFICATION_BYTES);
        if (!watch->wide_changes) {
            close_msvc_directory_watch(watch);
            return 0;
        }
    }
    watch->read.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!watch->read.hEvent || !read_msvc_directory_changes(watch)) {
        if (watch->read.hEvent) CloseHandle(watch->read.hEvent);
        CloseHandle(watch->directory);
        free(watch->wide_changes);
        free(watch);
        return 0;
    }
    wcscpy(watch->path, name);
    if (missing) {
        // Close the gap between finding an absent component and arming the
        // ancestor's observer. Only that first component can open the path.
        name[missing + missing_length] = L'\0';
        const DWORD attributes = GetFileAttributesW(name);
        const DWORD error = GetLastError();
        if (attributes != INVALID_FILE_ATTRIBUTES || (error != ERROR_FILE_NOT_FOUND && error != ERROR_PATH_NOT_FOUND)) {
            close_msvc_directory_watch(watch);
            return 0;
        }
    }
    watch->next = guard->watches;
    guard->watches = watch;
    ++guard->watch_count;
    return 1;
#else
    (void)token; (void)path; (void)length;
    return 0;
#endif
}

uint32_t zdev_msvc_check_observations(uintptr_t token, const uint8_t *stage, uintptr_t length) {
#ifdef _WIN32
    const MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY], canonical[PATH_CAPACITY];
    if (!guard || (guard->generated && guard->generated->invalid) || !windows_path(stage, length, name)) return 0;
    HANDLE marker = CreateFileW(name, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (marker == INVALID_HANDLE_VALUE) return 0;
    const DWORD resolved = GetFinalPathNameByHandleW(marker, canonical, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    CloseHandle(marker);
    if (!resolved || resolved >= PATH_CAPACITY) return 0;
    for (const MsvcInputHandle *entry = guard->handles; entry; entry = entry->next) {
        if (entry->directory) {
            if (guard->generated && entry->checked_case && !msvc_input_case_insensitive(entry->handle)) return 0;
            continue;
        }
        FILE_BASIC_INFO current;
        if (!GetFileInformationByHandleEx(entry->handle, FileBasicInfo, &current, sizeof(current)) ||
            current.ChangeTime.QuadPart != entry->basic.ChangeTime.QuadPart ||
            current.LastWriteTime.QuadPart != entry->basic.LastWriteTime.QuadPart ||
            current.FileAttributes != entry->basic.FileAttributes) return 0;
    }
    for (MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        if (!msvc_directory_unchanged(watch, guard, canonical)) {
            if (guard->generated) guard->generated->invalid = 1;
            return 0;
        }
    }
    return 1;
#else
    (void)token; (void)stage; (void)length;
    return 0;
#endif
}

uint32_t zdev_msvc_enable_generated_observations(uintptr_t token, uint32_t clang_cl) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    if (!guard || guard->generated || guard->watches || guard->handles) return 0;
    guard->generated = calloc(1, sizeof(*guard->generated));
    guard->generated_buckets = calloc(GENERATED_HANDLE_BUCKETS, sizeof(*guard->generated_buckets));
    if (guard->generated && guard->generated_buckets) {
        guard->generated->clang_cl = clang_cl != 0;
        return 1;
    }
    free(guard->generated_buckets);
    free(guard->generated);
    guard->generated_buckets = NULL;
    guard->generated = NULL;
    return 0;
#else
    (void)token; (void)clang_cl;
    return 0;
#endif
}

uint32_t zdev_msvc_enable_replay_observations(uintptr_t token) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    if (!guard || guard->watches) return 0;
    guard->wide_watches = 1;
    return 1;
#else
    (void)token;
    return 0;
#endif
}

uint32_t zdev_msvc_cache_outside_watches(uintptr_t token, const uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    const MsvcInputGuard *guard = (const MsvcInputGuard *)token;
    wchar_t cache[PATH_CAPACITY], root[PATH_CAPACITY];
    if (!guard || !guard->generated || !windows_path(path, length, cache)) return 0;
    HANDLE handle = CreateFileW(cache, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    const DWORD flags = FILE_NAME_NORMALIZED | VOLUME_NAME_GUID;
    DWORD size = GetFinalPathNameByHandleW(handle, cache, PATH_CAPACITY, flags);
    CloseHandle(handle);
    if (!size || size >= PATH_CAPACITY) return 0;
    if (cache[size - 1] == L'\\') --size;
    // Cache writes are indistinguishable from changes to watched include trees.
    for (const MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        DWORD n = GetFinalPathNameByHandleW(watch->directory, root, PATH_CAPACITY, flags);
        if (!n || n >= PATH_CAPACITY) return 0;
        if (root[n - 1] == L'\\') --n;
        if (watch->missing) {
            const size_t missing = wcslen(watch->missing);
            if (n + 1 + missing >= PATH_CAPACITY) return 0;
            root[n++] = L'\\';
            wmemcpy(root + n, watch->missing, missing);
            n += (DWORD)missing;
        }
        const DWORD common = size < n ? size : n;
        if (size != n && (size < n ? root[common] : cache[common]) != L'\\') continue;
        const int order = CompareStringOrdinal(cache, common, root, common, TRUE);
        if (!order || order == CSTR_EQUAL) return 0;
    }
    return 1;
#else
    (void)token; (void)path; (void)length;
    return 0;
#endif
}

#ifdef _WIN32
static int generated_direct_path(HANDLE handle, const wchar_t *spelling) {
    wchar_t canonical[PATH_CAPACITY];
    const DWORD length = GetFinalPathNameByHandleW(handle, canonical, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    return length && length < PATH_CAPACITY && CompareStringOrdinal(canonical, -1, spelling, -1, TRUE) == CSTR_EQUAL;
}

static int generated_path_watched(const MsvcInputGuard *guard, const wchar_t *name) {
    const size_t length = wcslen(name);
    for (const MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        const size_t root = wcslen(watch->path);
        if (!watch->missing && length > root && name[root] == L'\\' &&
            CompareStringOrdinal(name, (int)root, watch->path, (int)root, TRUE) == CSTR_EQUAL &&
            generated_direct_path(watch->directory, watch->path)) return 1;
    }
    return 0;
}

static int generated_scan_file(MsvcInputHandle *input, GeneratedTokenSet *tokens) {
    LARGE_INTEGER length;
    if (!GetFileSizeEx(input->handle, &length) || length.QuadPart < 0 || length.QuadPart > GENERATED_INPUT_LIMIT) return 0;
    const DWORD size = (DWORD)length.QuadPart;
    unsigned char *bytes = malloc(size ? size : 1);
    if (!bytes) return 0;
    DWORD got;
    int accepted = ReadFile(input->handle, bytes, size, &got, NULL) && got == size;
    if (accepted) {
        zdev_sha256_bytes(bytes, size, input->generated_digest);
        accepted = generated_scan_inputs(bytes, size, tokens);
    }
    free(bytes);
    return accepted;
}

static int generated_direct_candidates(const GeneratedTokenSet *tokens, const wchar_t *parent, size_t *checked) {
    wchar_t candidate[PATH_CAPACITY];
    // Scan each parent and literal candidate pair once. Directory watches
    // invalidate the proof if a checked name or any of its prefixes changes.
    for (; *checked < tokens->candidate_count; ++*checked) {
        if (swprintf(candidate, PATH_CAPACITY, L"%ls\\%hs", parent, tokens->candidates[*checked]) < 0) return 0;
        WIN32_FIND_DATAW data;
        HANDLE entry = FindFirstFileW(candidate, &data);
        if (entry != INVALID_HANDLE_VALUE) {
            FindClose(entry);
            // The directory entry matters even if its target does not exist.
            if (data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) return 0;
        } else {
            const DWORD error = GetLastError();
            if (error != ERROR_FILE_NOT_FOUND && error != ERROR_PATH_NOT_FOUND) return 0;
        }
    }
    return 1;
}

static size_t generated_watch_root_index(const MsvcInputGuard *guard, const wchar_t *path) {
    size_t index = 1;
    for (const MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next, ++index) {
        if (!watch->missing && !wcscmp(watch->path, path)) return index;
    }
    return 0;
}

static void generated_release_unadmitted(MsvcInputGuard *guard, const MsvcInputHandle *previous) {
    while (guard->handles != previous) {
        MsvcInputHandle *entry = guard->handles;
        guard->handles = entry->next;
        *msvc_generated_input_bucket(guard, entry->path) = entry->bucket_next;
        CloseHandle(entry->handle);
        free(entry);
    }
}
#endif

uint32_t zdev_msvc_observe_generated_input(uintptr_t token, const uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY];
    if (!guard || !guard->generated || guard->generated->invalid ||
        !msvc_link_absolute_path(path, length) || !windows_path(path, length, name)) return 0;
    const MsvcInputHandle *pinned = find_msvc_input(guard, name);
    if (pinned && !pinned->directory && pinned->generated_scanned) return GENERATED_INPUT_PINNED;
    if (!generated_path_watched(guard, name)) return 0;
    const MsvcInputHandle *previous = guard->handles;
    if (!pin_msvc_input_path(guard, name, 0, 1, 0)) {
        generated_release_unadmitted(guard, previous);
        return 0;
    }
    MsvcInputHandle *input = find_msvc_input(guard, name);
    GeneratedTokenSet tokens = *guard->generated;
    if (!input || input->directory || !generated_direct_path(input->handle, name) ||
        !generated_scan_file(input, &tokens)) {
        generated_release_unadmitted(guard, previous);
        return 0;
    }
    *wcsrchr(name, L'\\') = L'\0';
    MsvcInputHandle *parent = find_msvc_input(guard, name);
    if (parent && parent->directory) {
        parent->generated_scanned = 1;
        input->generated_scanned = 1;
        *guard->generated = tokens;
        return GENERATED_INPUT_NEW;
    }
    generated_release_unadmitted(guard, previous);
    return 0;
#else
    (void)token; (void)path; (void)length;
    return 0;
#endif
}

uint32_t zdev_msvc_generated_inputs_observable(uintptr_t token) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    if (!guard || !guard->generated || guard->generated->invalid) return 0;
    // Unsupported tokens require replay while prior captures retain their watches.
    if (!generated_tokens_observable(guard->generated)) return 0;
    for (MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        if (!watch->missing &&
            ((!watch->generated_checked_candidates && !generated_direct_path(watch->directory, watch->path)) ||
             !generated_direct_candidates(guard->generated, watch->path, &watch->generated_checked_candidates))) return 0;
    }
    for (MsvcInputHandle *parent = guard->handles; parent; parent = parent->next) {
        if (parent->directory && parent->generated_scanned && !generated_watch_root_index(guard, parent->path) &&
            !generated_direct_candidates(guard->generated, parent->path, &parent->generated_checked_candidates)) return 0;
    }
    return 1;
#else
    (void)token;
    return 0;
#endif
}

uint32_t zdev_msvc_generated_digest(uintptr_t token, const uint8_t *path, uintptr_t length, uint8_t output[64]) {
#ifdef _WIN32
    const MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY];
    if (!guard || !guard->generated || !windows_path(path, length, name)) return 0;
    const MsvcInputHandle *input = find_msvc_input(guard, name);
    if (!input || input->directory || !input->generated_scanned) return 0;
    memcpy(output, input->generated_digest, 64);
    return 1;
#else
    (void)token; (void)path; (void)length; (void)output;
    return 0;
#endif
}

#ifdef _WIN32
typedef struct {
    DWORD attributes;
    FILE_ID_INFO identity;
    uint8_t spelling[64];
} GeneratedCandidate;

static int generated_candidate(const wchar_t *path, GeneratedCandidate *candidate) {
    WIN32_FIND_DATAW found;
    HANDLE entry = FindFirstFileW(path, &found);
    if (entry == INVALID_HANDLE_VALUE) {
        const DWORD error = GetLastError();
        return error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND;
    }
    FindClose(entry);
    const int directory = (found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
    if (found.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)) return 0;
    HANDLE handle = CreateFileW(path, directory ? FILE_TRAVERSE | FILE_READ_ATTRIBUTES : GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT | (directory ? FILE_FLAG_BACKUP_SEMANTICS : 0), NULL);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    FILE_BASIC_INFO info;
    wchar_t canonical[PATH_CAPACITY];
    const DWORD length = GetFinalPathNameByHandleW(handle, canonical, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    const int ok = length && length < PATH_CAPACITY &&
        GetFileInformationByHandleEx(handle, FileBasicInfo, &info, sizeof(info)) &&
        info.FileAttributes == found.dwFileAttributes && GetFileType(handle) == FILE_TYPE_DISK &&
        GetFileInformationByHandleEx(handle, FileIdInfo, &candidate->identity, sizeof(candidate->identity)) &&
        (!directory || msvc_input_case_insensitive(handle));
    CloseHandle(handle);
    if (!ok) return 0;
    candidate->attributes = info.FileAttributes;
    zdev_sha256_bytes((uint8_t *)canonical, length * sizeof(*canonical), candidate->spelling);
    return 1;
}

static int generated_compare_candidate(const void *left, const void *right) {
    return strcmp(left, right);
}

static int generated_compare_digest(const void *left, const void *right) {
    return memcmp(left, right, 64);
}

static int generated_search_root(const GeneratedTokenSet *tokens, const wchar_t *root,
                                 int missing, const wchar_t *stage, uint8_t output[64]) {
    const int staged = CompareStringOrdinal(root, -1, stage, -1, TRUE) == CSTR_EQUAL;
    uint8_t fields[GENERATED_CANDIDATE_LIMIT + 2][64];
    wchar_t path[PATH_CAPACITY];
    // The private C directory has a fresh name each time. Its relevant search
    // entries must all be absent. Other roots keep their full spelling.
    const wchar_t *name = staged ? L"" : root;
    zdev_sha256_bytes((uint8_t *)name, wcslen(name) * sizeof(*name), fields[0]);
    const uint8_t kind = (uint8_t)missing;
    zdev_sha256_bytes((uint8_t *)&kind, sizeof(kind), fields[1]);
    for (size_t i = 0; i < tokens->candidate_count; ++i) {
        GeneratedCandidate candidate;
        memset(&candidate, 0, sizeof(candidate));
        if (!missing && (swprintf(path, PATH_CAPACITY, L"%ls\\%hs", root, tokens->candidates[i]) < 0 ||
            !generated_candidate(path, &candidate) || (staged && candidate.attributes))) return 0;
        zdev_sha256_bytes((uint8_t *)&candidate, sizeof(candidate), fields[i + 2]);
    }
    zdev_sha256_bytes(&fields[0][0], (tokens->candidate_count + 2) * 64, output);
    return 1;
}
#endif

uint32_t zdev_msvc_generated_search_digest(uintptr_t token, const uint8_t *stage, uintptr_t length, uint8_t output[64]) {
#ifdef _WIN32
    enum { ROOT_LIMIT = 1024 };
    const MsvcInputGuard *guard = (MsvcInputGuard *)token;
    wchar_t name[PATH_CAPACITY];
    if (!guard || !guard->generated || guard->generated->invalid || !windows_path(stage, length, name)) return 0;
    GeneratedTokenSet tokens = *guard->generated;
    // Directory prefixes must be inspected before any descendant. A missing
    // or substituted directory cannot hide a reparse entry from the proof.
    qsort(tokens.candidates, tokens.candidate_count, sizeof(tokens.candidates[0]), generated_compare_candidate);
    uint8_t roots[ROOT_LIMIT][64];
    size_t count = 1;
    zdev_sha256_bytes((uint8_t *)tokens.candidates,
        tokens.candidate_count * sizeof(tokens.candidates[0]), roots[0]);
    for (const MsvcDirectoryWatch *watch = guard->watches; watch; watch = watch->next) {
        if (count == ROOT_LIMIT || !generated_search_root(&tokens, watch->path, watch->missing != NULL, name, roots[count])) return 0;
        ++count;
    }
    for (const MsvcInputHandle *input = guard->handles; input; input = input->next) {
        if (input->directory && input->generated_scanned) {
            if (count == ROOT_LIMIT) return 0;
            const size_t watched = generated_watch_root_index(guard, input->path);
            // Keep the record format and multiplicity when both handles name the same search root.
            if (watched) memcpy(roots[count], roots[watched], sizeof(roots[count]));
            else if (!generated_search_root(&tokens, input->path, 0, name, roots[count])) return 0;
            ++count;
        }
    }
    qsort(roots + 1, count - 1, sizeof(roots[0]), generated_compare_digest);
    zdev_sha256_bytes(&roots[0][0], count * sizeof(roots[0]), output);
    return 1;
#else
    (void)token; (void)stage; (void)length; (void)output;
    return 0;
#endif
}

void zdev_msvc_input_guard_close(uintptr_t token) {
#ifdef _WIN32
    MsvcInputGuard *guard = (MsvcInputGuard *)token;
    if (!guard) return;
    while (guard->watches) {
        MsvcDirectoryWatch *watch = guard->watches;
        guard->watches = watch->next;
        close_msvc_directory_watch(watch);
    }
    while (guard->handles) {
        MsvcInputHandle *entry = guard->handles;
        guard->handles = entry->next;
        CloseHandle(entry->handle);
        free(entry);
    }
    free(guard->generated);
    free(guard->generated_buckets);
    free(guard);
#else
    (void)token;
#endif
}

uintptr_t zdev_msvc_link_guard_open(const uint8_t *roots, uintptr_t length) {
#ifdef _WIN32
    return (uintptr_t)open_msvc_link_guard(roots, length);
#else
    (void)roots;
    (void)length;
    return 0;
#endif
}

void zdev_msvc_link_guard_close(uintptr_t guard) {
#ifdef _WIN32
    close_msvc_link_guard((MsvcLinkGuard *)guard);
#else
    (void)guard;
#endif
}

uint32_t zdev_msvc_link_guard_covers(uintptr_t token, const uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    const MsvcLinkGuard *guard = (const MsvcLinkGuard *)token;
    wchar_t name[PATH_CAPACITY];
    if (!guard || !msvc_link_absolute_path(path, length) || !windows_path(path, length, name)) return 0;
    for (size_t i = 0; i < guard->library_count; ++i) {
        const MsvcLinkLibrary *known = &guard->libraries[i];
        if (!same_msvc_link_path(name, known->path)) continue;
        HANDLE observed = open_published_entry(name, 0);
        if (observed == INVALID_HANDLE_VALUE) return 0;
        FILE_ID_INFO identity;
        int matches = GetFileInformationByHandleEx(observed, FileIdInfo, &identity, sizeof(identity)) &&
            same_msvc_link_identity(&identity, &known->identity);
        CloseHandle(observed);
        return matches;
    }
#else
    (void)token;
    (void)path;
    (void)length;
#endif
    return 0;
}

uint32_t zdev_msvc_link_same_file(const uint8_t *candidate, uintptr_t candidate_length,
                                 const uint8_t *recorded, uintptr_t recorded_length) {
#ifdef _WIN32
    HANDLE left = open_published_path(candidate, candidate_length);
    if (left == INVALID_HANDLE_VALUE) return 0;
    HANDLE right = open_published_path(recorded, recorded_length);
    FILE_ID_INFO left_id, right_id;
    int matches = right != INVALID_HANDLE_VALUE &&
        GetFileInformationByHandleEx(left, FileIdInfo, &left_id, sizeof(left_id)) &&
        GetFileInformationByHandleEx(right, FileIdInfo, &right_id, sizeof(right_id)) &&
        same_msvc_link_identity(&left_id, &right_id);
    if (right != INVALID_HANDLE_VALUE) CloseHandle(right);
    CloseHandle(left);
    return matches;
#else
    (void)candidate;
    (void)candidate_length;
    (void)recorded;
    (void)recorded_length;
    return 0;
#endif
}

uint32_t zdev_published_source_open(uint8_t *path, uintptr_t length, uint8_t *output, uint8_t *out_size) {
    uint64_t size;
#ifdef _WIN32
    HANDLE file = open_published_path(path, length);
    if (file == INVALID_HANDLE_VALUE) return 0;
    LARGE_INTEGER extent;
    if (!GetFileSizeEx(file, &extent) || extent.QuadPart < 0) {
        CloseHandle(file);
        return 0;
    }
    size = (uint64_t)extent.QuadPart;
    int fd = _open_osfhandle((intptr_t)file, _O_RDONLY | _O_BINARY);
    if (fd < 0) {
        CloseHandle(file);
        return 0;
    }
    FILE *stream = _fdopen(fd, "rb");
    if (!stream) _close(fd);
#else
    int fd = open_published_path(path, length);
    if (fd < 0) return 0;
    struct stat info;
    if (fstat(fd, &info) || !S_ISREG(info.st_mode) || info.st_size < 0) {
        close(fd);
        return 0;
    }
    size = (uint64_t)info.st_size;
    FILE *stream = fdopen(fd, "rb");
    if (!stream) close(fd);
#endif
    if (!stream) return 0;
    uint8_t *opened = (uint8_t *)stream;
    memcpy(output, &opened, sizeof(opened));
    memcpy(out_size, &size, sizeof(size));
    return 1;
}

uint32_t zdev_published_source_read(uint8_t *handle, uint8_t *bytes, uintptr_t capacity, uint8_t *out_count) {
    FILE *stream = (FILE *)handle;
    uintptr_t count = fread(bytes, 1, capacity, stream);
    if (ferror(stream)) return 0;
    memcpy(out_count, &count, sizeof(count));
    return 1;
}

void zdev_published_source_close(uint8_t *handle) {
    fclose((FILE *)handle);
}

uintptr_t zdev_canonical_directory(uint8_t *path, uintptr_t length,
                                   uint8_t *output, uintptr_t capacity) {
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) {
        return 0;
    }
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE directory = CreateFileW(name, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                   NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (directory == INVALID_HANDLE_VALUE) return 0;
    BY_HANDLE_FILE_INFORMATION info;
    DWORD count = 0;
    if (GetFileInformationByHandle(directory, &info) && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) {
        count = GetFinalPathNameByHandleW(directory, name, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    }
    CloseHandle(directory);
    if (!count || count >= PATH_CAPACITY || capacity > INT32_MAX) return 0;
    DWORD start = 0;
    if (count >= 8 && wcsncmp(name, L"\\\\?\\UNC\\", 8) == 0) {
        start = 6;
        name[start] = L'\\';
    } else if (count >= 7 && wcsncmp(name, L"\\\\?\\", 4) == 0 && name[5] == L':') {
        start = 4;
    }
    for (DWORD i = start; i < count; ++i) {
        if (name[i] == L'\\') name[i] = L'/';
    }
    return (uintptr_t)WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, name + start, (int)(count - start),
                                         (char *)output, (int)capacity, NULL, NULL);
#else
    char name[PATH_CAPACITY];
    memcpy(name, path, length);
    name[length] = '\0';
    char *canonical = realpath(name, NULL);
    if (!canonical) return 0;
    struct stat metadata;
    size_t count = strlen(canonical);
    if (count > capacity || stat(canonical, &metadata) || !S_ISDIR(metadata.st_mode)) {
        count = 0;
    } else {
        memcpy(output, canonical, count);
    }
    free(canonical);
    return count;
#endif
}

uint32_t zdev_source_identity(uint8_t *path, uintptr_t length, uint8_t *output) {
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) {
        return 0;
    }
    uint64_t identity[2];
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE handle = CreateFileW(name, FILE_READ_ATTRIBUTES,
                                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    BY_HANDLE_FILE_INFORMATION info;
    BOOL available = GetFileInformationByHandle(handle, &info);
    CloseHandle(handle);
    if (!available || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) return 0;
    identity[0] = info.dwVolumeSerialNumber;
    identity[1] = ((uint64_t)info.nFileIndexHigh << 32) | info.nFileIndexLow;
#else
    char name[PATH_CAPACITY];
    memcpy(name, path, length);
    name[length] = '\0';
    struct stat metadata;
    if (stat(name, &metadata) || !S_ISREG(metadata.st_mode)) return 0;
    identity[0] = (uint64_t)metadata.st_dev;
    identity[1] = (uint64_t)metadata.st_ino;
#endif
    memcpy(output, identity, sizeof(identity));
    return 1;
}

#ifndef _WIN32
static int format_path(const uint8_t *path, uintptr_t length, char output[PATH_CAPACITY]) {
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) return 0;
    memcpy(output, path, length);
    output[length] = '\0';
    return 1;
}
#endif

uint32_t zdev_formatter_make_private_directory(uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    return windows_path(path, length, name) && CreateDirectoryW(name, NULL);
#else
    char name[PATH_CAPACITY];
    return format_path(path, length, name) && mkdir(name, S_IRWXU) == 0;
#endif
}

#ifdef _WIN32
static HANDLE formatter_open_writable(const wchar_t *name, DWORD links) {
    HANDLE handle = CreateFileW(name, GENERIC_WRITE | DELETE,
                                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                NULL, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (handle == INVALID_HANDLE_VALUE) return handle;
    BY_HANDLE_FILE_INFORMATION info;
    if (GetFileInformationByHandle(handle, &info) && info.nNumberOfLinks == links
        && !(info.dwFileAttributes & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_REPARSE_POINT
                                      | FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE))) return handle;
    CloseHandle(handle);
    return INVALID_HANDLE_VALUE;
}
#else
static int formatter_is_writable(const char *name, struct stat *info, nlink_t links) {
    return lstat(name, info) == 0 && S_ISREG(info->st_mode) && info->st_nlink == links
        && (info->st_mode & (S_IWUSR | S_IWGRP | S_IWOTH)) && access(name, W_OK) == 0;
}
#endif

uint32_t zdev_formatter_can_edit(uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE handle = formatter_open_writable(name, 1);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    CloseHandle(handle);
    return 1;
#else
    char name[PATH_CAPACITY];
    struct stat info;
    return format_path(path, length, name) && formatter_is_writable(name, &info, 1);
#endif
}

// Retain the actual directory entry's inode/file ID for rollback. Refuse an
// already-linked or unwritable source before staging any replacement.
uint32_t zdev_formatter_save_original(uint8_t *path, uintptr_t length,
                                      uint8_t *backup, uintptr_t backup_length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY], saved[PATH_CAPACITY];
    if (!windows_path(path, length, name) || !windows_path(backup, backup_length, saved)) return 0;
    HANDLE handle = formatter_open_writable(name, 1);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    BOOL valid = CreateHardLinkW(saved, name, NULL);
    CloseHandle(handle);
    return valid != 0;
#else
    char name[PATH_CAPACITY], saved[PATH_CAPACITY];
    struct stat info;
    return format_path(path, length, name) && format_path(backup, backup_length, saved)
        && formatter_is_writable(name, &info, 1) && link(name, saved) == 0;
#endif
}

// On Windows copy the source streams and attributes, then Zeo overwrites the
// unnamed stream. On POSIX the staged file receives the original mode below.
uint32_t zdev_formatter_prepare_candidate(uint8_t *backup, uintptr_t backup_length,
                                          uint8_t *staged, uintptr_t staged_length) {
#ifdef _WIN32
    wchar_t saved[PATH_CAPACITY], target[PATH_CAPACITY];
    return windows_path(backup, backup_length, saved) && windows_path(staged, staged_length, target)
        && CopyFileW(saved, target, TRUE);
#else
    (void)backup;
    (void)backup_length;
    (void)staged;
    (void)staged_length;
    return 1;
#endif
}

uint32_t zdev_formatter_copy_mode(uint8_t *backup, uintptr_t backup_length,
                                 uint8_t *staged, uintptr_t staged_length) {
#ifdef _WIN32
    (void)backup;
    (void)backup_length;
    (void)staged;
    (void)staged_length;
    return 1;
#else
    char saved[PATH_CAPACITY], target[PATH_CAPACITY];
    if (!format_path(backup, backup_length, saved) || !format_path(staged, staged_length, target)) return 0;
    struct stat info;
    return lstat(saved, &info) == 0 && chmod(target, info.st_mode & (S_IRWXU | S_IRWXG | S_IRWXO)) == 0;
#endif
}

uint32_t zdev_formatter_same_original(uint8_t *path, uintptr_t length,
                                     uint8_t *backup, uintptr_t backup_length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE handle = formatter_open_writable(name, 2);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    BY_HANDLE_FILE_INFORMATION info;
    uint64_t saved[2];
    BOOL same = GetFileInformationByHandle(handle, &info)
        && zdev_source_identity(backup, backup_length, (uint8_t *)saved)
        && info.dwVolumeSerialNumber == saved[0]
        && (((uint64_t)info.nFileIndexHigh << 32) | info.nFileIndexLow) == saved[1];
    CloseHandle(handle);
    return same != 0;
#else
    char name[PATH_CAPACITY], saved[PATH_CAPACITY];
    if (!format_path(path, length, name) || !format_path(backup, backup_length, saved)) return 0;
    struct stat info, prior;
    return formatter_is_writable(name, &info, 2) && lstat(saved, &prior) == 0
        && info.st_dev == prior.st_dev && info.st_ino == prior.st_ino;
#endif
}

#ifndef _WIN32
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <strings.h>
#include <sys/wait.h>
#include <time.h>
extern char **environ;
#endif

uint32_t zdev_native_stage_link(uint8_t *image, uintptr_t image_len,
                                uint8_t *publication, uintptr_t publication_len) {
#ifdef _WIN32
    wchar_t from[PATH_CAPACITY], to[PATH_CAPACITY];
    return windows_path(image, image_len, from) &&
        windows_path(publication, publication_len, to) && CreateHardLinkW(to, from, NULL);
#else
    char from[PATH_CAPACITY], to[PATH_CAPACITY];
    return format_path(image, image_len, from) &&
        format_path(publication, publication_len, to) && link(from, to) == 0;
#endif
}

#ifdef _WIN32
// Resolve existing ancestors so junctions and short path aliases cannot hide overlap.
static void resolve_windows_ancestor(wchar_t name[PATH_CAPACITY]) {
    size_t end = wcslen(name);
    while (end > 4) {
        wchar_t suffix = name[end];
        name[end] = L'\0';
        HANDLE handle = CreateFileW(name, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
        name[end] = suffix;
        if (handle != INVALID_HANDLE_VALUE) {
            wchar_t resolved[PATH_CAPACITY];
            DWORD count = GetFinalPathNameByHandleW(handle, resolved, PATH_CAPACITY, FILE_NAME_NORMALIZED);
            CloseHandle(handle);
            if (count && count < PATH_CAPACITY && count + wcslen(name + end) < PATH_CAPACITY) {
                wcscpy(resolved + count, name + end);
                wcscpy(name, resolved);
            }
            return;
        }
        do {
            --end;
        } while (end > 4 && name[end] != L'\\');
    }
}

uint32_t zdev_output_contains_cache(uint8_t *output, uintptr_t output_len,
                                   uint8_t *cache, uintptr_t cache_len) {
    wchar_t output_name[PATH_CAPACITY], cache_name[PATH_CAPACITY];
    if (!windows_path(output, output_len, output_name) ||
        !windows_path(cache, cache_len, cache_name)) return 1;
    resolve_windows_ancestor(output_name);
    resolve_windows_ancestor(cache_name);
    size_t length = wcslen(output_name);
    return wcslen(cache_name) >= length &&
        (cache_name[length] == L'\0' || cache_name[length] == L'\\') &&
        CompareStringOrdinal(output_name, (int)length, cache_name, (int)length, TRUE) == CSTR_EQUAL;
}
#endif

uint32_t zdev_publish_directory(uint8_t *stage, uintptr_t stage_len,
                                uint8_t *output, uintptr_t output_len) {
#ifdef _WIN32
    wchar_t from[PATH_CAPACITY], to[PATH_CAPACITY];
    return windows_path(stage, stage_len, from) &&
        windows_path(output, output_len, to) && MoveFileExW(from, to, 0);
#else
    char from[PATH_CAPACITY], to[PATH_CAPACITY];
    if (!format_path(stage, stage_len, from) || !format_path(output, output_len, to)) return 0;
#if defined(__APPLE__)
    return renamex_np(from, to, RENAME_EXCL) == 0;
#else
    return renameat2(AT_FDCWD, from, AT_FDCWD, to, RENAME_NOREPLACE) == 0;
#endif
#endif
}

// Handles are opaque to the driver. The OS releases the lock on process exit.
uintptr_t zdev_proof_lock(uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE handle = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    BY_HANDLE_FILE_INFORMATION info;
    if (!GetFileInformationByHandle(handle, &info) ||
        (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY))) {
        CloseHandle(handle);
        return 0;
    }
    return (uintptr_t)handle;
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    int fd = open(name, O_WRONLY | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0600);
    if (fd < 0) return 0;
    struct stat info;
    if (fstat(fd, &info) || !S_ISREG(info.st_mode) || flock(fd, LOCK_EX | LOCK_NB)) {
        close(fd);
        return 0;
    }
    return (uintptr_t)fd + 1;
#endif
}

void zdev_proof_unlock(uintptr_t lock) {
#ifdef _WIN32
    CloseHandle((HANDLE)lock);
#else
    close((int)(lock - 1));
#endif
}

uintptr_t zdev_proof_realpath(uint8_t *path, uintptr_t length, uint8_t *output, uintptr_t capacity) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY], resolved[PATH_CAPACITY];
    if (!windows_path(path, length, name) || capacity > INT32_MAX) return 0;
    HANDLE file = CreateFileW(name, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    DWORD count = GetFinalPathNameByHandleW(file, resolved, PATH_CAPACITY, FILE_NAME_NORMALIZED);
    CloseHandle(file);
    if (count < 4 || count >= PATH_CAPACITY) return 0;
    const wchar_t *start = resolved + 4;
    if (wcsncmp(resolved, L"\\\\?\\UNC\\", 8) == 0) {
        resolved[6] = L'\\';
        start = resolved + 6;
    }
    for (wchar_t *p = resolved; *p; ++p) if (*p == L'\\') *p = L'/';
    return (uintptr_t)WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, start,
        (int)wcslen(start), (char *)output, (int)capacity, NULL, NULL);
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    char *resolved = realpath(name, NULL);
    if (!resolved) return 0;
    size_t count = strlen(resolved);
    if (count <= capacity) memcpy(output, resolved, count);
    else count = 0;
    free(resolved);
    return count;
#endif
}

static int proof_args(char *packed, size_t size, char *args[], size_t limit) {
    size_t position = 0, argc = 0;
    while (position < size) {
        char *end = memchr(packed + position, 0, size - position);
        if (!end || argc + 1 == limit) return 0;
        args[argc++] = packed + position;
        position = (size_t)(end - packed) + 1;
    }
    args[argc] = NULL;
    return argc >= 4;
}

#ifdef _WIN32
static int proof_quote(wchar_t *line, size_t *used, const char *arg) {
    wchar_t text[PATH_CAPACITY];
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, arg, -1, text, PATH_CAPACITY)) return 0;
    if (*used >= 32760) return 0;
    if (*used) line[(*used)++] = L' ';
    line[(*used)++] = L'"';
    size_t slashes = 0;
    for (wchar_t *p = text; ; ++p) {
        if (*p == L'\\') {
            ++slashes;
            continue;
        }
        size_t repeat = (!*p || *p == L'"') ? slashes * 2 + (*p == L'"') : slashes;
        if (*used + repeat + 2 >= 32767) return 0;
        while (repeat--) line[(*used)++] = L'\\';
        if (!*p) break;
        line[(*used)++] = *p;
        slashes = 0;
    }
    line[(*used)++] = L'"';
    line[*used] = 0;
    return 1;
}

static wchar_t *proof_environment(const wchar_t *stage) {
    wchar_t sysroot[PATH_CAPACITY];
    DWORD sysroot_len = GetEnvironmentVariableW(L"SystemRoot", sysroot, PATH_CAPACITY);
    size_t stage_len = wcslen(stage);
    size_t total = 7 + 12 + (7 + stage_len + 1) + (4 + stage_len + 1) + (5 + stage_len + 1)
        + (sysroot_len > 0 && sysroot_len < PATH_CAPACITY ? (11 + sysroot_len + 1) : 0) + 1;
    wchar_t *result = calloc(total, sizeof(*result));
    if (!result) return NULL;
    wchar_t *out = result;
    const wchar_t *fixed[] = { L"PATH=.", L"LEAN_PATH=." };
    for (int i = 0; i < 2; ++i) {
        size_t len = wcslen(fixed[i]) + 1;
        memcpy(out, fixed[i], len * sizeof(*out));
        out += len;
    }
    const wchar_t *prefixes[] = { L"TMPDIR=", L"TMP=", L"TEMP=" };
    for (int i = 0; i < 3; ++i) {
        size_t plen = wcslen(prefixes[i]);
        memcpy(out, prefixes[i], plen * sizeof(*out));
        memcpy(out + plen, stage, (stage_len + 1) * sizeof(*out));
        out += plen + stage_len + 1;
    }
    if (sysroot_len > 0 && sysroot_len < PATH_CAPACITY) {
        memcpy(out, L"SystemRoot=", 11 * sizeof(*out));
        memcpy(out + 11, sysroot, (sysroot_len + 1) * sizeof(*out));
        out += 11 + sysroot_len + 1;
    }
    *out = L'\0';
    return result;
}
#endif

// The first fields are executable, working directory, stdout and stderr.
// Run the executable directly, with an isolated Lean import path when requested.
typedef struct { int64_t code; int32_t kind; } NativeProcessOutcome;
enum { PROCESS_EXITED, PROCESS_SIGNALLED, PROCESS_TIMEOUT, PROCESS_FAILED };

typedef struct {
    uint8_t *bytes;
    uintptr_t limit, size, next;
    int32_t truncated;
#ifdef _WIN32
    HANDLE input;
#else
    int input;
#endif
} ProcessTail;

static void tail_append(ProcessTail *tail, const uint8_t *bytes, uintptr_t count) {
    if (count >= tail->limit) {
        tail->truncated |= count > tail->limit || tail->size != 0;
        memcpy(tail->bytes, bytes + count - tail->limit, tail->limit);
        tail->next = 0;
        tail->size = tail->limit;
        return;
    }
    uintptr_t first = tail->limit - tail->next;
    if (first > count) first = count;
    memcpy(tail->bytes + tail->next, bytes, first);
    memcpy(tail->bytes, bytes + first, count - first);
    tail->next = (tail->next + count) % tail->limit;
    if (count > tail->limit - tail->size) {
        tail->size = tail->limit;
        tail->truncated = 1;
    } else {
        tail->size += count;
    }
}

static void tail_reverse(uint8_t *bytes, uintptr_t first, uintptr_t end) {
    while (first < end && first < --end) {
        const uint8_t byte = bytes[first];
        bytes[first++] = bytes[end];
        bytes[end] = byte;
    }
}

static void tail_order(ProcessTail *tail) {
    if (tail->size != tail->limit || tail->next == 0) return;
    tail_reverse(tail->bytes, 0, tail->next);
    tail_reverse(tail->bytes, tail->next, tail->limit);
    tail_reverse(tail->bytes, 0, tail->limit);
}

#ifdef _WIN32
static HANDLE redirect_output(const char *path, SECURITY_ATTRIBUTES *inherit, ProcessTail *tail) {
    if (!tail) {
        wchar_t target[PATH_CAPACITY];
        if (!windows_path((uint8_t *)path, strlen(path), target)) return INVALID_HANDLE_VALUE;
        return CreateFileW(target, GENERIC_WRITE, 0, inherit, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    }
    HANDLE read, write;
    if (!CreatePipe(&read, &write, inherit, 0)) return INVALID_HANDLE_VALUE;
    if (!SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0)) {
        CloseHandle(read);
        CloseHandle(write);
        return INVALID_HANDLE_VALUE;
    }
    tail->input = read;
    return write;
}

static void close_tail(ProcessTail *tail) {
    if (tail->input == INVALID_HANDLE_VALUE) return;
    CloseHandle(tail->input);
    tail->input = INVALID_HANDLE_VALUE;
}

static BOOL drain_tail(ProcessTail *tail, BOOL after_exit, DWORD *total) {
    *total = 0;
    if (tail->input == INVALID_HANDLE_VALUE) return TRUE;
    DWORD queued;
    if (!PeekNamedPipe(tail->input, NULL, 0, NULL, &queued, NULL)) {
        const DWORD error = GetLastError();
        close_tail(tail);
        return error == ERROR_BROKEN_PIPE || error == ERROR_NO_DATA;
    }
    uint8_t data[8192];
    if (!after_exit && queued > sizeof(data)) queued = sizeof(data);
    while (queued != 0) {
        DWORD count;
        const DWORD size = queued > sizeof(data) ? sizeof(data) : queued;
        if (!ReadFile(tail->input, data, size, &count, NULL) || count == 0) {
            close_tail(tail);
            return FALSE;
        }
        tail_append(tail, data, count);
        *total += count;
        queued -= count;
    }
    return TRUE;
}

static DWORD wait_captured(HANDLE child, ProcessTail *capture) {
    DWORD waited, delay = 0;
    while ((waited = WaitForSingleObject(child, delay)) == WAIT_TIMEOUT) {
        delay = 5;
        for (int i = 0; i < 2; ++i) {
            DWORD count;
            if (!drain_tail(&capture[i], FALSE, &count)) return WAIT_FAILED;
            if (count) delay = 0;
        }
    }
    if (waited == WAIT_OBJECT_0) {
        for (int i = 0; i < 2; ++i) {
            DWORD count;
            if (!drain_tail(&capture[i], TRUE, &count)) return WAIT_FAILED;
        }
    }
    return waited;
}

#else

static int redirect_output(const char *path, ProcessTail *tail) {
    if (!tail) return open(path, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC | O_NOFOLLOW, 0600);
    int descriptors[2];
    if (pipe(descriptors) != 0) return -1;
    if (fcntl(descriptors[0], F_SETFD, FD_CLOEXEC) == -1 ||
        fcntl(descriptors[1], F_SETFD, FD_CLOEXEC) == -1 ||
        fcntl(descriptors[0], F_SETFL, O_NONBLOCK) == -1) {
        close(descriptors[0]);
        close(descriptors[1]);
        return -1;
    }
    tail->input = descriptors[0];
    return descriptors[1];
}

static void close_tail(ProcessTail *tail) {
    if (tail->input < 0) return;
    close(tail->input);
    tail->input = -1;
}

static ssize_t drain_tail(ProcessTail *tail, size_t limit) {
    if (tail->input < 0) return 0;
    uint8_t data[8192];
    const size_t size = limit > sizeof(data) ? sizeof(data) : limit;
    ssize_t count;
    do {
        count = read(tail->input, data, size);
    } while (count < 0 && errno == EINTR);
    if (count > 0) {
        tail_append(tail, data, (uintptr_t)count);
        return count;
    }
    if (count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) return 0;
    close_tail(tail);
    return count;
}

static int drain_exited(ProcessTail *tails) {
    // A descendant can keep a pipe open. Drain only what was queued on exit.
    for (int i = 0; i < 2; ++i) {
        if (tails[i].input < 0) continue;
        int queued;
        int checked;
        do {
            checked = ioctl(tails[i].input, FIONREAD, &queued);
        } while (checked < 0 && errno == EINTR);
        if (checked < 0) return 0;
        while (queued > 0) {
            const ssize_t count = drain_tail(&tails[i], (size_t)queued);
            if (count < 0) return 0;
            if (count == 0) break;
            queued -= (int)count;
        }
    }
    return 1;
}

static NativeProcessOutcome child_outcome(int status) {
    if (WIFEXITED(status)) return (NativeProcessOutcome){WEXITSTATUS(status), PROCESS_EXITED};
    if (WIFSIGNALED(status)) return (NativeProcessOutcome){WTERMSIG(status), PROCESS_SIGNALLED};
    return (NativeProcessOutcome){0, PROCESS_FAILED};
}

static void stop_child(pid_t child) {
    kill(child, SIGKILL);
    int status;
    while (waitpid(child, &status, 0) < 0 && errno == EINTR) {}
}

static NativeProcessOutcome wait_captured(pid_t child, ProcessTail *capture) {
    for (;;) {
        int status;
        const pid_t done = waitpid(child, &status, WNOHANG);
        if (done == child) {
            if (drain_exited(capture)) return child_outcome(status);
            return (NativeProcessOutcome){0, PROCESS_FAILED};
        }
        if (done < 0 && errno != EINTR) return (NativeProcessOutcome){0, PROCESS_FAILED};
        const ssize_t out = drain_tail(&capture[0], SIZE_MAX);
        const ssize_t err = drain_tail(&capture[1], SIZE_MAX);
        if (out < 0 || err < 0) break;
        if (out == 0 && err == 0) {
            struct pollfd streams[] = {{capture[0].input, POLLIN, 0}, {capture[1].input, POLLIN, 0}};
            if (poll(streams, 2, 5) < 0 && errno != EINTR) break;
        }
    }
    close_tail(&capture[0]);
    close_tail(&capture[1]);
    stop_child(child);
    return (NativeProcessOutcome){0, PROCESS_FAILED};
}

static NativeProcessOutcome wait_redirected(pid_t child, uint32_t timeout_ms) {
    struct timespec started, now, delay = {0, 5000000};
    clock_gettime(CLOCK_MONOTONIC, &started);
    int status;
    for (;;) {
        pid_t done = waitpid(child, &status, timeout_ms == UINT32_MAX ? 0 : WNOHANG);
        if (done == child) return child_outcome(status);
        if (done < 0 && errno != EINTR) return (NativeProcessOutcome){0, PROCESS_FAILED};
        if (timeout_ms == UINT32_MAX) continue;
        clock_gettime(CLOCK_MONOTONIC, &now);
        int64_t elapsed = (now.tv_sec - started.tv_sec) * INT64_C(1000)
            + (now.tv_nsec - started.tv_nsec) / 1000000;
        if (elapsed >= timeout_ms) break;
        nanosleep(&delay, NULL);
    }
    stop_child(child);
    return (NativeProcessOutcome){0, PROCESS_TIMEOUT};
}

#endif

static void close_capture(ProcessTail *capture) {
    if (capture) {
        close_tail(&capture[0]);
        close_tail(&capture[1]);
    }
}

#ifdef _WIN32
static int windows_process_path(uint8_t *path, uintptr_t length, wchar_t output[PATH_CAPACITY]) {
    wchar_t name[PATH_CAPACITY], absolute[PATH_CAPACITY];
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) return 0;
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)path,
                                   (int)length, name, PATH_CAPACITY - 1);
    if (units <= 0) return 0;
    name[units] = L'\0';
    for (int i = 0; i < units; ++i) if (name[i] == L'/') name[i] = L'\\';
    if (wcsncmp(name, L"\\\\?\\", 4) == 0) {
        memcpy(output, name, (units + 1) * sizeof(*name));
        return 1;
    }
    DWORD count = GetFullPathNameW(name, PATH_CAPACITY, absolute, NULL);
    if (!count || count >= PATH_CAPACITY - 8) return 0;
    if (count < MAX_PATH) {
        memcpy(output, absolute, (count + 1) * sizeof(*absolute));
        return 1;
    }
    if (absolute[0] == L'\\' && absolute[1] == L'\\') {
        wcscpy(output, L"\\\\?\\UNC\\");
        wcscpy(output + 8, absolute + 2);
    } else {
        wcscpy(output, L"\\\\?\\");
        wcscpy(output + 4, absolute);
    }
    return 1;
}
#endif

static NativeProcessOutcome run_redirected(uint8_t *packed, uintptr_t size, uint32_t timeout_ms,
                                           uint32_t lean, ProcessTail *capture, uint64_t *cpu_ns) {
    if (cpu_ns) *cpu_ns = UINT64_MAX;
    char *args[48];
    const NativeProcessOutcome failed = {0, PROCESS_FAILED};
    if (!proof_args((char *)packed, size, args, 48)) return failed;
    NativeProcessOutcome result = failed;
#ifdef _WIN32
    wchar_t exe[PATH_CAPACITY], cwd[PATH_CAPACITY];
    if (!windows_process_path((uint8_t *)args[0], strlen(args[0]), exe) ||
        !windows_process_path((uint8_t *)args[1], strlen(args[1]), cwd)) return failed;
    wchar_t command[32768];
    size_t used = 0;
    if (!proof_quote(command, &used, args[0])) return failed;
    for (size_t i = 4; args[i]; ++i) if (!proof_quote(command, &used, args[i])) return failed;
    SECURITY_ATTRIBUTES inherit = {sizeof(inherit), NULL, TRUE};
    HANDLE stdout_pipe = redirect_output(args[2], &inherit, capture ? &capture[0] : NULL);
    HANDLE stderr_pipe = redirect_output(args[3], &inherit, capture ? &capture[1] : NULL);
    HANDLE stdin_file = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &inherit, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    wchar_t *environment = lean ? proof_environment(cwd) : NULL;
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = stdin_file;
    startup.hStdOutput = stdout_pipe;
    startup.hStdError = stderr_pipe;
    PROCESS_INFORMATION child;
    BOOL started = stdout_pipe != INVALID_HANDLE_VALUE && stderr_pipe != INVALID_HANDLE_VALUE &&
        stdin_file != INVALID_HANDLE_VALUE && (!lean || environment) &&
        CreateProcessW(exe, command, NULL, NULL, TRUE, CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment, cwd, &startup, &child);
    free(environment);
    if (stdin_file != INVALID_HANDLE_VALUE) CloseHandle(stdin_file);
    if (stdout_pipe != INVALID_HANDLE_VALUE) CloseHandle(stdout_pipe);
    if (stderr_pipe != INVALID_HANDLE_VALUE) CloseHandle(stderr_pipe);
    if (!started) {
        close_capture(capture);
        return failed;
    }
    CloseHandle(child.hThread);
    const DWORD waited = capture ? wait_captured(child.hProcess, capture) :
        WaitForSingleObject(child.hProcess, timeout_ms);
    DWORD code;
    if (waited == WAIT_OBJECT_0) {
        if (GetExitCodeProcess(child.hProcess, &code)) result = (NativeProcessOutcome){(int32_t)code, PROCESS_EXITED};
    } else {
        close_capture(capture);
        TerminateProcess(child.hProcess, 1);
        WaitForSingleObject(child.hProcess, INFINITE);
        if (waited == WAIT_TIMEOUT) result = (NativeProcessOutcome){0, PROCESS_TIMEOUT};
    }
    if (cpu_ns) {
        FILETIME created, exited, kernel, user;
        if (GetProcessTimes(child.hProcess, &created, &exited, &kernel, &user)) {
            uint64_t k = ((uint64_t)kernel.dwHighDateTime << 32) | kernel.dwLowDateTime;
            uint64_t u = ((uint64_t)user.dwHighDateTime << 32) | user.dwLowDateTime;
            *cpu_ns = (k + u) * 100;
        }
    }
    CloseHandle(child.hProcess);
#else
    const char *exe = args[0], *cwd = args[1];
    int out = redirect_output(args[2], capture ? &capture[0] : NULL);
    int err = redirect_output(args[3], capture ? &capture[1] : NULL);
    int in = open("/dev/null", O_RDONLY | O_CLOEXEC);
    if (out < 0 || err < 0 || in < 0) {
        if (out >= 0) close(out);
        if (err >= 0) close(err);
        if (in >= 0) close(in);
        close_capture(capture);
        return failed;
    }
    char **environment = environ;
    char *lean_env[6];
    char *tmpdir = NULL, *tmp = NULL, *temp = NULL;
    if (lean) {
        size_t cwd_len = strlen(cwd);
        tmpdir = malloc(cwd_len + 8);
        tmp = malloc(cwd_len + 5);
        temp = malloc(cwd_len + 6);
        if (!tmpdir || !tmp || !temp) {
            free(tmpdir);
            free(tmp);
            free(temp);
            close(in); close(out); close(err);
            close_capture(capture);
            return failed;
        }
        memcpy(tmpdir, "TMPDIR=", 7);
        memcpy(tmpdir + 7, cwd, cwd_len + 1);
        memcpy(tmp, "TMP=", 4);
        memcpy(tmp + 4, cwd, cwd_len + 1);
        memcpy(temp, "TEMP=", 5);
        memcpy(temp + 5, cwd, cwd_len + 1);
        lean_env[0] = "PATH=.";
        lean_env[1] = "LEAN_PATH=.";
        lean_env[2] = tmpdir;
        lean_env[3] = tmp;
        lean_env[4] = temp;
        lean_env[5] = NULL;
        environment = lean_env;
    }
    args[3] = args[0];
    pid_t child = fork();
    if (child == 0) {
        if (dup2(in, STDIN_FILENO) < 0 || dup2(out, STDOUT_FILENO) < 0 ||
            dup2(err, STDERR_FILENO) < 0 || chdir(cwd)) _exit(127);
        execve(exe, args + 3, environment);
        _exit(127);
    }
    free(tmpdir);
    free(tmp);
    free(temp);
    close(in); close(out); close(err);
    if (child < 0) {
        close_capture(capture);
        return failed;
    }
    result = capture ? wait_captured(child, capture) : wait_redirected(child, timeout_ms);
#endif
    close_capture(capture);
    if (capture) {
        tail_order(&capture[0]);
        tail_order(&capture[1]);
    }
    return result;
}

int32_t zdev_proof_run(uint8_t *packed, uintptr_t size, uint32_t timeout_ms, uint32_t lean) {
    const NativeProcessOutcome outcome = run_redirected(packed, size, timeout_ms, lean, NULL, NULL);
    if (outcome.kind == PROCESS_EXITED) return (int32_t)outcome.code;
    return outcome.kind == PROCESS_TIMEOUT ? -2 : -1;
}

typedef struct {
#ifdef _WIN32
    HANDLE process, group, preprocessed, diagnostics;
    uintptr_t input_guard;
#else
    pid_t process;
    int owns_group;
    int life_write, lease_write, control, outcome;
#endif
    unsigned slot;
} NativeCompileJob;

void zdev_compile_hold_input(uint8_t *job, uintptr_t guard) {
#ifdef _WIN32
    ((NativeCompileJob *)job)->input_guard = guard;
#else
    (void)job;
    (void)guard;
#endif
}

enum { compile_slots = 32 };
static NativeCompileJob *compile_jobs[compile_slots];

#ifdef _WIN32
static wchar_t *compile_environment(void) {
    static const wchar_t marker[] = L"ZEO_NATIVE_COMPILE_CHILD=1";
    static const wchar_t key[] = L"ZEO_NATIVE_COMPILE_CHILD=";
    wchar_t *original = GetEnvironmentStringsW();
    if (!original) return NULL;
    const wchar_t *end = original;
    while (*end) end += wcslen(end) + 1;
    wchar_t *environment = malloc(((size_t)(end - original) + sizeof(marker) / sizeof(*marker) + 1) * sizeof(*environment));
    if (environment) {
        wchar_t *next = environment;
        int inserted = 0;
        for (const wchar_t *entry = original; *entry; entry += wcslen(entry) + 1) {
            size_t length = wcslen(entry) + 1;
            int order = _wcsnicmp(entry, key, sizeof(key) / sizeof(*key) - 1);
            if (order == 0) continue;
            if (order > 0 && !inserted) {
                memcpy(next, marker, sizeof(marker));
                next += sizeof(marker) / sizeof(*marker);
                inserted = 1;
            }
            memcpy(next, entry, length * sizeof(*entry));
            next += length;
        }
        if (!inserted) {
            memcpy(next, marker, sizeof(marker));
            next += sizeof(marker) / sizeof(*marker);
        }
        *next = L'\0';
    }
    FreeEnvironmentStringsW(original);
    return environment;
}

static BOOL start_compile_process(const wchar_t *application, wchar_t *command, const wchar_t *cwd,
                                  HANDLE in, HANDLE out, HANDLE err, PROCESS_INFORMATION *child) {
    if (in == INVALID_HANDLE_VALUE || out == INVALID_HANDLE_VALUE || err == INVALID_HANDLE_VALUE) return FALSE;
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    LPPROC_THREAD_ATTRIBUTE_LIST attributes = malloc(size);
    if (!attributes) return FALSE;
    BOOL started = FALSE;
    if (InitializeProcThreadAttributeList(attributes, 1, 0, &size)) {
        HANDLE inherited[] = {in, out, err};
        SIZE_T inherited_size = out == err ? 2 * sizeof(HANDLE) : sizeof(inherited);
        wchar_t *environment = compile_environment();
        if (environment && UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                                      inherited, inherited_size, NULL, NULL)) {
            STARTUPINFOEXW startup = {0};
            startup.StartupInfo.cb = sizeof(startup);
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = in;
            startup.StartupInfo.hStdOutput = out;
            startup.StartupInfo.hStdError = err;
            startup.lpAttributeList = attributes;
            started = CreateProcessW(application, command, NULL, NULL, TRUE,
                CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                environment, cwd, &startup.StartupInfo, child);
        }
        free(environment);
        DeleteProcThreadAttributeList(attributes);
    }
    free(attributes);
    return started;
}
#endif

#ifndef _WIN32
static volatile sig_atomic_t compile_targets[compile_slots], compile_interrupted;
static unsigned compile_live;
static struct sigaction compile_prior_int, compile_prior_term, compile_prior_child;
static int compile_changed_child;

static void interrupt_compiles(int signal_number) {
    int previous = errno;
    compile_interrupted = signal_number;
    for (unsigned i = 0; i < compile_slots; ++i) {
        sig_atomic_t target = compile_targets[i];
        if (target != 0) kill((pid_t)target, target < 0 ? SIGKILL : SIGTERM);
    }
    errno = previous;
}

static int block_compile_signals(sigset_t *previous) {
    sigset_t mask;
    sigemptyset(&mask);
    sigaddset(&mask, SIGINT);
    sigaddset(&mask, SIGTERM);
    return sigprocmask(SIG_BLOCK, &mask, previous) == 0;
}

static int acquire_compile_signals(void) {
    if (compile_interrupted) return -1;
    if (!compile_live) {
        struct sigaction action = {0};
        if (sigaction(SIGCHLD, NULL, &compile_prior_child) != 0) return -1;
        compile_changed_child = compile_prior_child.sa_handler != SIG_DFL ||
            (compile_prior_child.sa_flags & SA_NOCLDWAIT) != 0;
        if (compile_changed_child) {
            action.sa_handler = SIG_DFL;
            sigemptyset(&action.sa_mask);
            if (sigaction(SIGCHLD, &action, NULL) != 0) return -1;
        }
        action.sa_handler = interrupt_compiles;
        sigemptyset(&action.sa_mask);
        if (sigaction(SIGINT, &action, &compile_prior_int) != 0) {
            if (compile_changed_child) sigaction(SIGCHLD, &compile_prior_child, NULL);
            return -1;
        }
        if (sigaction(SIGTERM, &action, &compile_prior_term) != 0) {
            sigaction(SIGINT, &compile_prior_int, NULL);
            if (compile_changed_child) sigaction(SIGCHLD, &compile_prior_child, NULL);
            return -1;
        }
    }
    ++compile_live;
    return 0;
}

static void release_compile_signals(unsigned slot) {
    compile_targets[slot] = 0;
    if (--compile_live == 0) {
        sigaction(SIGINT, &compile_prior_int, NULL);
        sigaction(SIGTERM, &compile_prior_term, NULL);
        if (compile_changed_child) sigaction(SIGCHLD, &compile_prior_child, NULL);
    }
}

static int compile_redirect_fd(int fd) {
    if (fd < 0 || fd > STDERR_FILENO) return fd;
    // dup2 must clear close-on-exec even when the parent closed a standard stream.
    int moved = fcntl(fd, F_DUPFD_CLOEXEC, STDERR_FILENO + 1);
    close(fd);
    return moved;
}

#include "native_compile_scope.h"

static char **compile_environment(char *binding) {
    static char marker[] = "ZEO_NATIVE_COMPILE_CHILD=1";
    static const char key[] = "ZEO_NATIVE_COMPILE_CHILD=";
    static const char scope[] = "ZEO_NATIVE_COMPILE_SCOPE=";
    size_t count = 0;
    while (environ[count]) ++count;
    char **environment = malloc((count + 3) * sizeof(*environment));
    if (!environment) return NULL;
    size_t used = 0;
    for (size_t i = 0; i < count; ++i) {
        if (strncmp(environ[i], key, sizeof(key) - 1) != 0 &&
            strncmp(environ[i], scope, sizeof(scope) - 1) != 0) environment[used++] = environ[i];
    }
    environment[used++] = marker;
    environment[used++] = binding;
    environment[used] = NULL;
    return environment;
}

uint32_t zdev_native_tool_stderr(uint8_t *data, uintptr_t length) {
    sigset_t mask, prior, pending;
    sigemptyset(&mask);
    sigaddset(&mask, SIGPIPE);
    if (pthread_sigmask(SIG_BLOCK, &mask, &prior) != 0) return 0;
    int ok = sigpending(&pending) == 0;
    int already_pending = ok && sigismember(&pending, SIGPIPE);
    while (ok && length) {
        ssize_t written = write(STDERR_FILENO, data, length);
        if (written < 0 && errno == EINTR) continue;
        if (written <= 0) {
            ok = 0;
            if (written < 0 && errno == EPIPE && !already_pending &&
                sigpending(&pending) == 0 && sigismember(&pending, SIGPIPE)) {
                int signal_number;
                sigwait(&mask, &signal_number);
            }
            break;
        }
        data += written;
        length -= (uintptr_t)written;
    }
    pthread_sigmask(SIG_SETMASK, &prior, NULL);
    return (uint32_t)ok;
}
#endif

uint32_t zdev_compile_interrupted(void) {
#ifdef _WIN32
    return 0;
#else
    return compile_interrupted != 0;
#endif
}

// The caller owns a private transcript file and reads it after the job is reaped.
// Keeping both streams in a single file avoids pipe backpressure and preserves
// their ordering even when a later job finishes first.
uint8_t *zdev_compile_spawn(uint8_t *packed, uintptr_t size, uintptr_t count,
                            const uint8_t *capture_path, uintptr_t capture_length, uint32_t capture_diagnostics) {
    if (count < 3 || count > SIZE_MAX / sizeof(char *) - 1) return NULL;
    unsigned slot = 0;
    while (slot < compile_slots && compile_jobs[slot]) ++slot;
    if (slot == compile_slots) return NULL;
    char **args = malloc((count + 1) * sizeof(*args));
    if (!args) return NULL;
    NativeCompileJob *job = calloc(1, sizeof(*job));
    if (!job || !proof_args((char *)packed, size, args, count + 1)) goto failed;
#ifdef _WIN32
    wchar_t cwd[PATH_CAPACITY], transcript[PATH_CAPACITY], exe[PATH_CAPACITY], capture[PATH_CAPACITY];
    wchar_t command[32768];
    size_t used = 0;
    if (!windows_process_path((uint8_t *)args[1], strlen(args[1]), cwd) ||
        !windows_path((uint8_t *)args[2], strlen(args[2]), transcript) ||
        !proof_quote(command, &used, args[0]) ||
        (capture_length && !windows_path(capture_path, capture_length, capture))) goto failed;
    for (size_t i = 3; args[i]; ++i)
        if (!proof_quote(command, &used, args[i])) goto failed;
    const wchar_t *application = NULL;
    if (strpbrk(args[0], "/\\")) {
        if (!windows_process_path((uint8_t *)args[0], strlen(args[0]), exe)) goto failed;
        application = exe;
    }
    job->group = CreateJobObjectW(NULL, NULL);
    if (!job->group) goto failed;
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!SetInformationJobObject(job->group, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) {
        CloseHandle(job->group);
        goto failed;
    }
    SECURITY_ATTRIBUTES inherit = {sizeof(inherit), NULL, TRUE};
    HANDLE out = CreateFileW(transcript, capture_diagnostics ? GENERIC_READ | GENERIC_WRITE : GENERIC_WRITE,
                             capture_diagnostics ? 0 : FILE_SHARE_READ | FILE_SHARE_DELETE, &inherit,
                             CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    HANDLE in = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                            &inherit, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    HANDLE preprocessed = capture_length
        ? CreateFileW(capture, GENERIC_READ | GENERIC_WRITE, 0, &inherit, CREATE_NEW,
                      FILE_ATTRIBUTE_NORMAL, NULL)
        : out;
    PROCESS_INFORMATION child = {0};
    BOOL started = start_compile_process(application, command, cwd, in, preprocessed, out, &child);
    if (out != INVALID_HANDLE_VALUE && (!capture_diagnostics || !started)) CloseHandle(out);
    if (in != INVALID_HANDLE_VALUE) CloseHandle(in);
    if (!started) {
        if (capture_length && preprocessed != INVALID_HANDLE_VALUE) CloseHandle(preprocessed);
        CloseHandle(job->group);
        goto failed;
    }
    if (!AssignProcessToJobObject(job->group, child.hProcess) || ResumeThread(child.hThread) == (DWORD)-1) {
        TerminateProcess(child.hProcess, 1);
        WaitForSingleObject(child.hProcess, INFINITE);
        CloseHandle(child.hProcess);
        CloseHandle(child.hThread);
        if (capture_length) CloseHandle(preprocessed);
        if (capture_diagnostics) CloseHandle(out);
        CloseHandle(job->group);
        goto failed;
    }
    CloseHandle(child.hThread);
    job->process = child.hProcess;
    job->preprocessed = capture_length ? preprocessed : NULL;
    job->diagnostics = capture_diagnostics ? out : NULL;
#else
    (void)capture_path;
    (void)capture_diagnostics;
    if (capture_length) goto failed;
    const char *cwd = args[1];
    const CompileParent parent = compile_parent_scope();
    const int nested = parent.life >= 0;
    const char *marker = getenv("ZEO_NATIVE_COMPILE_CHILD");
    if (!nested && marker && strcmp(marker, "1") == 0) goto failed;
    CompileScope scope;
    if (!compile_scope_open(&scope, args[2])) goto failed;
    int control[2] = {-1, -1}, outcome[2] = {-1, -1};
    char binding[64];
    snprintf(binding, sizeof(binding), "ZEO_NATIVE_COMPILE_SCOPE=%d:%d", scope.life_read, scope.lease_read);
    char **environment = compile_environment(binding);
    if (!environment || (nested && (!compile_pipe(control) || !compile_pipe(outcome)))) {
        free(environment);
        compile_scope_close(&scope);
        compile_close(&control[0]); compile_close(&control[1]);
        compile_close(&outcome[0]); compile_close(&outcome[1]);
        goto failed;
    }
    int out = compile_redirect_fd(open(args[2], O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600));
    int in = compile_redirect_fd(open("/dev/null", O_RDONLY | O_CLOEXEC));
    args[2] = args[0];
    sigset_t prior;
    const int blocked = in >= 0 && out >= 0 && block_compile_signals(&prior);
    const int acquired = blocked && acquire_compile_signals() == 0;
    pid_t child = acquired ? fork() : -1;
    if (child == 0) {
        if (nested) {
            close(control[1]);
            close(outcome[0]);
            for (unsigned i = 0; i < compile_slots; ++i) {
                const NativeCompileJob *old = compile_jobs[i];
                if (!old) continue;
                if (old->life_write >= 0) close(old->life_write);
                if (old->lease_write >= 0) close(old->lease_write);
                if (old->control >= 0) close(old->control);
                if (old->outcome >= 0) close(old->outcome);
            }
            compile_guard(args, cwd, environment, in, out, scope, parent, control[0], outcome[1], &prior);
            _exit(127);
        }
        close(scope.life_write);
        close(scope.lease_write);
        compile_exec(args, cwd, environment, in, out, &scope, &prior);
    }
    if (in >= 0) close(in);
    if (out >= 0) close(out);
    free(environment);
    compile_close(&scope.life_read);
    compile_close(&scope.lease_read);
    compile_close(&control[0]);
    compile_close(&outcome[1]);
    if (child > 0) {
        setpgid(child, child);
        compile_targets[slot] = nested ? child : -child;
    } else if (acquired) {
        release_compile_signals(slot);
    }
    if (blocked) sigprocmask(SIG_SETMASK, &prior, NULL);
    if (child < 0) {
        compile_scope_close(&scope);
        compile_close(&control[1]);
        compile_close(&outcome[0]);
        goto failed;
    }
    if (nested) compile_scope_close(&scope);
    job->process = child;
    job->owns_group = !nested;
    job->life_write = scope.life_write;
    job->lease_write = scope.lease_write;
    job->control = control[1];
    job->outcome = outcome[0];
#endif
    free(args);
    job->slot = slot;
    compile_jobs[slot] = job;
    return (uint8_t *)job;
failed:
    free(job);
    free(args);
    return NULL;
}

#ifdef _WIN32
static uint64_t compile_rss_for_pid(DWORD pid) {
    HANDLE process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, FALSE, pid);
    if (!process) return UINT64_MAX;
    PROCESS_MEMORY_COUNTERS memory;
    uint64_t resident = K32GetProcessMemoryInfo(process, &memory, sizeof(memory)) ? memory.WorkingSetSize : UINT64_MAX;
    CloseHandle(process);
    return resident;
}

static uint64_t compile_group_rss(HANDLE group) {
    union {
        JOBOBJECT_BASIC_PROCESS_ID_LIST list;
        uint8_t storage[sizeof(JOBOBJECT_BASIC_PROCESS_ID_LIST) + compile_slots * sizeof(ULONG_PTR)];
    } pids;
    if (!QueryInformationJobObject(group, JobObjectBasicProcessIdList, &pids, sizeof(pids), NULL))
        return UINT64_MAX;
    uint64_t resident = 0;
    for (DWORD i = 0; i < pids.list.NumberOfProcessIdsInList; ++i) {
        uint64_t worker = compile_rss_for_pid((DWORD)pids.list.ProcessIdList[i]);
        if (worker == UINT64_MAX || worker > UINT64_MAX - resident) return UINT64_MAX;
        resident += worker;
    }
    return resident;
}
#elif defined(__linux__)
typedef enum { CompileParentEdge, CompileGroupEdge, CompileEdgeCount } CompileProcessEdge;

typedef struct {
    long pid, parent, group;
    char state;
    int selected;
    size_t first_dependent, next_dependent[CompileEdgeCount];
} CompileProcessStat;

static int compare_compile_pid(const void *left, const void *right) {
    long a = ((const CompileProcessStat *)left)->pid;
    long b = ((const CompileProcessStat *)right)->pid;
    return (a > b) - (a < b);
}

static int compile_scope_root(const CompileProcessStat *task) {
    for (unsigned i = 0; i < compile_slots; ++i) {
        const NativeCompileJob *job = compile_jobs[i];
        if (job && (job->process == task->pid || job->process == task->parent ||
                    (job->owns_group && job->process == task->group))) return 1;
    }
    return 0;
}

static void compile_process_edge(CompileProcessStat *tasks, size_t count, size_t child,
                                 long related_pid, CompileProcessEdge kind) {
    if (related_pid <= 0 || related_pid == tasks[child].pid) return;
    const CompileProcessStat key = {.pid = related_pid};
    CompileProcessStat *relative = bsearch(&key, tasks, count, sizeof(*tasks), compare_compile_pid);
    if (!relative || (kind == CompileGroupEdge && relative->group != related_pid)) return;
    tasks[child].next_dependent[kind] = relative->first_dependent;
    relative->first_dependent = child * CompileEdgeCount + kind;
}

static size_t compile_process_members(CompileProcessStat *tasks, size_t count, size_t *members) {
    size_t live = 0;
    for (size_t i = 0; i < count; ++i) {
        compile_process_edge(tasks, count, i, tasks[i].parent, CompileParentEdge);
        compile_process_edge(tasks, count, i, tasks[i].group, CompileGroupEdge);
        if (compile_scope_root(&tasks[i])) {
            tasks[i].selected = 1;
            members[live++] = i;
        }
    }
    // When an intermediate process exits, its child can stay in a managed
    // group. Follow both links, visiting each process at most once.
    for (size_t i = 0; i < live; ++i) {
        const CompileProcessStat *task = &tasks[members[i]];
        for (size_t edge = task->first_dependent; edge != SIZE_MAX;) {
            const size_t child = edge / CompileEdgeCount;
            CompileProcessStat *dependent = &tasks[child];
            if (!dependent->selected) {
                dependent->selected = 1;
                members[live++] = child;
            }
            edge = dependent->next_dependent[edge % CompileEdgeCount];
        }
    }
    return live;
}

static uint64_t compile_linux_rss(void) {
    DIR *proc = opendir("/proc");
    if (!proc) return UINT64_MAX;
    CompileProcessStat *tasks = NULL;
    size_t *members = NULL;
    size_t count = 0, capacity = 0;
    uint64_t pages = 0;
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(proc);
        if (!entry) {
            if (errno != 0) goto unavailable;
            break;
        }
        char *end;
        long pid = strtol(entry->d_name, &end, 10);
        if (pid <= 0 || *end) continue;
        char path[64], raw[4096];
        snprintf(path, sizeof(path), "/proc/%ld/stat", pid);
        FILE *stat = fopen(path, "re");
        if (!stat) {
            if (errno != ENOENT && errno != ESRCH) goto unavailable;
            continue;
        }
        // The kernel's parenthesized process name may contain newlines.
        size_t length = fread(raw, 1, sizeof(raw) - 1, stat);
        int invalid = ferror(stat) || length == 0 || length == sizeof(raw) - 1;
        fclose(stat);
        if (invalid) goto unavailable;
        raw[length] = 0;
        const char *comm = strrchr(raw, ')');
        CompileProcessStat task = {.pid = pid, .first_dependent = SIZE_MAX};
        if (!comm || sscanf(comm + 1, " %c %ld %ld", &task.state, &task.parent, &task.group) != 3) goto unavailable;
        if (count == capacity) {
            if (capacity > SIZE_MAX / sizeof(*tasks) / 2) goto unavailable;
            size_t next = capacity ? capacity * 2 : 64;
            CompileProcessStat *allocated = realloc(tasks, next * sizeof(*tasks));
            if (!allocated) goto unavailable;
            tasks = allocated;
            capacity = next;
        }
        tasks[count++] = task;
    }
    if (count > 1) qsort(tasks, count, sizeof(*tasks), compare_compile_pid);
    if (count > 0) {
        members = malloc(count * sizeof(*members));
        if (!members) goto unavailable;
    }
    const size_t live = compile_process_members(tasks, count, members);
    for (size_t i = 0; i < live; ++i) {
        const CompileProcessStat *task = &tasks[members[i]];
        if (task->state == 'Z') continue;
        char path[64];
        snprintf(path, sizeof(path), "/proc/%ld/statm", task->pid);
        FILE *memory = fopen(path, "re");
        if (!memory) goto unavailable;
        unsigned long total, resident;
        const int fields = fscanf(memory, "%lu %lu", &total, &resident);
        fclose(memory);
        if (fields != 2 || resident > UINT64_MAX - pages) goto unavailable;
        pages += resident;
    }
    closedir(proc);
    free(tasks);
    free(members);
    long page = sysconf(_SC_PAGESIZE);
    return page > 0 && pages <= UINT64_MAX / (uint64_t)page ? pages * (uint64_t)page : UINT64_MAX;
unavailable:
    closedir(proc);
    free(tasks);
    free(members);
    return UINT64_MAX;
}
#endif

void zdev_sample_compile_workers(uint64_t *running, uint64_t *resident) {
    *running = 0;
#ifdef _WIN32
    *resident = 0;
#else
    *resident = UINT64_MAX;
#endif
    for (unsigned i = 0; i < compile_slots; ++i) {
        const NativeCompileJob *job = compile_jobs[i];
        if (!job) continue;
#ifdef _WIN32
        if (WaitForSingleObject(job->process, 0) == WAIT_TIMEOUT) ++*running;
        uint64_t group = compile_group_rss(job->group);
        if (*resident == UINT64_MAX || group == UINT64_MAX || group > UINT64_MAX - *resident) *resident = UINT64_MAX;
        else *resident += group;
#else
        siginfo_t exit = {0};
        if (waitid(P_PID, (id_t)job->process, &exit, WEXITED | WNOWAIT | WNOHANG) == 0 && !exit.si_pid) ++*running;
#endif
    }
#if defined(__linux__)
    *resident = *running ? compile_linux_rss() : 0;
#endif
}

uint32_t zdev_compile_poll(uint8_t *handle) {
#ifdef _WIN32
    const NativeCompileJob *job = (const NativeCompileJob *)handle;
    return WaitForSingleObject(job->process, 50) == WAIT_TIMEOUT;
#elif defined(__linux__) && defined(SYS_pidfd_open)
    const NativeCompileJob *job = (const NativeCompileJob *)handle;
    int fd = (int)syscall(SYS_pidfd_open, job->process, 0);
    if (fd < 0) return 0;
    struct pollfd child = {.fd = fd, .events = POLLIN};
    int result = poll(&child, 1, 50);
    close(fd);
    return result == 0;
#else
    (void)handle;
    return 0;
#endif
}

uintptr_t zdev_compile_wait_any(uint8_t *handles_bytes, uintptr_t count, uint32_t sample) {
#ifdef _WIN32
    if (!count || count > compile_slots) return 0;
    uint8_t *const *jobs = (uint8_t *const *)handles_bytes;
    HANDLE processes[compile_slots];
    for (uintptr_t i = 0; i < count; ++i) processes[i] = ((const NativeCompileJob *)jobs[i])->process;
    const DWORD result = WaitForMultipleObjects((DWORD)count, processes, FALSE, sample ? 50 : INFINITE);
    if (result == WAIT_TIMEOUT) return count;
    if (result < WAIT_OBJECT_0 + count) return result - WAIT_OBJECT_0;
#else
    (void)handles_bytes;
    (void)count;
    (void)sample;
#endif
    // Reaping the oldest child still works if wait-any is unavailable.
    return 0;
}

#ifdef _WIN32
static int hash_preprocess_stdout(HANDLE file, uint8_t output[64]);

static int wait_preprocess_writers(HANDLE group) {
    const ULONGLONG deadline = GetTickCount64() + 250;
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting;
    do {
        if (!QueryInformationJobObject(group, JobObjectBasicAccountingInformation,
                                       &accounting, sizeof(accounting), NULL)) return 0;
        if (!accounting.ActiveProcesses) return 1;
        Sleep(1);
    } while (GetTickCount64() < deadline);
    return 0;
}

static void retire_compile_group(HANDLE group) {
    union {
        JOBOBJECT_BASIC_PROCESS_ID_LIST list;
        uint8_t storage[sizeof(JOBOBJECT_BASIC_PROCESS_ID_LIST) + compile_slots * sizeof(ULONG_PTR)];
    } pids;
    for (;;) {
        pids.list.NumberOfProcessIdsInList = 0;
        if (QueryInformationJobObject(group, JobObjectBasicProcessIdList, &pids, sizeof(pids), NULL)) {
            if (!pids.list.NumberOfProcessIdsInList) return;
        } else if (GetLastError() != ERROR_MORE_DATA || !pids.list.NumberOfProcessIdsInList) {
            // Keep ownership of the job and staged files until retirement is observable.
            TerminateJobObject(group, 1);
            Sleep(1);
            continue;
        }
        for (DWORD i = 0; i < pids.list.NumberOfProcessIdsInList; ++i) {
            HANDLE child = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
                                       FALSE, (DWORD)pids.list.ProcessIdList[i]);
            if (!child) {
                if (GetLastError() != ERROR_INVALID_PARAMETER) TerminateJobObject(group, 1);
                continue;
            }
            BOOL member = FALSE;
            if (IsProcessInJob(child, group, &member) && member) {
                // Retain each process handle through exit, including cancellation of its I/O.
                if (!TerminateProcess(child, 1) && WaitForSingleObject(child, 0) == WAIT_TIMEOUT)
                    TerminateJobObject(group, 1);
                WaitForSingleObject(child, INFINITE);
            }
            CloseHandle(child);
        }
        // A member could have spawned another child before termination.
        Sleep(1);
    }
}
#endif

int32_t zdev_compile_reap(uint8_t *handle, uint32_t cancel, uint8_t *cpu_bytes, uint8_t *resident_bytes,
                         uint8_t *preprocessed_digest, uint8_t *diagnostics_digest) {
    NativeCompileJob *job = (NativeCompileJob *)handle;
    uint64_t cpu = UINT64_MAX;
    uint64_t resident = UINT64_MAX;
    int32_t code = -1;
#ifdef _WIN32
    if (cancel) {
        TerminateProcess(job->process, 1);
        WaitForSingleObject(job->process, INFINITE);
        retire_compile_group(job->group);
    }
    DWORD status;
    if (WaitForSingleObject(job->process, INFINITE) == WAIT_OBJECT_0 && GetExitCodeProcess(job->process, &status))
        code = (int32_t)status;
    if (cpu_bytes) {
        FILETIME created, exited, kernel, user;
        if (GetProcessTimes(job->process, &created, &exited, &kernel, &user))
            cpu = ((((uint64_t)kernel.dwHighDateTime << 32) | kernel.dwLowDateTime) +
                   (((uint64_t)user.dwHighDateTime << 32) | user.dwLowDateTime)) * 100;
    }
    if (resident_bytes) {
        PROCESS_MEMORY_COUNTERS memory;
        if (K32GetProcessMemoryInfo(job->process, &memory, sizeof(memory))) resident = memory.PeakWorkingSetSize;
    }
    if (!cancel && (job->diagnostics || job->preprocessed)) {
        const int quiet = wait_preprocess_writers(job->group);
        if (!quiet) retire_compile_group(job->group);
        // Authenticate the still-open producer files, including diagnostics on failure.
        if (job->preprocessed && code == 0 &&
            (!quiet || !preprocessed_digest || !hash_preprocess_stdout(job->preprocessed, preprocessed_digest))) code = -1;
        if (job->diagnostics &&
            (!quiet || !diagnostics_digest || !hash_preprocess_stdout(job->diagnostics, diagnostics_digest))) code = -1;
    }
    if (job->preprocessed) CloseHandle(job->preprocessed);
    if (job->diagnostics) CloseHandle(job->diagnostics);
    CloseHandle(job->group);
    CloseHandle(job->process);
#else
    (void)preprocessed_digest;
    (void)diagnostics_digest;
    if (!job->owns_group && (cancel || compile_interrupted)) compile_close(&job->control);
    siginfo_t observed_exit = {0};
    const int options = WEXITED | WNOWAIT | (cancel && job->owns_group ? WNOHANG : 0);
    int observed_child;
    do { observed_child = waitid(P_PID, (id_t)job->process, &observed_exit, options); }
    while (observed_child < 0 && errno == EINTR);
    const int ownership_lost = observed_child < 0 && errno == ECHILD;
    if (ownership_lost) compile_targets[job->slot] = 0;
    int retired = observed_child == 0;
    if (job->owns_group) {
        CompileScope scope = {-1, job->life_write, -1, job->lease_write};
        int drained = compile_scope_retire(&scope, ownership_lost ? -1 : job->process);
        retired = retired && drained;
    } else if (observed_child < 0) {
        compile_close(&job->control);
    }
    sigset_t prior;
    const int blocked = block_compile_signals(&prior);
    // Stop publishing the leader ID to the handler before wait4 releases it.
    compile_targets[job->slot] = 0;
    struct rusage usage;
    int status;
    pid_t done;
    do { done = wait4(job->process, &status, 0, &usage); } while (done < 0 && errno == EINTR);
    if (done == job->process) {
        if (retired && !compile_interrupted && WIFEXITED(status)) {
            if (job->owns_group) code = WEXITSTATUS(status);
            else {
                int32_t observed;
                ssize_t length;
                do { length = read(job->outcome, &observed, sizeof(observed)); } while (length < 0 && errno == EINTR);
                if (length == sizeof(observed)) code = observed;
            }
        }
        if (cpu_bytes)
            cpu = ((uint64_t)usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * UINT64_C(1000000000) +
                  ((uint64_t)usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) * 1000;
        if (resident_bytes) {
#ifdef __APPLE__
            resident = (uint64_t)usage.ru_maxrss;
#else
            resident = (uint64_t)usage.ru_maxrss * 1024;
#endif
        }
    }
    compile_close(&job->control);
    compile_close(&job->outcome);
    if (blocked) sigprocmask(SIG_SETMASK, &prior, NULL);
    release_compile_signals(job->slot);
#endif
    compile_jobs[job->slot] = NULL;
#ifdef _WIN32
    zdev_msvc_input_guard_close(job->input_guard);
#endif
    free(job);
    if (cpu_bytes) memcpy(cpu_bytes, &cpu, sizeof(cpu));
    if (resident_bytes) memcpy(resident_bytes, &resident, sizeof(resident));
    return code;
}

typedef struct {
    int64_t code;
    int32_t kind;
    uintptr_t stdout_size, stderr_size;
    int32_t stdout_truncated, stderr_truncated;
} NativeTestOutcome;

static NativeTestOutcome run_test_capture(uint8_t *packed, uintptr_t size,
                                          uint8_t *stdout_bytes, uint8_t *stderr_bytes, uintptr_t limit, uint64_t *cpu_ns) {
    if (!limit) return (NativeTestOutcome){.kind = PROCESS_FAILED};
    ProcessTail tails[2] = {{.bytes = stdout_bytes, .limit = limit}, {.bytes = stderr_bytes, .limit = limit}};
#ifdef _WIN32
    tails[0].input = tails[1].input = INVALID_HANDLE_VALUE;
#else
    tails[0].input = tails[1].input = -1;
#endif
    const NativeProcessOutcome outcome = run_redirected(packed, size, UINT32_MAX, 0, tails, cpu_ns);
    return (NativeTestOutcome){outcome.code, outcome.kind, tails[0].size, tails[1].size,
                               tails[0].truncated, tails[1].truncated};
}


NativeTestOutcome zdev_run_test_case(uint8_t *packed, uintptr_t size,
                                    uint8_t *stdout_bytes, uint8_t *stderr_bytes, uintptr_t limit) {
    return run_test_capture(packed, size, stdout_bytes, stderr_bytes, limit, NULL);
}

NativeTestOutcome zdev_run_toolchain_probe(uint8_t *packed, uintptr_t size,
                                          uint8_t *stdout_bytes, uint8_t *stderr_bytes, uintptr_t limit, uint8_t *cpu_bytes) {
    uint64_t cpu = UINT64_MAX;
    NativeTestOutcome outcome = run_test_capture(packed, size, stdout_bytes, stderr_bytes, limit, &cpu);
    memcpy(cpu_bytes, &cpu, sizeof(cpu));
    return outcome;
}

#ifdef _WIN32
#include <bcrypt.h>
#pragma comment(lib, "bcrypt.lib")

// Match Std's read mode and pass the same path spelling to Win32.
static FILE *open_native_hash_input(const wchar_t *name) {
    HANDLE file = CreateFileW(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                              NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) return NULL;
    if (GetFileType(file) != FILE_TYPE_DISK) {
        CloseHandle(file);
        return NULL;
    }
    int descriptor = _open_osfhandle((intptr_t)file, _O_RDONLY | _O_BINARY);
    if (descriptor < 0) {
        CloseHandle(file);
        return NULL;
    }
    FILE *stream = _fdopen(descriptor, "rb");
    if (!stream) _close(descriptor);
    return stream;
}
#elif defined(__APPLE__)
#include <CommonCrypto/CommonDigest.h>
#endif

#ifdef __linux__
static uint32_t linux_hash_regular_file(const char *name, int flags, const struct stat *expected,
                                       uint8_t output[64]);
#endif

// Status 2 allows the native driver to use its portable reader: no file has
// been opened yet. Once opened or attempted, an error is terminal.
uint32_t zdev_proof_file_hash(const uint8_t *path, uintptr_t length, uint8_t *output, uint32_t native_path) {
#if defined(_WIN32) || defined(__APPLE__)
    unsigned char data[65536], digest[32];
    size_t count;
    int ok = 0;
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!(native_path ? windows_utf8_path(path, length, name) : windows_path(path, length, name))) return 0;
    if (native_path) {
        // UNC and device namespaces can name pipes whose attributes look ordinary.
        if ((name[0] == L'\\' || name[0] == L'/') &&
            (name[1] == L'\\' || name[1] == L'/')) return 2;
        // Leave paths that cannot be identified as regular files to Std,
        // especially named pipes where opening can consume a connection.
        DWORD attributes = GetFileAttributesW(name);
        if (attributes == INVALID_FILE_ATTRIBUTES ||
            (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT))) return 2;
    }
    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    if (BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) < 0) {
        if (hash) BCryptDestroyHash(hash);
        if (provider) BCryptCloseAlgorithmProvider(provider, 0);
        return native_path ? 2 : 0;
    }
    FILE *file = native_path ? open_native_hash_input(name) : _wfopen(name, L"rb");
    if (file) {
        ok = 1;
        while ((count = fread(data, 1, sizeof(data), file)) != 0) {
            if (BCryptHashData(hash, data, (ULONG)count, 0) < 0) { ok = 0; break; }
        }
        if (BCryptFinishHash(hash, digest, sizeof(digest), 0) < 0) ok = 0;
    }
    BCryptDestroyHash(hash);
    BCryptCloseAlgorithmProvider(provider, 0);
    if (!file) return 0;
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    CC_SHA256_CTX hash;
    if (!CC_SHA256_Init(&hash)) return native_path ? 2 : 0;
    FILE *file = fopen(name, "rb");
    if (!file) return 0;
    ok = 1;
    while (ok && (count = fread(data, 1, sizeof(data), file)) != 0) {
        ok = CC_SHA256_Update(&hash, data, (CC_LONG)count);
    }
    ok = ok && CC_SHA256_Final(digest, &hash);
#endif
    if (ferror(file)) ok = 0;
    if (fclose(file) != 0 || !ok) return 0;
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < sizeof(digest); ++i) {
        output[i * 2] = (uint8_t)hex[digest[i] >> 4];
        output[i * 2 + 1] = (uint8_t)hex[digest[i] & 15];
    }
    return 1;
#elif defined(__linux__)
    (void)native_path;
    char name[PATH_CAPACITY];
    struct stat expected;
    // The portable reader owns special files. A regular path can still change
    // before open, so recheck the opened descriptor before reading any bytes.
    if (!format_path(path, length, name) || stat(name, &expected) != 0 || !S_ISREG(expected.st_mode)) return 2;
    return linux_hash_regular_file(name, 0, &expected, output);
#else
    (void)path; (void)length; (void)output; (void)native_path;
    return 2;
#endif
}

uint32_t zdev_msvc_capture_snapshot(uintptr_t guard, const uint8_t *path, uintptr_t length, uint8_t output[64]) {
#ifdef _WIN32
    return zdev_msvc_input_guard_hold(guard, path, length, 0) &&
           zdev_proof_file_hash(path, length, output, 0) == 1;
#else
    (void)guard; (void)path; (void)length; (void)output;
    return 0;
#endif
}

uint32_t zdev_msvc_verify_snapshot(uintptr_t guard, const uint8_t *path, uintptr_t length, const uint8_t *expected) {
    uint8_t observed[64];
    return zdev_msvc_capture_snapshot(guard, path, length, observed) &&
           !memcmp(observed, expected, sizeof(observed));
}

// Query the entry itself. A dangling link is present and must not be treated as
// an absent lock or candidate ownership record.
int32_t zdev_proof_path_kind(uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return -1;
    DWORD attributes = GetFileAttributesW(name);
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        DWORD code = GetLastError();
        return code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND ? 0 : -1;
    }
    if (attributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)) return 3;
    return (attributes & FILE_ATTRIBUTE_DIRECTORY) ? 2 : 1;
#else
    char name[PATH_CAPACITY];
    struct stat status;
    if (!format_path(path, length, name)) return -1;
    if (lstat(name, &status)) return errno == ENOENT || errno == ENOTDIR ? 0 : -1;
    if (S_ISREG(status.st_mode)) return 1;
    if (S_ISDIR(status.st_mode)) return 2;
    return 3;
#endif
}

// Project scaffolding must never truncate an existing entry.
uint32_t zdev_init_write_new(uint8_t *path, uintptr_t path_length,
                             uint8_t *data, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, path_length, name)) return 0;
    FILE *file = _wfopen(name, L"wbx");
#else
    char name[PATH_CAPACITY];
    if (!path_length || path_length >= sizeof(name) ||
        memchr(path, 0, path_length)) return 0;
    memcpy(name, path, path_length);
    name[path_length] = '\0';
    FILE *file = fopen(name, "wbx");
#endif
    if (!file) return 0;
    const size_t written = fwrite(data, 1, length, file);
    const int closed = fclose(file);
    return written == length && closed == 0;
}

uintptr_t zdev_cache_lock(uint8_t *path, uintptr_t length) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    HANDLE handle = CreateFileW(name, GENERIC_READ | GENERIC_WRITE,
                                FILE_SHARE_READ | FILE_SHARE_WRITE,
                                NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (handle == INVALID_HANDLE_VALUE) return 0;
    OVERLAPPED ov = {0};
    if (!LockFileEx(handle, LOCKFILE_EXCLUSIVE_LOCK, 0, MAXDWORD, MAXDWORD, &ov)) {
        CloseHandle(handle);
        return 0;
    }
    return (uintptr_t)handle;
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    int fd = open(name, O_CREAT | O_RDWR, 0666);
    if (fd < 0) return 0;
    if (flock(fd, LOCK_EX) != 0) {
        close(fd);
        return 0;
    }
    return (uintptr_t)(fd + 1);
#endif
}

void zdev_cache_unlock(uintptr_t handle) {
    if (!handle) return;
#ifdef _WIN32
    OVERLAPPED ov = {0};
    UnlockFileEx((HANDLE)handle, 0, MAXDWORD, MAXDWORD, &ov);
    CloseHandle((HANDLE)handle);
#else
    int fd = (int)(handle - 1);
    flock(fd, LOCK_UN);
    close(fd);
#endif
}

uint64_t zdev_file_mtime_ns(uint8_t *path, uintptr_t length) {
    if (!length || length >= PATH_CAPACITY || memchr(path, 0, length)) return 0;
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    WIN32_FILE_ATTRIBUTE_DATA info;
    if (!GetFileAttributesExW(name, GetFileExInfoStandard, &info)) return 0;
    uint64_t ticks = ((uint64_t)info.ftLastWriteTime.dwHighDateTime << 32) |
                     (uint64_t)info.ftLastWriteTime.dwLowDateTime;
    return ticks * 100ULL;
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    struct stat info;
    if (stat(name, &info) != 0) return 0;
#if defined(__APPLE__)
    return (uint64_t)info.st_mtimespec.tv_sec * 1000000000ULL + (uint64_t)info.st_mtimespec.tv_nsec;
#else
    return (uint64_t)info.st_mtim.tv_sec * 1000000000ULL + (uint64_t)info.st_mtim.tv_nsec;
#endif
#endif
}

#ifndef _WIN32
#include <dirent.h>
#include <errno.h>
#include <pthread.h>
#endif

static int lean_ascii_lower(int c) {
    return (c >= 'A' && c <= 'Z') ? c + 32 : c;
}

static int lean_has_suffix_ci(const char *s, size_t len, const char *suffix) {
    size_t slen = strlen(suffix);
    if (len < slen) return 0;
    const char *p = s + len - slen;
    for (size_t i = 0; i < slen; ++i) {
        if (lean_ascii_lower((unsigned char)p[i]) != lean_ascii_lower((unsigned char)suffix[i])) return 0;
    }
    return 1;
}

static int lean_contains_ci(const char *s, size_t len, const char *needle) {
    size_t nlen = strlen(needle);
    if (nlen > len) return 0;
    for (size_t i = 0; i + nlen <= len; ++i) {
        size_t j = 0;
        while (j < nlen && lean_ascii_lower((unsigned char)s[i + j]) == lean_ascii_lower((unsigned char)needle[j])) ++j;
        if (j == nlen) return 1;
    }
    return 0;
}

static int lean_is_shared_name(const char *base) {
    size_t len = strlen(base);
    return lean_has_suffix_ci(base, len, ".dll") ||
           lean_has_suffix_ci(base, len, ".dylib") ||
           lean_has_suffix_ci(base, len, ".so") ||
           lean_contains_ci(base, len, ".so.");
}

static int lean_is_module_name(const char *base) {
    size_t len = strlen(base);
    return lean_has_suffix_ci(base, len, ".olean") ||
           lean_has_suffix_ci(base, len, ".olean.private") ||
           lean_has_suffix_ci(base, len, ".olean.server") ||
           lean_has_suffix_ci(base, len, ".ir");
}

static void lean_hex_digest(const unsigned char digest[32], char hex_out[65]) {
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < 32; ++i) {
        hex_out[i * 2] = hex[digest[i] >> 4];
        hex_out[i * 2 + 1] = hex[digest[i] & 15];
    }
    hex_out[64] = '\0';
}

#ifdef _WIN32
static int staged_file_matches(HANDLE file, DWORD size, const uint8_t expected[64]) {
    LARGE_INTEGER start = {0};
    if (!SetFilePointerEx(file, start, NULL, FILE_BEGIN)) return 0;

    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    int ok = 0;
    if (BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) < 0) goto done;

    uint8_t buffer[65536], digest[32];
    char hex[65];
    for (;;) {
        DWORD count;
        // Read one byte past the expected size to reject a trailing suffix.
        const DWORD request = size < sizeof(buffer) ? size + 1 : sizeof(buffer);
        if (!ReadFile(file, buffer, request, &count, NULL) || count > size) goto done;
        if (!count) break;
        if (BCryptHashData(hash, buffer, count, 0) < 0) goto done;
        size -= count;
    }
    if (size || BCryptFinishHash(hash, digest, sizeof(digest), 0) < 0) goto done;
    lean_hex_digest(digest, hex);
    ok = memcmp(hex, expected, 64) == 0;

done:
    if (hash) BCryptDestroyHash(hash);
    if (provider) BCryptCloseAlgorithmProvider(provider, 0);
    return ok;
}
#endif

// Status 2 delegates unsupported path spellings to the ordinary staging path.
// A failed create, write, verification, or close rejects the restored snapshot.
uint32_t zdev_stage_verified_unit(uint8_t *path, uintptr_t path_length, uint8_t *bytes,
                                  uintptr_t length, uint8_t *expected) {
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (length > MAXDWORD || !windows_utf8_path(path, path_length, name)) return 0;
    if ((name[0] == L'\\' || name[0] == L'/') && (name[1] == L'\\' || name[1] == L'/')) return 2;

    // Keep the new file protected from a second writer through verification.
    HANDLE file = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ,
                              NULL, CREATE_NEW, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    FILE_ATTRIBUTE_TAG_INFO tag;
    DWORD written;
    const DWORD size = (DWORD)length;
    const int ok = GetFileType(file) == FILE_TYPE_DISK &&
        GetFileInformationByHandleEx(file, FileAttributeTagInfo, &tag, sizeof(tag)) &&
        !(tag.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT)) &&
        WriteFile(file, bytes, size, &written, NULL) && written == size &&
        staged_file_matches(file, size, expected);
    return CloseHandle(file) && ok;
#else
    (void)path; (void)path_length; (void)bytes; (void)length; (void)expected;
    return 2;
#endif
}

typedef struct {
    uint32_t state[8];
    uint64_t count;
    unsigned char buffer[64];
} LeanSha256Ctx;

static uint32_t lean_rotr32(uint32_t x, unsigned n) {
    return (x >> n) | (x << (32 - n));
}

static void lean_sha256_transform(uint32_t state[8], const unsigned char block[64]) {
    static const uint32_t k[64] = {
        0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u, 0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
        0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u, 0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
        0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu, 0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
        0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u, 0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
        0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u, 0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
        0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u, 0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
        0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u, 0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
        0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u, 0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u
    };
    uint32_t w[64];
    for (int i = 0; i < 16; ++i) {
        w[i] = ((uint32_t)block[i * 4] << 24) | ((uint32_t)block[i * 4 + 1] << 16) |
               ((uint32_t)block[i * 4 + 2] << 8) | (uint32_t)block[i * 4 + 3];
    }
    for (int i = 16; i < 64; ++i) {
        uint32_t s0 = lean_rotr32(w[i - 15], 7) ^ lean_rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
        uint32_t s1 = lean_rotr32(w[i - 2], 17) ^ lean_rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
    uint32_t e = state[4], f = state[5], g = state[6], h = state[7];
    for (int i = 0; i < 64; ++i) {
        uint32_t S1 = lean_rotr32(e, 6) ^ lean_rotr32(e, 11) ^ lean_rotr32(e, 25);
        uint32_t ch = (e & f) ^ ((~e) & g);
        uint32_t temp1 = h + S1 + ch + k[i] + w[i];
        uint32_t S0 = lean_rotr32(a, 2) ^ lean_rotr32(a, 13) ^ lean_rotr32(a, 22);
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t temp2 = S0 + maj;
        h = g; g = f; f = e; e = d + temp1;
        d = c; c = b; b = a; a = temp1 + temp2;
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
    state[4] += e; state[5] += f; state[6] += g; state[7] += h;
}

static void lean_sha256_init(LeanSha256Ctx *ctx) {
    ctx->state[0] = 0x6a09e667u; ctx->state[1] = 0xbb67ae85u;
    ctx->state[2] = 0x3c6ef372u; ctx->state[3] = 0xa54ff53au;
    ctx->state[4] = 0x510e527fu; ctx->state[5] = 0x9b05688cu;
    ctx->state[6] = 0x1f83d9abu; ctx->state[7] = 0x5be0cd19u;
    ctx->count = 0;
}

static void lean_sha256_update(LeanSha256Ctx *ctx, const unsigned char *data, size_t len) {
    size_t idx = (size_t)(ctx->count & 63u);
    ctx->count += len;
    if (idx) {
        size_t take = 64 - idx;
        if (len < take) {
            memcpy(ctx->buffer + idx, data, len);
            return;
        }
        memcpy(ctx->buffer + idx, data, take);
        lean_sha256_transform(ctx->state, ctx->buffer);
        data += take;
        len -= take;
    }
    while (len >= 64) {
        lean_sha256_transform(ctx->state, data);
        data += 64;
        len -= 64;
    }
    if (len) memcpy(ctx->buffer, data, len);
}

static void lean_sha256_final(LeanSha256Ctx *ctx, unsigned char out[32]) {
    uint64_t bits = ctx->count * 8u;
    size_t idx = (size_t)(ctx->count & 63u);
    ctx->buffer[idx++] = 0x80;
    if (idx > 56) {
        memset(ctx->buffer + idx, 0, 64 - idx);
        lean_sha256_transform(ctx->state, ctx->buffer);
        idx = 0;
    }
    memset(ctx->buffer + idx, 0, 56 - idx);
    for (int i = 0; i < 8; ++i) ctx->buffer[56 + i] = (unsigned char)(bits >> (56 - i * 8));
    lean_sha256_transform(ctx->state, ctx->buffer);
    for (int i = 0; i < 8; ++i) {
        out[i * 4] = (unsigned char)(ctx->state[i] >> 24);
        out[i * 4 + 1] = (unsigned char)(ctx->state[i] >> 16);
        out[i * 4 + 2] = (unsigned char)(ctx->state[i] >> 8);
        out[i * 4 + 3] = (unsigned char)ctx->state[i];
    }
}

#ifdef _WIN32
static int windows_hash_bytes(uint8_t *input, ULONG length, unsigned char digest[32]) {
    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    const int ok =
        BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) >= 0 &&
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) >= 0 &&
        BCryptHashData(hash, input, length, 0) >= 0 &&
        BCryptFinishHash(hash, digest, 32, 0) >= 0;
    if (hash) BCryptDestroyHash(hash);
    if (provider) BCryptCloseAlgorithmProvider(provider, 0);
    return ok;
}
#endif

void zdev_sha256_bytes(uint8_t *input, uintptr_t length, uint8_t output[64]) {
    unsigned char digest[32];
    char hex[65];
#ifdef _WIN32
    // Keep provider setup out of the small resolver digests.
    enum { cng_min_bytes = 32 * 1024 };
    if (length < cng_min_bytes || length > UINT32_MAX ||
        !windows_hash_bytes(input, (ULONG)length, digest))
#endif
    {
        LeanSha256Ctx hash;
        lean_sha256_init(&hash);
        lean_sha256_update(&hash, input, length);
        lean_sha256_final(&hash, digest);
    }
    lean_hex_digest(digest, hex);
    memcpy(output, hex, 64);
}

#ifdef _WIN32
static int hash_preprocess_cng(HANDLE file, unsigned char digest[32]) {
    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    int ok = BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) >= 0 &&
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) >= 0;
    while (ok) {
        unsigned char bytes[65536];
        DWORD count;
        ok = ReadFile(file, bytes, sizeof(bytes), &count, NULL) != 0;
        if (!ok || !count) break;
        ok = BCryptHashData(hash, bytes, count, 0) >= 0;
    }
    if (ok) ok = BCryptFinishHash(hash, digest, 32, 0) >= 0;
    if (hash) BCryptDestroyHash(hash);
    if (provider) BCryptCloseAlgorithmProvider(provider, 0);
    return ok;
}

static int hash_preprocess_stdout(HANDLE file, uint8_t output[64]) {
    LARGE_INTEGER start = {0};
    if (!SetFilePointerEx(file, start, NULL, FILE_BEGIN)) return 0;
    LARGE_INTEGER size;
    unsigned char digest[32];
    char hex[65];
    if (GetFileSizeEx(file, &size) && size.QuadPart >= 32 * 1024) {
        if (hash_preprocess_cng(file, digest)) {
            lean_hex_digest(digest, hex);
            memcpy(output, hex, 64);
            return 1;
        }
        if (!SetFilePointerEx(file, start, NULL, FILE_BEGIN)) return 0;
    }
    LeanSha256Ctx hash;
    lean_sha256_init(&hash);
    for (;;) {
        unsigned char bytes[65536];
        DWORD count;
        if (!ReadFile(file, bytes, sizeof(bytes), &count, NULL)) return 0;
        if (!count) break;
        lean_sha256_update(&hash, bytes, count);
    }
    lean_sha256_final(&hash, digest);
    lean_hex_digest(digest, hex);
    memcpy(output, hex, 64);
    return 1;
}

static int windows_hash_image_file(const wchar_t *path, unsigned char digest[32]) {
    typedef LONG (NTAPI *SameMappedFiles)(void *, void *);
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    SameMappedFiles same = ntdll ? (SameMappedFiles)GetProcAddress(ntdll, "NtAreMappedFilesTheSame") : NULL;
    HMODULE image = GetModuleHandleW(NULL);
    if (!same || !image) return 0;
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE,
                              NULL, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    HANDLE mapping = NULL;
    void *view = NULL;
    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    int ok = 0;
    if (GetFileType(file) != FILE_TYPE_DISK) goto done;
    mapping = CreateFileMappingW(file, NULL, PAGE_READONLY, 0, 0, NULL);
    if (!mapping) goto done;
    view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 1);
    // The path can have been replaced. Compare the open file object to the loaded image.
    if (!view || same(image, view) != 0) goto done;
    if (BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) < 0) goto done;
    for (;;) {
        unsigned char data[65536];
        DWORD count;
        if (!ReadFile(file, data, sizeof(data), &count, NULL)) goto done;
        if (count == 0) break;
        if (BCryptHashData(hash, data, count, 0) < 0) goto done;
    }
    ok = BCryptFinishHash(hash, digest, 32, 0) >= 0;
done:
    if (hash) BCryptDestroyHash(hash);
    if (provider) BCryptCloseAlgorithmProvider(provider, 0);
    if (view) UnmapViewOfFile(view);
    if (mapping) CloseHandle(mapping);
    CloseHandle(file);
    return ok;
}
#endif

#ifdef __linux__
typedef struct evp_md_ctx_st ImageDigestContext;
typedef struct evp_md_st ImageDigestMethod;
typedef struct engine_st ImageDigestEngine;

typedef struct {
    ImageDigestContext *context;
    int (*update)(ImageDigestContext *, const void *, size_t);
    int (*finish)(ImageDigestContext *, unsigned char *, unsigned int *);
} OpenSslImageDigest;

typedef enum { IMAGE_READ_FAILED, IMAGE_HASHED, IMAGE_PROVIDER_FAILED } ImageHashResult;

static ImageHashResult linux_hash_image_stream(int fd, off_t remaining,
        const OpenSslImageDigest *provider, unsigned char digest[32]) {
    LeanSha256Ctx portable;
    if (!provider) lean_sha256_init(&portable);
    for (;;) {
        unsigned char data[65536];
        ssize_t count = read(fd, data, sizeof(data));
        if (count < 0) {
            if (errno == EINTR) continue;
            return IMAGE_READ_FAILED;
        }
        if (count == 0) break;
        if (count > remaining) return IMAGE_READ_FAILED;
        remaining -= count;
        if (provider) {
            if (provider->update(provider->context, data, (size_t)count) != 1) return IMAGE_PROVIDER_FAILED;
        } else {
            lean_sha256_update(&portable, data, (size_t)count);
        }
    }
    if (remaining != 0) return IMAGE_READ_FAILED;
    if (provider) {
        unsigned char output[64];
        unsigned int size = 0;
        if (provider->finish(provider->context, output, &size) != 1 || size != 32) return IMAGE_PROVIDER_FAILED;
        memcpy(digest, output, size);
    } else {
        lean_sha256_final(&portable, digest);
    }
    return IMAGE_HASHED;
}

static ImageHashResult linux_hash_image_openssl(int fd, off_t size, unsigned char digest[32]) {
    // Use the OpenSSL 3 ABI without development headers or a link dependency.
    void *library = dlopen("libcrypto.so.3", RTLD_NOW | RTLD_LOCAL);
    if (!library) return IMAGE_PROVIDER_FAILED;
    ImageDigestContext *(*create)(void) = dlsym(library, "EVP_MD_CTX_new");
    void (*release)(ImageDigestContext *) = dlsym(library, "EVP_MD_CTX_free");
    const ImageDigestMethod *(*sha256)(void) = dlsym(library, "EVP_sha256");
    int (*init)(ImageDigestContext *, const ImageDigestMethod *, ImageDigestEngine *) =
        dlsym(library, "EVP_DigestInit_ex");
    OpenSslImageDigest provider = {
        .update = dlsym(library, "EVP_DigestUpdate"),
        .finish = dlsym(library, "EVP_DigestFinal_ex"),
    };
    ImageHashResult result = IMAGE_PROVIDER_FAILED;
    if (create && release && sha256 && init && provider.update && provider.finish) {
        provider.context = create();
        if (provider.context) {
            if (init(provider.context, sha256(), NULL) == 1) {
                result = linux_hash_image_stream(fd, size, &provider, digest);
            }
            release(provider.context);
        }
    }
    dlclose(library);
    return result;
}

static int linux_image_time_equal(struct timespec left, struct timespec right) {
    return left.tv_sec == right.tv_sec && left.tv_nsec == right.tv_nsec;
}

static int linux_hash_image_pass(int fd, struct stat *before, struct stat *after, unsigned char digest[32]) {
    if (fstat(fd, before) != 0 || !S_ISREG(before->st_mode) || before->st_size <= 0) return 0;
    ImageHashResult result = linux_hash_image_openssl(fd, before->st_size, digest);
    if (result == IMAGE_PROVIDER_FAILED && lseek(fd, 0, SEEK_SET) == 0) {
        result = linux_hash_image_stream(fd, before->st_size, NULL, digest);
    }
    return result == IMAGE_HASHED && fstat(fd, after) == 0 && before->st_size == after->st_size &&
        linux_image_time_equal(before->st_mtim, after->st_mtim);
}

static int linux_hash_running_image(unsigned char digest[32]) {
    // Open the proc link itself to pin the executed inode across rename or unlink.
    int fd = open("/proc/self/exe", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    struct stat before, after;
    int ok = linux_hash_image_pass(fd, &before, &after, digest);
    if (ok && !linux_image_time_equal(before.st_ctim, after.st_ctim)) {
        // A replaced pathname can change the old inode's ctime without changing its bytes.
        struct stat retry_before, retry_after;
        unsigned char confirm[32];
        ok = lseek(fd, 0, SEEK_SET) == 0 && linux_hash_image_pass(fd, &retry_before, &retry_after, confirm) &&
            linux_image_time_equal(after.st_ctim, retry_before.st_ctim) &&
            linux_image_time_equal(retry_before.st_ctim, retry_after.st_ctim) &&
            memcmp(digest, confirm, sizeof(confirm)) == 0;
    }
    return close(fd) == 0 && ok;
}
#endif

uint32_t zdev_running_image_hash(uint8_t output[64]) {
#if defined(_WIN32) || defined(__linux__)
    unsigned char digest[32];
#ifdef _WIN32
    wchar_t path[PATH_CAPACITY];
    DWORD count = GetModuleFileNameW(NULL, path, PATH_CAPACITY);
    if (!count || count >= PATH_CAPACITY || !windows_hash_image_file(path, digest)) return 0;
#else
    if (!linux_hash_running_image(digest)) return 0;
#endif
    char hex[65];
    lean_hex_digest(digest, hex);
    memcpy(output, hex, 64);
    return 1;
#else
    (void)output;
    return 0;
#endif
}

#ifdef __linux__
static uint32_t linux_hash_regular_file(const char *name, int flags, const struct stat *expected,
                                       uint8_t output[64]) {
    int fd = open(name, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOCTTY | flags);
    if (fd < 0) return 0;
    struct stat info;
    if (fstat(fd, &info) != 0 || !S_ISREG(info.st_mode) ||
        (expected && (info.st_dev != expected->st_dev || info.st_ino != expected->st_ino))) {
        close(fd);
        return 0;
    }
    LeanSha256Ctx hash;
    lean_sha256_init(&hash);
    for (;;) {
        unsigned char data[65536];
        ssize_t count = read(fd, data, sizeof(data));
        if (count > 0) lean_sha256_update(&hash, data, (size_t)count);
        else if (count == 0) break;
        else if (errno != EINTR) {
            close(fd);
            return 0;
        }
    }
    if (close(fd) != 0) return 0;
    unsigned char digest[32];
    char hex[65];
    lean_sha256_final(&hash, digest);
    lean_hex_digest(digest, hex);
    memcpy(output, hex, 64);
    return 1;
}
#endif

// Registry verification has already classified the entry as a regular file.
// Keep the checked resolver's portable reader for unsupported host adapters.
uint32_t zdev_payload_file_hash(uint8_t *path, uintptr_t length, uint8_t output[64]) {
#if defined(_WIN32) || defined(__APPLE__)
    return zdev_proof_file_hash(path, length, output, 1);
#elif defined(__linux__)
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 2;
    return linux_hash_regular_file(name, O_NOFOLLOW, NULL, output);
#else
    (void)path; (void)length; (void)output;
    return 2;
#endif
}

typedef struct {
    char *rel;
    char *resolved;
    char hex[65];
} LeanScanItem;

typedef struct {
    LeanScanItem *items;
    size_t count, cap;
} LeanScanList;

static int lean_scan_push(LeanScanList *list, const char *rel) {
    if (list->count == list->cap) {
        size_t ncap = list->cap ? list->cap * 2 : 256;
        LeanScanItem *nitems = realloc(list->items, ncap * sizeof(*nitems));
        if (!nitems) return 0;
        list->items = nitems;
        list->cap = ncap;
    }
    char *copy = malloc(strlen(rel) + 1);
    if (!copy) return 0;
    strcpy(copy, rel);
    list->items[list->count].rel = copy;
    list->items[list->count].resolved = NULL;
    list->items[list->count].hex[0] = '\0';
    list->count += 1;
    return 1;
}

static void lean_scan_free(LeanScanList *list) {
    for (size_t i = 0; i < list->count; ++i) {
        free(list->items[i].rel);
        free(list->items[i].resolved);
    }
    free(list->items);
    list->items = NULL;
    list->count = 0;
    list->cap = 0;
}

static int lean_scan_cmp(const void *a, const void *b) {
    const LeanScanItem *x = (const LeanScanItem *)a;
    const LeanScanItem *y = (const LeanScanItem *)b;
    return strcmp(x->rel, y->rel);
}

static int lean_scan_collect(const char *root, const char *rel, int mode, int depth, LeanScanList *list) {
    // mode: 0=executables (non-rec), 1=shared libs (non-rec), 2=modules (rec)
    if (depth > 30) return 0;
    char dir_utf8[PATH_CAPACITY];
    int dn = snprintf(dir_utf8, sizeof(dir_utf8), "%s/%s", root, rel);
    if (dn <= 0 || (size_t)dn >= sizeof(dir_utf8)) return 0;
#ifdef _WIN32
    wchar_t wdir[PATH_CAPACITY];
    if (!windows_path((uint8_t *)dir_utf8, (uintptr_t)dn, wdir)) return 0;
    DWORD dir_attrs = GetFileAttributesW(wdir);
    if (dir_attrs == INVALID_FILE_ATTRIBUTES || (dir_attrs & FILE_ATTRIBUTE_REPARSE_POINT) ||
        !(dir_attrs & FILE_ATTRIBUTE_DIRECTORY)) return 0;
    wchar_t pattern[PATH_CAPACITY];
    size_t wlen = wcslen(wdir);
    if (wlen + 3 >= PATH_CAPACITY) return 0;
    memcpy(pattern, wdir, wlen * sizeof(wchar_t));
    if (wlen > 0 && pattern[wlen - 1] != L'\\') pattern[wlen++] = L'\\';
    pattern[wlen++] = L'*';
    pattern[wlen] = L'\0';
    WIN32_FIND_DATAW fd;
    HANDLE find = FindFirstFileW(pattern, &fd);
    if (find == INVALID_HANDLE_VALUE) return GetLastError() == ERROR_FILE_NOT_FOUND ? 1 : 0;
    int ok = 1;
    do {
        if (wcscmp(fd.cFileName, L".") == 0 || wcscmp(fd.cFileName, L"..") == 0) continue;
        char name[PATH_CAPACITY];
        int nlen = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, fd.cFileName, -1, name, sizeof(name), NULL, NULL);
        if (nlen <= 1) { ok = 0; break; }
        char child[PATH_CAPACITY];
        int cn = snprintf(child, sizeof(child), "%s/%s", rel, name);
        if (cn <= 0 || (size_t)cn >= sizeof(child)) { ok = 0; break; }
        int is_dir = (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        int is_reparse = (fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
        if (is_dir) {
            if (mode == 2) {
                if (is_reparse) { ok = 0; break; }
                if (!lean_scan_collect(root, child, mode, depth + 1, list)) { ok = 0; break; }
            }
            continue;
        }
        int want = (mode == 0) || lean_is_shared_name(name) || (mode == 2 && lean_is_module_name(name));
        if (want) {
            if (is_reparse || (fd.dwFileAttributes & FILE_ATTRIBUTE_DEVICE)) { ok = 0; break; }
            if (!lean_scan_push(list, child)) { ok = 0; break; }
        }
    } while (FindNextFileW(find, &fd));
    FindClose(find);
    return ok;
#else
    struct stat dst;
    if (lstat(dir_utf8, &dst) != 0 || !S_ISDIR(dst.st_mode)) return 0;
    DIR *dir = opendir(dir_utf8);
    if (!dir) return 0;
    int ok = 1;
    struct dirent *ent;
    while ((ent = readdir(dir)) != NULL) {
        const char *name = ent->d_name;
        if (strcmp(name, ".") == 0 || strcmp(name, "..") == 0) continue;
        char child[PATH_CAPACITY], full[PATH_CAPACITY];
        int cn = snprintf(child, sizeof(child), "%s/%s", rel, name);
        int fn = snprintf(full, sizeof(full), "%s/%s", root, child);
        if (cn <= 0 || (size_t)cn >= sizeof(child) || fn <= 0 || (size_t)fn >= sizeof(full)) { ok = 0; break; }
        struct stat st;
        if (lstat(full, &st) != 0) { ok = 0; break; }
        if (S_ISDIR(st.st_mode)) {
            if (mode == 2 && !lean_scan_collect(root, child, mode, depth + 1, list)) { ok = 0; break; }
            continue;
        }
        if (S_ISLNK(st.st_mode) && mode == 2) {
            struct stat tst;
            if (stat(full, &tst) == 0 && S_ISDIR(tst.st_mode)) { ok = 0; break; }
        }
        int want = (mode == 0) || lean_is_shared_name(name) || (mode == 2 && lean_is_module_name(name));
        if (want) {
            // Linux distributions ship shared-library aliases in lib/. The hash
            // worker checks containment and records the resolved path for revalidation.
            if (mode == 1 && S_ISLNK(st.st_mode) && stat(full, &st) != 0) { ok = 0; break; }
            if (!S_ISREG(st.st_mode)) { ok = 0; break; }
            if (!lean_scan_push(list, child)) { ok = 0; break; }
        }
    }
    closedir(dir);
    return ok;
#endif
}

typedef struct {
    const char *root;
    const char *canon_root;
    size_t canon_root_len;
    LeanScanItem *items;
    size_t count;
#ifdef _WIN32
    volatile LONG next;
    volatile LONG failed;
#else
    size_t next;
    int failed;
#endif
} LeanHashCtx;

static void lean_hash_worker_run(LeanHashCtx *ctx) {
    enum { BUF_SZ = 131072 };
    unsigned char *buf = malloc(BUF_SZ);
    if (!buf) {
#ifdef _WIN32
        InterlockedExchange(&ctx->failed, 1);
#else
        __atomic_store_n(&ctx->failed, 1, __ATOMIC_RELEASE);
#endif
        return;
    }
#ifdef _WIN32
    BCRYPT_ALG_HANDLE provider = NULL;
    if (BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0) {
        free(buf);
        InterlockedExchange(&ctx->failed, 1);
        return;
    }
#endif
    for (;;) {
#ifdef _WIN32
        if (ctx->failed) break;
        LONG raw = InterlockedIncrement(&ctx->next) - 1;
        if (raw < 0 || (size_t)raw >= ctx->count) break;
        size_t idx = (size_t)raw;
#else
        if (__atomic_load_n(&ctx->failed, __ATOMIC_ACQUIRE)) break;
        size_t idx = __atomic_fetch_add(&ctx->next, 1, __ATOMIC_RELAXED);
        if (idx >= ctx->count) break;
#endif
        LeanScanItem *item = &ctx->items[idx];
        char full[PATH_CAPACITY];
        int fn = snprintf(full, sizeof(full), "%s/%s", ctx->root, item->rel);
        if (fn <= 0 || (size_t)fn >= sizeof(full)) goto fail;
#ifdef _WIN32
        wchar_t wfull[PATH_CAPACITY], wresolved[PATH_CAPACITY];
        if (!windows_path((uint8_t *)full, (uintptr_t)fn, wfull)) goto fail;
        HANDLE hf = CreateFileW(wfull, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            NULL, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, NULL);
        if (hf == INVALID_HANDLE_VALUE) goto fail;
        DWORD rcount = GetFinalPathNameByHandleW(hf, wresolved, PATH_CAPACITY, FILE_NAME_NORMALIZED);
        if (rcount < 4 || rcount >= PATH_CAPACITY) { CloseHandle(hf); goto fail; }
        const wchar_t *start = wresolved + 4;
        if (wcsncmp(wresolved, L"\\\\?\\UNC\\", 8) == 0) {
            wresolved[6] = L'\\';
            start = wresolved + 6;
        }
        for (wchar_t *p = wresolved; *p; ++p) if (*p == L'\\') *p = L'/';
        char resolved[PATH_CAPACITY];
        int rlen = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, start, (int)wcslen(start),
            resolved, (int)sizeof(resolved) - 1, NULL, NULL);
        if (rlen <= 0) { CloseHandle(hf); goto fail; }
        resolved[rlen] = '\0';
        if ((size_t)rlen < ctx->canon_root_len ||
            strncmp(resolved, ctx->canon_root, ctx->canon_root_len) != 0) {
            CloseHandle(hf);
            goto fail;
        }
        BCRYPT_HASH_HANDLE hash = NULL;
        int ok = 0;
        unsigned char digest[32];
        if (BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) >= 0) {
            ok = 1;
            DWORD nread = 0;
            BOOL rf;
            while ((rf = ReadFile(hf, buf, BUF_SZ, &nread, NULL)) && nread > 0) {
                if (BCryptHashData(hash, buf, nread, 0) < 0) { ok = 0; break; }
            }
            if (!rf) ok = 0;
            if (ok && BCryptFinishHash(hash, digest, sizeof(digest), 0) < 0) ok = 0;
            BCryptDestroyHash(hash);
        }
        CloseHandle(hf);
        if (!ok) goto fail;
#else
        char *resolved = realpath(full, NULL);
        if (!resolved) goto fail;
        size_t rlen = strlen(resolved);
        if (rlen < ctx->canon_root_len || strncmp(resolved, ctx->canon_root, ctx->canon_root_len) != 0) {
            free(resolved);
            goto fail;
        }
        int fd = open(resolved, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
        if (fd < 0) { free(resolved); goto fail; }
        struct stat opened;
        if (fstat(fd, &opened) != 0 || !S_ISREG(opened.st_mode)) {
            close(fd);
            free(resolved);
            goto fail;
        }
        unsigned char digest[32];
        int ok = 1;
#ifdef __APPLE__
        CC_SHA256_CTX hctx;
        ok = CC_SHA256_Init(&hctx);
        for (;;) {
            ssize_t n = read(fd, buf, BUF_SZ);
            if (n > 0) { if (!CC_SHA256_Update(&hctx, buf, (CC_LONG)n)) { ok = 0; break; } }
            else if (n == 0) break;
            else if (errno != EINTR) { ok = 0; break; }
        }
        ok = ok && CC_SHA256_Final(digest, &hctx);
#else
        LeanSha256Ctx hctx;
        lean_sha256_init(&hctx);
        for (;;) {
            ssize_t n = read(fd, buf, BUF_SZ);
            if (n > 0) lean_sha256_update(&hctx, buf, (size_t)n);
            else if (n == 0) break;
            else if (errno != EINTR) { ok = 0; break; }
        }
        if (ok) lean_sha256_final(&hctx, digest);
#endif
        close(fd);
        if (!ok) { free(resolved); goto fail; }
#endif
        item->resolved = malloc(rlen + 1);
        if (!item->resolved) {
#ifndef _WIN32
            free(resolved);
#endif
            goto fail;
        }
        memcpy(item->resolved, resolved, rlen + 1);
#ifndef _WIN32
        free(resolved);
#endif
        lean_hex_digest(digest, item->hex);
        continue;
    fail:
#ifdef _WIN32
        InterlockedExchange(&ctx->failed, 1);
#else
        __atomic_store_n(&ctx->failed, 1, __ATOMIC_RELEASE);
#endif
        break;
    }
#ifdef _WIN32
    BCryptCloseAlgorithmProvider(provider, 0);
#endif
    free(buf);
}

#ifdef _WIN32
static DWORD WINAPI lean_hash_thread_proc(LPVOID param) {
    lean_hash_worker_run((LeanHashCtx *)param);
    return 0;
}
#else
static void *lean_hash_thread_proc(void *param) {
    lean_hash_worker_run((LeanHashCtx *)param);
    return NULL;
}
#endif

uint32_t zdev_process_id(void) {
#ifdef _WIN32
    return (uint32_t)GetCurrentProcessId();
#else
    return (uint32_t)getpid();
#endif
}

// Returns 1 on success, 2 if out_cap is too small, 0 on error.
// Writes little-endian uint64_t[2] = {written_bytes, file_count} to meta_out.
uint32_t zdev_lean_scan_install(uint8_t *root_ptr, uintptr_t root_len,
                                uint8_t *out_ptr, uintptr_t out_cap,
                                uint8_t *meta_out) {
    if (!root_ptr || !root_len || root_len >= PATH_CAPACITY || !meta_out) return 0;
    memset(meta_out, 0, 16);
    char root[PATH_CAPACITY];
    memcpy(root, root_ptr, root_len);
    root[root_len] = '\0';
    for (size_t i = 0; i < root_len; ++i) if (root[i] == '\\') root[i] = '/';
    while (root_len > 1 && root[root_len - 1] == '/') root[--root_len] = '\0';
    char init_path[PATH_CAPACITY];
    int in = snprintf(init_path, sizeof(init_path), "%s/lib/lean/Init.olean", root);
    if (in <= 0 || (size_t)in >= sizeof(init_path)) return 0;
    if (zdev_proof_path_kind((uint8_t *)init_path, (uintptr_t)in) != 1) return 0;

    char canon_root[PATH_CAPACITY];
    uintptr_t crlen = zdev_proof_realpath((uint8_t *)root, root_len, (uint8_t *)canon_root, sizeof(canon_root) - 2);
    if (crlen == 0) return 0;
    canon_root[crlen] = '\0';
    if (canon_root[crlen - 1] != '/') {
        canon_root[crlen++] = '/';
        canon_root[crlen] = '\0';
    }

    LeanScanList list = {0};
    if (!lean_scan_collect(root, "bin", 0, 0, &list) ||
        !lean_scan_collect(root, "lib", 1, 0, &list) ||
        !lean_scan_collect(root, "lib/lean", 2, 0, &list) ||
        list.count == 0) {
        lean_scan_free(&list);
        return 0;
    }
    qsort(list.items, list.count, sizeof(*list.items), lean_scan_cmp);

    LeanHashCtx ctx = {0};
    ctx.root = root;
    ctx.canon_root = canon_root;
    ctx.canon_root_len = (size_t)crlen;
    ctx.items = list.items;
    ctx.count = list.count;

    int threads = 1;
    if (list.count > 8) {
#ifdef _WIN32
        SYSTEM_INFO si;
        GetSystemInfo(&si);
        threads = (int)si.dwNumberOfProcessors;
#else
        long cpus = sysconf(_SC_NPROCESSORS_ONLN);
        threads = cpus > 0 ? (int)cpus : 4;
#endif
        if (threads < 1) threads = 1;
        if (threads > 16) threads = 16;
        if ((size_t)threads > list.count) threads = (int)list.count;
    }
    if (threads <= 1) {
        lean_hash_worker_run(&ctx);
    } else {
#ifdef _WIN32
        HANDLE handles[16];
        int spawned = 0;
        for (int i = 0; i < threads; ++i) {
            HANDLE h = CreateThread(NULL, 0, lean_hash_thread_proc, &ctx, 0, NULL);
            if (h) handles[spawned++] = h;
        }
        if (spawned == 0) lean_hash_worker_run(&ctx);
        else {
            WaitForMultipleObjects((DWORD)spawned, handles, TRUE, INFINITE);
            for (int i = 0; i < spawned; ++i) CloseHandle(handles[i]);
        }
#else
        pthread_t handles[16];
        int spawned = 0;
        for (int i = 0; i < threads; ++i) {
            if (pthread_create(&handles[spawned], NULL, lean_hash_thread_proc, &ctx) == 0) spawned++;
        }
        if (spawned == 0) lean_hash_worker_run(&ctx);
        else {
            for (int i = 0; i < spawned; ++i) pthread_join(handles[i], NULL);
        }
#endif
    }

    if (ctx.failed) {
        lean_scan_free(&list);
        return 0;
    }

    size_t needed = 0;
    for (size_t i = 0; i < list.count; ++i) {
        needed += strlen(list.items[i].rel) + 1 + strlen(list.items[i].resolved) + 1 + 64 + 1;
    }
    if (needed > out_cap) {
        lean_scan_free(&list);
        return 2;
    }
    size_t pos = 0;
    for (size_t i = 0; i < list.count; ++i) {
        size_t rl = strlen(list.items[i].rel);
        size_t pl = strlen(list.items[i].resolved);
        memcpy(out_ptr + pos, list.items[i].rel, rl); pos += rl;
        out_ptr[pos++] = '\t';
        memcpy(out_ptr + pos, list.items[i].resolved, pl); pos += pl;
        out_ptr[pos++] = '\t';
        memcpy(out_ptr + pos, list.items[i].hex, 64); pos += 64;
        out_ptr[pos++] = '\n';
    }
    for (int i = 0; i < 8; ++i) {
        meta_out[i] = (uint8_t)(((uint64_t)pos >> (i * 8)) & 0xffu);
        meta_out[8 + i] = (uint8_t)(((uint64_t)list.count >> (i * 8)) & 0xffu);
    }
    lean_scan_free(&list);
    return 1;
}

uintptr_t zdev_temp_dir(uint8_t *out_ptr, uintptr_t out_cap) {
    if (!out_ptr || !out_cap) return 0;
#ifdef _WIN32
    wchar_t wtmp[PATH_CAPACITY];
    DWORD n = GetTempPathW(PATH_CAPACITY, wtmp);
    if (!n || n >= PATH_CAPACITY) return 0;
    char tmp_utf8[PATH_CAPACITY];
    int ulen = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, wtmp, (int)n, tmp_utf8, sizeof(tmp_utf8) - 1, NULL, NULL);
    if (ulen <= 0) return 0;
    tmp_utf8[ulen] = '\0';
    uintptr_t rlen = zdev_proof_realpath((uint8_t *)tmp_utf8, (uintptr_t)ulen, out_ptr, out_cap);
    if (rlen == 0) {
        for (int i = 0; i < ulen; ++i) if (tmp_utf8[i] == '\\') tmp_utf8[i] = '/';
        while (ulen > 1 && tmp_utf8[ulen - 1] == '/') ulen--;
        if ((uintptr_t)ulen > out_cap) return 0;
        memcpy(out_ptr, tmp_utf8, (size_t)ulen);
        return (uintptr_t)ulen;
    }
    while (rlen > 1 && out_ptr[rlen - 1] == '/') rlen--;
    return rlen;
#else
    const char *env = getenv("TMPDIR");
    const char *src = (env && env[0]) ? env : "/tmp";
    uintptr_t rlen = zdev_proof_realpath((uint8_t *)src, strlen(src), out_ptr, out_cap);
    if (rlen == 0) {
        size_t slen = strlen(src);
        if (slen > out_cap) return 0;
        memcpy(out_ptr, src, slen);
        rlen = (uintptr_t)slen;
    }
    while (rlen > 1 && out_ptr[rlen - 1] == '/') rlen--;
    return rlen;
#endif
}

#ifndef _WIN32
uint32_t zdev_set_env(const uint8_t *name, uintptr_t name_len, const uint8_t *value, uintptr_t value_len) {
    if (!name || name_len == 0 || name_len > 255 ||
        memchr(name, 0, name_len) != NULL || memchr(name, '=', name_len) != NULL) {
        return 0u;
    }
    if (value_len > 0 && (!value || memchr(value, 0, value_len) != NULL)) {
        return 0u;
    }
    char cname[256];
    memcpy(cname, name, name_len);
    cname[name_len] = '\0';
    if (value_len == 0) {
        return setenv(cname, "", 1) == 0 ? 1u : 0u;
    }
    if (value_len == SIZE_MAX) {
        return 0u;
    }
    char *cvalue = (char *)malloc(value_len + 1);
    if (!cvalue) {
        return 0u;
    }
    memcpy(cvalue, value, value_len);
    cvalue[value_len] = '\0';
    int ok = setenv(cname, cvalue, 1) == 0;
    free(cvalue);
    return ok ? 1u : 0u;
}
#endif

uint32_t zdev_copy_mode(const uint8_t *src, uintptr_t src_len, const uint8_t *dst, uintptr_t dst_len) {
#ifdef _WIN32
    (void)src; (void)src_len; (void)dst; (void)dst_len;
    return 1u;
#else
    if (!src || !dst || src_len == 0 || src_len >= PATH_CAPACITY || dst_len == 0 || dst_len >= PATH_CAPACITY ||
        memchr(src, 0, src_len) != NULL || memchr(dst, 0, dst_len) != NULL) {
        return 0u;
    }
    char csrc[PATH_CAPACITY], cdst[PATH_CAPACITY];
    memcpy(csrc, src, src_len);
    csrc[src_len] = '\0';
    memcpy(cdst, dst, dst_len);
    cdst[dst_len] = '\0';
    struct stat st;
    if (stat(csrc, &st) != 0) return 0u;
    return chmod(cdst, st.st_mode & 0777) == 0 ? 1u : 0u;
#endif
}

int32_t zdev_posix_stat_stamp(const uint8_t *path, uintptr_t len, uint32_t follow_symlink, uint8_t *out_fields) {
    if (!out_fields) return -1;
    uint64_t fields[9];
    memset(fields, 0, sizeof(fields));
#ifdef _WIN32
    (void)path; (void)len; (void)follow_symlink;
    memcpy(out_fields, fields, sizeof(fields));
    return -1;
#else
    if (!path || len == 0 || len >= PATH_CAPACITY || memchr(path, 0, len) != NULL) {
        memcpy(out_fields, fields, sizeof(fields));
        return -1;
    }
    char cname[PATH_CAPACITY];
    memcpy(cname, path, len);
    cname[len] = '\0';
    struct stat st;
    int rc = follow_symlink ? stat(cname, &st) : lstat(cname, &st);
    if (rc != 0) {
        memcpy(out_fields, fields, sizeof(fields));
        if (errno == ENOENT || errno == ENOTDIR) return 0;
        return -1;
    }
    fields[0] = (uint64_t)st.st_dev;
    fields[1] = (uint64_t)st.st_ino;
    fields[2] = (uint64_t)st.st_mode;
    fields[3] = (uint64_t)st.st_size;
#ifdef __APPLE__
    fields[4] = (uint64_t)st.st_mtimespec.tv_sec;
    fields[5] = (uint64_t)st.st_mtimespec.tv_nsec;
    fields[6] = (uint64_t)st.st_ctimespec.tv_sec;
    fields[7] = (uint64_t)st.st_ctimespec.tv_nsec;
#else
    fields[4] = (uint64_t)st.st_mtim.tv_sec;
    fields[5] = (uint64_t)st.st_mtim.tv_nsec;
    fields[6] = (uint64_t)st.st_ctim.tv_sec;
    fields[7] = (uint64_t)st.st_ctim.tv_nsec;
#endif
    fields[8] = (uint64_t)st.st_nlink;
    memcpy(out_fields, fields, sizeof(fields));
    if (S_ISREG(st.st_mode)) return 1;
    if (S_ISDIR(st.st_mode)) return 2;
    return 3;
#endif
}

uintptr_t zdev_posix_canonical_path(const uint8_t *path, uintptr_t len, uint8_t *out, uintptr_t cap) {
#ifdef _WIN32
    (void)path; (void)len; (void)out; (void)cap;
    return 0;
#else
    if (!path || !out || len == 0 || len >= PATH_CAPACITY || memchr(path, 0, len) != NULL) return 0;
    char cname[PATH_CAPACITY];
    memcpy(cname, path, len);
    cname[len] = '\0';
    char *resolved = realpath(cname, NULL);
    if (!resolved) return 0;
    size_t rlen = strlen(resolved);
    if (rlen > cap) {
        free(resolved);
        return 0;
    }
    memcpy(out, resolved, rlen);
    free(resolved);
    return (uintptr_t)rlen;
#endif
}

uint32_t zdev_has_forbidden_apple_env(void) {
#ifdef __APPLE__
    char ***envp = _NSGetEnviron();
    if (!envp || !*envp) return 0u;
    static const char *const prefixes[] = { "CCC_", "CLANG_", "DYLD_", "LD_", "RC_", "XCODE_", "XCRUN_" };
    static const char *const exacts[] = { "CLANGCFG", "TOOLCHAINS", "COMPILER_PATH", "GCC_EXEC_PREFIX" };
    for (char **p = *envp; *p != NULL; ++p) {
        const char *entry = *p;
        const char *eq = strchr(entry, '=');
        if (!eq || eq[1] == '\0') continue;
        size_t nlen = (size_t)(eq - entry);
        for (size_t i = 0; i < sizeof(prefixes) / sizeof(prefixes[0]); ++i) {
            size_t plen = strlen(prefixes[i]);
            if (nlen >= plen && memcmp(entry, prefixes[i], plen) == 0) return 1u;
        }
        for (size_t i = 0; i < sizeof(exacts) / sizeof(exacts[0]); ++i) {
            size_t elen = strlen(exacts[i]);
            if (nlen == elen && memcmp(entry, exacts[i], elen) == 0) return 1u;
        }
    }
    return 0u;
#else
    return 0u;
#endif
}
