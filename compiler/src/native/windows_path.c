#include <stdint.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>

enum {
    // Match the driver's UTF-8 argument capacity and the Win32 wide path limit.
    ARGUMENT_CAPACITY = 4096,
    WIDE_PATH_CAPACITY = 32768,
};

enum {
    ZDEV_OPENED = 0,
    ZDEV_MISSING = 1,
    ZDEV_INVALID_PATH = 2,
    ZDEV_NOT_A_FILE = 3,
    ZDEV_READ_FAILED = 4,
};

static int namespaced_path(const wchar_t *path) {
    return wcsncmp(path, L"\\\\?\\", 4) == 0 || wcsncmp(path, L"\\\\.\\", 4) == 0;
}

static int path_for_open(const wchar_t *input, wchar_t *absolute) {
    DWORD length = GetFullPathNameW(input, WIDE_PATH_CAPACITY, absolute, NULL);
    if (length == 0 || length >= WIDE_PATH_CAPACITY) {
        return 0;
    }
    // Use the resolved spelling even when normalizing dot segments shortened it.
    if (length < MAX_PATH || namespaced_path(absolute)) {
        return 1;
    }
    size_t skip = 0;
    const wchar_t *prefix = L"\\\\?\\";
    if (wcsncmp(absolute, L"\\\\", 2) == 0) {
        skip = 2;
        prefix = L"\\\\?\\UNC\\";
    }
    size_t prefix_length = wcslen(prefix);
    size_t tail = length - skip + 1;
    if (tail > WIDE_PATH_CAPACITY - prefix_length) {
        return 0;
    }
    wmemmove(absolute + prefix_length, absolute + skip, tail);
    wmemcpy(absolute, prefix, prefix_length);
    return 1;
}

static uint32_t open_error(DWORD error) {
    return error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND
        ? ZDEV_MISSING : ZDEV_READ_FAILED;
}

uint32_t zdev_windows_open(uint8_t *path, uintptr_t length, uint8_t *out_handle, uint8_t *out_size) {
    if (length == 0 || length > ARGUMENT_CAPACITY || memchr(path, 0, length) != NULL) {
        return ZDEV_INVALID_PATH;
    }
    wchar_t input[ARGUMENT_CAPACITY + 1];
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)path,
                                    (int)length, input, ARGUMENT_CAPACITY);
    if (units == 0) {
        return ZDEV_INVALID_PATH;
    }
    input[units] = L'\0';

    wchar_t absolute[WIDE_PATH_CAPACITY];
    const wchar_t *disk_path = input;
    if (!namespaced_path(input)) {
        if (!path_for_open(input, absolute)) {
            return ZDEV_INVALID_PATH;
        }
        disk_path = absolute;
    }

    // Check attributes before opening so directories and device paths do not enter the reader.
    DWORD attributes = GetFileAttributesW(disk_path);
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        return open_error(GetLastError());
    }
    if (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_DEVICE)) {
        return ZDEV_NOT_A_FILE;
    }
    DWORD sharing = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    HANDLE handle = CreateFileW(disk_path, GENERIC_READ, sharing,
                                NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (handle == INVALID_HANDLE_VALUE) {
        return open_error(GetLastError());
    }
    if (GetFileType(handle) != FILE_TYPE_DISK) {
        CloseHandle(handle);
        return ZDEV_NOT_A_FILE;
    }
    LARGE_INTEGER size;
    if (!GetFileSizeEx(handle, &size) || size.QuadPart < 0) {
        CloseHandle(handle);
        return ZDEV_READ_FAILED;
    }
    uint8_t *opened = (uint8_t *)handle;
    uint64_t extent = (uint64_t)size.QuadPart;
    memcpy(out_handle, &opened, sizeof(opened));
    memcpy(out_size, &extent, sizeof(extent));
    return ZDEV_OPENED;
}

uint32_t zdev_windows_read(uint8_t *handle, uint8_t *output, uintptr_t capacity, uint8_t *out_count) {
    uintptr_t length = 0;
    while (length < capacity) {
        uintptr_t remaining = capacity - length;
        DWORD request = remaining > MAXDWORD ? MAXDWORD : (DWORD)remaining;
        DWORD count = 0;
        if (!ReadFile((HANDLE)handle, output + length, request, &count, NULL)) {
            DWORD error = GetLastError();
            if (error == ERROR_HANDLE_EOF) {
                break;
            }
            return error;
        }
        if (count == 0) {
            break;
        }
        length += count;
    }
    memcpy(out_count, &length, sizeof(length));
    return 0;
}

int32_t zdev_windows_close(uint8_t *handle) {
    return CloseHandle((HANDLE)handle);
}

uint32_t zdev_set_env(const uint8_t *name, uintptr_t name_len, const uint8_t *value, uintptr_t value_len) {
    if (name_len == 0 || name_len > 255 || memchr(name, 0, name_len) != NULL) {
        return 0;
    }
    if (value_len > 0 && memchr(value, 0, value_len) != NULL) {
        return 0;
    }
    wchar_t wname[256];
    int name_units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)name, (int)name_len, wname, 255);
    if (name_units == 0) {
        return 0;
    }
    wname[name_units] = L'\0';
    if (value_len == 0) {
        return SetEnvironmentVariableW(wname, L"") ? 1u : 0u;
    }
    int needed = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)value, (int)value_len, NULL, 0);
    if (needed <= 0) {
        return 0;
    }
    wchar_t *wvalue = (wchar_t *)HeapAlloc(GetProcessHeap(), 0, ((size_t)needed + 1) * sizeof(wchar_t));
    if (wvalue == NULL) {
        return 0;
    }
    int written = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)value, (int)value_len, wvalue, needed);
    if (written != needed) {
        HeapFree(GetProcessHeap(), 0, wvalue);
        return 0;
    }
    wvalue[written] = L'\0';
    BOOL ok = SetEnvironmentVariableW(wname, wvalue);
    HeapFree(GetProcessHeap(), 0, wvalue);
    return ok ? 1u : 0u;
}
