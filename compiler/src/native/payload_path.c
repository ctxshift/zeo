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
#include <wchar.h>
#include <windows.h>
#else
#include <fcntl.h>
#include <sys/file.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <unistd.h>
#endif

// Match the hosted Std path adapter's UTF-8 limit.
enum { PATH_CAPACITY = 4096 };

#ifdef _WIN32
// Construct an absolute extended-length name before using the Win32 paths.
static int windows_path(uint8_t *path, uintptr_t length, wchar_t output[PATH_CAPACITY]) {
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
static int format_path(uint8_t *path, uintptr_t length, char output[PATH_CAPACITY]) {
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
    wchar_t *source = GetEnvironmentStringsW();
    if (!source) return NULL;
    size_t size = 0;
    for (wchar_t *p = source; *p; p += wcslen(p) + 1) size += wcslen(p) + 1;
    wchar_t *result = calloc(size + wcslen(stage) + 12, sizeof(*result));
    if (result) {
        wchar_t *out = result;
        for (wchar_t *p = source; *p; p += wcslen(p) + 1) {
            if (_wcsnicmp(p, L"LEAN", 4) == 0) continue;
            size_t len = wcslen(p) + 1;
            memcpy(out, p, len * sizeof(*out));
            out += len;
        }
        wcscpy(out, L"LEAN_PATH=");
        wcscpy(out + 10, stage);
    }
    FreeEnvironmentStringsW(source);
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
                                           uint32_t lean, ProcessTail *capture) {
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
    char *isolated = NULL;
    if (lean) {
        size_t size = 0, used = 0;
        while (environ[size]) ++size;
        environment = calloc(size + 2, sizeof(*environment));
        isolated = malloc(strlen(cwd) + 11);
        if (!environment || !isolated) {
            free(environment);
            free(isolated);
            close(in); close(out); close(err);
            close_capture(capture);
            return failed;
        }
        for (size_t i = 0; i < size; ++i) {
            if (strncasecmp(environ[i], "LEAN", 4) != 0) environment[used++] = environ[i];
        }
        strcpy(isolated, "LEAN_PATH=");
        strcpy(isolated + 10, cwd);
        environment[used] = isolated;
    }
    args[3] = args[0];
    pid_t child = fork();
    if (child == 0) {
        if (dup2(in, STDIN_FILENO) < 0 || dup2(out, STDOUT_FILENO) < 0 ||
            dup2(err, STDERR_FILENO) < 0 || chdir(cwd)) _exit(127);
        execve(exe, args + 3, environment);
        _exit(127);
    }
    if (lean) free(environment);
    free(isolated);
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
    const NativeProcessOutcome outcome = run_redirected(packed, size, timeout_ms, lean, NULL);
    if (outcome.kind == PROCESS_EXITED) return (int32_t)outcome.code;
    return outcome.kind == PROCESS_TIMEOUT ? -2 : -1;
}

typedef struct {
    int64_t code;
    int32_t kind;
    uintptr_t stdout_size, stderr_size;
    int32_t stdout_truncated, stderr_truncated;
} NativeTestOutcome;

NativeTestOutcome zdev_run_test_case(uint8_t *packed, uintptr_t size,
                                    uint8_t *stdout_bytes, uint8_t *stderr_bytes, uintptr_t limit) {
    if (!limit) return (NativeTestOutcome){.kind = PROCESS_FAILED};
    ProcessTail tails[2] = {{.bytes = stdout_bytes, .limit = limit}, {.bytes = stderr_bytes, .limit = limit}};
#ifdef _WIN32
    tails[0].input = tails[1].input = INVALID_HANDLE_VALUE;
#else
    tails[0].input = tails[1].input = -1;
#endif
    const NativeProcessOutcome outcome = run_redirected(packed, size, UINT32_MAX, 0, tails);
    return (NativeTestOutcome){outcome.code, outcome.kind, tails[0].size, tails[1].size,
                               tails[0].truncated, tails[1].truncated};
}


#ifdef _WIN32
#include <bcrypt.h>
#pragma comment(lib, "bcrypt.lib")
#elif defined(__APPLE__)
#include <CommonCrypto/CommonDigest.h>
#endif

// Use the host digest provider when available for the bundled Lean libraries.
uint32_t zdev_proof_file_hash(uint8_t *path, uintptr_t length, uint8_t *output) {
#if defined(_WIN32) || defined(__APPLE__)
    unsigned char data[65536], digest[32];
    size_t count;
    int ok = 0;
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    if (!windows_path(path, length, name)) return 0;
    FILE *file = _wfopen(name, L"rb");
    if (!file) return 0;
    BCRYPT_ALG_HANDLE provider = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    if (BCryptOpenAlgorithmProvider(&provider, BCRYPT_SHA256_ALGORITHM, NULL, 0) >= 0 &&
        BCryptCreateHash(provider, &hash, NULL, 0, NULL, 0, 0) >= 0) {
        ok = 1;
        while ((count = fread(data, 1, sizeof(data), file)) != 0) {
            if (BCryptHashData(hash, data, (ULONG)count, 0) < 0) { ok = 0; break; }
        }
        if (BCryptFinishHash(hash, digest, sizeof(digest), 0) < 0) ok = 0;
    }
    if (hash) BCryptDestroyHash(hash);
    if (provider) BCryptCloseAlgorithmProvider(provider, 0);
#else
    char name[PATH_CAPACITY];
    if (!format_path(path, length, name)) return 0;
    FILE *file = fopen(name, "rb");
    if (!file) return 0;
    CC_SHA256_CTX hash;
    ok = CC_SHA256_Init(&hash);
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
#else
    (void)path; (void)length; (void)output;
    return 2;
#endif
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
    return (uint64_t)info.st_mtime * 1000000000ULL;
#endif
}
