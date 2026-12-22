#ifndef _WIN32
#define _XOPEN_SOURCE 700
#endif

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <wchar.h>
#include <windows.h>
#else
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
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS,
                                    (const char *)path, (int)length, name, PATH_CAPACITY - 1);
    if (units <= 0) return 0;
    name[units] = L'\0';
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
