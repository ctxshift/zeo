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
#include <sys/stat.h>
#endif

// Match the hosted Std path adapter's UTF-8 limit.
enum { PATH_CAPACITY = 4096 };

uint32_t zdev_payload_is_regular_entry(uint8_t *path, uintptr_t length) {
    if (length == 0 || length >= PATH_CAPACITY || memchr(path, 0, length)) {
        return 0;
    }
#ifdef _WIN32
    wchar_t name[PATH_CAPACITY];
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS,
                                    (const char *)path, (int)length, name, PATH_CAPACITY - 1);
    if (units <= 0) {
        return 0;
    }
    name[units] = L'\0';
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
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS,
                                    (const char *)path, (int)length, name, PATH_CAPACITY - 1);
    if (units <= 0) return 0;
    name[units] = L'\0';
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
