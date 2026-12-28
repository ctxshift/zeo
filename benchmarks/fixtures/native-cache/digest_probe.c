#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>
#include <bcrypt.h>

static uint32_t opens;
static uint32_t provider_attempts;
static uint32_t consumed;
static const wchar_t *replacement_image;

static int fault_is(const char *name) {
    char mode[32];
    DWORD length = GetEnvironmentVariableA("ZEO_DIGEST_TEST_FAULT", mode, sizeof(mode));
    return length != 0 && length < sizeof(mode) && strcmp(mode, name) == 0;
}

static HANDLE WINAPI probe_open(LPCWSTR path, DWORD access, DWORD share,
    LPSECURITY_ATTRIBUTES security, DWORD creation, DWORD flags, HANDLE template_file) {
    ++opens;
    if (fault_is("open")) {
        SetLastError(ERROR_ACCESS_DENIED);
        return INVALID_HANDLE_VALUE;
    }
    return CreateFileW(replacement_image ? replacement_image : path, access, share, security, creation, flags, template_file);
}

static size_t probe_read(void *target, size_t size, size_t count, FILE *file) {
    size_t read = fread(target, size, count, file);
    if (read && !consumed && fault_is("read")) {
        consumed = 1;
        return 0;
    }
    return read;
}

static int probe_error(FILE *file) {
    return consumed || ferror(file);
}

static int probe_close(FILE *file) {
    int result = fclose(file);
    return fault_is("close") ? EOF : result;
}

static NTSTATUS WINAPI probe_provider(BCRYPT_ALG_HANDLE *provider, LPCWSTR algorithm,
    LPCWSTR implementation, ULONG flags) {
    ++provider_attempts;
    if (fault_is("unavailable")) return (NTSTATUS)-1;
    return BCryptOpenAlgorithmProvider(provider, algorithm, implementation, flags);
}

// Compile the definitions against the prototypes emitted for Zeo RawPointer.
#ifdef _MSC_VER
#pragma warning(error : 4028)
#endif
uint32_t zdev_published_source_open(uint8_t *path, uintptr_t length, uint8_t *handle, uint8_t *size);
uint32_t zdev_published_source_read(uint8_t *handle, uint8_t *bytes, uintptr_t capacity, uint8_t *count);
void zdev_published_source_close(uint8_t *handle);
void zdev_sha256_bytes(uint8_t *input, uintptr_t length, uint8_t *output);
uint32_t zdev_payload_file_hash(uint8_t *path, uintptr_t length, uint8_t *output);

#define CreateFileW probe_open
#define fread probe_read
#define ferror probe_error
#define fclose probe_close
#define BCryptOpenAlgorithmProvider probe_provider
#include "payload_path.c"
#undef CreateFileW
#undef fread
#undef ferror
#undef fclose
#undef BCryptOpenAlgorithmProvider

uint32_t zdev_digest_probe_opens(void) { return opens; }
uint32_t zdev_digest_probe_provider_attempts(void) { return provider_attempts; }
uint32_t zdev_digest_probe_consumed(void) { return consumed; }

int32_t zdev_digest_probe_running_image(const uint8_t *path, uintptr_t length) {
    wchar_t replacement[PATH_CAPACITY];
    uint8_t digest[64], invalid[64];
    if (!windows_path(path, length, replacement) || !zdev_running_image_hash(digest)) return 16;
    replacement_image = replacement;
    uint32_t accepted = zdev_running_image_hash(invalid);
    replacement_image = NULL;
    if (accepted) return 17;
    return printf("%.*s\n", (int)sizeof(digest), (const char *)digest) < 0 ? 18 : 0;
}

int32_t zdev_digest_probe_pipe(void) {
    wchar_t name[100];
    uint8_t path[100], digest[64];
    if (swprintf(name, 100, L"\\\\.\\pipe\\zeo-digest-probe-%lu", GetCurrentProcessId()) < 0) return 10;
    int length = WideCharToMultiByte(CP_UTF8, 0, name, -1, (char *)path, sizeof(path), NULL, NULL);
    if (length <= 1) return 11;
    HANDLE pipe = CreateNamedPipeW(name, PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                                   PIPE_TYPE_BYTE | PIPE_WAIT, 1, 16, 16, 2000, NULL);
    if (pipe == INVALID_HANDLE_VALUE) return 12;
    if (zdev_proof_file_hash(path, length - 1, digest, 1) != 2 || opens != 0) {
        CloseHandle(pipe);
        return 13;
    }
    HANDLE reader = CreateFileW(name, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    if (reader == INVALID_HANDLE_VALUE) {
        CloseHandle(pipe);
        return 14;
    }
    DWORD count;
    char bytes[4];
    int ok = (ConnectNamedPipe(pipe, NULL) || GetLastError() == ERROR_PIPE_CONNECTED)
        && WriteFile(pipe, "once", 4, &count, NULL) && count == 4
        && ReadFile(reader, bytes, sizeof(bytes), &count, NULL) && count == 4
        && memcmp(bytes, "once", 4) == 0;
    CloseHandle(reader);
    CloseHandle(pipe);
    return ok ? 0 : 15;
}
