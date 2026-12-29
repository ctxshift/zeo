#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>
#include <winioctl.h>

#ifdef ZEO_NATIVE_CACHE_COUNT_I
int zdev_test_count_preprocessed_files(int argc, wchar_t **argv, const wchar_t *log);
#endif

static int write_header(const wchar_t *path, int value) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"wb") != 0) return 0;
    int written = fprintf(file, "#define NESTED %d\n", value);
    return fclose(file) == 0 && written > 0;
}

static int edit_on_open(const wchar_t *trigger, const wchar_t *target, const wchar_t *replacement,
                        const wchar_t *sidecar, const wchar_t *replacement_sidecar) {
    HANDLE file = CreateFileW(trigger, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    if (file == INVALID_HANDLE_VALUE) return 125;
    OVERLAPPED lock = {0};
    lock.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    DWORD count;
    int status = 125;
    if (lock.hEvent && !DeviceIoControl(file, FSCTL_REQUEST_OPLOCK_LEVEL_1, NULL, 0, NULL, 0, &count, &lock) &&
        GetLastError() == ERROR_IO_PENDING) {
        puts("watching image");
        fflush(stdout);
        if (WaitForSingleObject(lock.hEvent, 20000) == WAIT_OBJECT_0 &&
            GetOverlappedResult(file, &lock, &count, FALSE)) {
            if (!replacement) {
                if (write_header(target, 21)) status = 0;
            } else if (!sidecar) {
                if (MoveFileExW(replacement, target, MOVEFILE_REPLACE_EXISTING)) status = 0;
            } else if (CopyFileW(replacement, target, FALSE) && CopyFileW(replacement_sidecar, sidecar, FALSE)) {
                status = 0;
            }
        } else {
            CancelIoEx(file, &lock);
            GetOverlappedResult(file, &lock, &count, TRUE);
        }
    }
    CloseHandle(file);
    if (lock.hEvent) CloseHandle(lock.hEvent);
    return status;
}

static int append_marker(const wchar_t *path, int marker) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"ab") != 0) return 0;
    int written = fputc(marker, file);
    return fclose(file) == 0 && written == marker;
}

static int wait_for_marker(const wchar_t *path) {
    const ULONGLONG deadline = GetTickCount64() + 8000;
    for (;;) {
        FILE *file = NULL;
        if (_wfopen_s(&file, path, L"rb") == 0) {
            const int byte = fgetc(file);
            fclose(file);
            if (byte != EOF) return 1;
        }
        if (GetTickCount64() >= deadline) return 0;
        Sleep(10);
    }
}

static int file_write_locked(const wchar_t *path) {
    HANDLE edit = CreateFileW(path, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (edit != INVALID_HANDLE_VALUE) {
        CloseHandle(edit);
        return 0;
    }
    return GetLastError() == ERROR_SHARING_VIOLATION;
}

static int captured_file_locked(DWORD stream) {
    wchar_t path[4096];
    const DWORD length = GetFinalPathNameByHandleW(GetStdHandle(stream), path,
                                                   sizeof(path) / sizeof(*path), FILE_NAME_NORMALIZED);
    return length && length < sizeof(path) / sizeof(*path) && file_write_locked(path);
}

static int publish_generated_peer(const wchar_t *path, const wchar_t *ready) {
    FILE *file = NULL;
    const DWORD pid = GetCurrentProcessId();
    if (_wfopen_s(&file, path, L"wb") != 0) return 0;
    const size_t written = fwrite(&pid, sizeof(pid), 1, file);
    return fclose(file) == 0 && written == 1 && wait_for_marker(ready);
}

static int wait_for_generated_peer(const wchar_t *path, const wchar_t *ready, DWORD expected) {
    const ULONGLONG deadline = GetTickCount64() + 8000;
    DWORD pid = 0;
    while (!pid) {
        FILE *file = NULL;
        if (_wfopen_s(&file, path, L"rb") == 0) {
            if (fread(&pid, sizeof(pid), 1, file) != 1) pid = 0;
            fclose(file);
        }
        if (!pid) {
            if (GetTickCount64() >= deadline) return 0;
            Sleep(10);
        }
    }
    const HANDLE peer = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!peer) return 0;
    DWORD actual = 0;
    const int success = append_marker(ready, '1') && WaitForSingleObject(peer, 8000) == WAIT_OBJECT_0 &&
        GetExitCodeProcess(peer, &actual) && actual == expected;
    CloseHandle(peer);
    return success;
}

static int wait_for_generated_input_release(void) {
    const ULONGLONG deadline = GetTickCount64() + 8000;
    do {
        // The driver's per-job snapshot guard denies write access until reap.
        // Opening an existing file without writing leaves the snapshot intact.
        HANDLE input = CreateFileW(L"1.i", GENERIC_WRITE,
                                   FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                   NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (input != INVALID_HANDLE_VALUE) {
            CloseHandle(input);
            return 1;
        }
        if (GetLastError() != ERROR_SHARING_VIOLATION) return 0;
        Sleep(10);
    } while (GetTickCount64() < deadline);
    return 0;
}

static int generated_batch_name(wchar_t name[MAX_PATH]) {
    WIN32_FIND_DATAW entry;
    HANDLE search = FindFirstFileW(L".zeo-build-*", &entry);
    if (search == INVALID_HANDLE_VALUE) return 0;
    const int found = (entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) &&
        wcscpy_s(name, MAX_PATH, entry.cFileName) == 0 &&
        !FindNextFileW(search, &entry) && GetLastError() == ERROR_NO_MORE_FILES;
    FindClose(search);
    return found;
}

static int wait_for_generated_batch_cleanup(const wchar_t *name) {
    const ULONGLONG deadline = GetTickCount64() + 8000;
    do {
        if (GetFileAttributesW(name) == INVALID_FILE_ATTRIBUTES) {
            const DWORD error = GetLastError();
            return error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND;
        }
        Sleep(10);
    } while (GetTickCount64() < deadline);
    return 0;
}

static int set_header_time(const wchar_t *path, const FILETIME *time, FILETIME *previous) {
    HANDLE file = CreateFileW(path, FILE_WRITE_ATTRIBUTES | FILE_READ_ATTRIBUTES,
                              FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    const BOOL ok = (!previous || GetFileTime(file, NULL, NULL, previous)) &&
                    SetFileTime(file, NULL, NULL, time);
    CloseHandle(file);
    return ok != 0;
}

static int change_header_time(const wchar_t *path, FILETIME *previous) {
    SYSTEMTIME local = {.wYear = 2024, .wMonth = 1, .wDay = 2, .wHour = 12};
    SYSTEMTIME utc;
    FILETIME changed;
    return path && TzSpecificLocalTimeToSystemTime(NULL, &local, &utc) &&
        SystemTimeToFileTime(&utc, &changed) && set_header_time(path, &changed, previous);
}

static int start_native_capture_holder(const wchar_t *marker) {
    wchar_t exe[4096], command[8192];
    const DWORD length = GetModuleFileNameW(NULL, exe, sizeof(exe) / sizeof(*exe));
    if (!marker || !length || length >= sizeof(exe) / sizeof(*exe) ||
        swprintf(command, sizeof(command) / sizeof(*command), L"\"%ls\" --hold-native-capture \"%ls\"", exe, marker) < 0) return 0;
    STARTUPINFOW startup = { .cb = sizeof(startup), .dwFlags = STARTF_USESTDHANDLES,
        .hStdInput = GetStdHandle(STD_INPUT_HANDLE), .hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE),
        .hStdError = GetStdHandle(STD_ERROR_HANDLE) };
    PROCESS_INFORMATION child;
    if (!CreateProcessW(exe, command, NULL, NULL, TRUE, CREATE_NO_WINDOW, NULL, NULL, &startup, &child)) return 0;
    CloseHandle(child.hThread);
    CloseHandle(child.hProcess);
    return wait_for_marker(marker);
}

static int replace_left(const wchar_t *path, wchar_t *backup, size_t capacity) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"rb") != 0) return -1;
    char data[4096];
    size_t size = fread(data, 1, sizeof(data) - 1, file);
    if (fclose(file) != 0) return -1;
    data[size] = '\0';
    if (!strstr(data, "int left(void)")) return 0;
    if (swprintf(backup, capacity, L"%ls.backend-original", path) < 0 || !CopyFileW(path, backup, TRUE)) return -1;
    if (_wfopen_s(&file, path, L"wb") != 0) return -1;
    int written = fputs("int left(void) { return 99; }\n", file);
    return fclose(file) == 0 && written >= 0 ? 1 : -1;
}

static int run_real(const wchar_t *path) {
    const wchar_t *rest = GetCommandLineW();
    if (*rest == L'"') {
        ++rest;
        while (*rest && *rest != L'"') ++rest;
        if (*rest) ++rest;
    } else {
        while (*rest && *rest != L' ' && *rest != L'\t') ++rest;
    }
    size_t size = wcslen(path) + wcslen(rest) + 3;
    wchar_t *command = calloc(size, sizeof(*command));
    if (!command) return 125;
    swprintf(command, size, L"\"%ls\"%ls", path, rest);
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    PROCESS_INFORMATION child = {0};
    BOOL created = CreateProcessW(path, command, NULL, NULL, TRUE, 0, NULL, NULL, &startup, &child);
    free(command);
    if (!created) return 125;
    DWORD status = 125;
    WaitForSingleObject(child.hProcess, INFINITE);
    GetExitCodeProcess(child.hProcess, &status);
    CloseHandle(child.hThread);
    CloseHandle(child.hProcess);
    return (int)status;
}

int wmain(int argc, wchar_t **argv) {
    if (argc == 3 && wcscmp(argv[1], L"--hold-native-capture") == 0) {
        FILE *file = NULL;
        if (_wfopen_s(&file, argv[2], L"wb") != 0) return 125;
        const int written = fprintf(file, "%lu\n", GetCurrentProcessId());
        if (fclose(file) != 0 || written < 1) return 125;
        Sleep(20000);
        return 0;
    }
    if (argc == 4 && wcscmp(argv[1], L"--edit-on-image-open") == 0) return edit_on_open(argv[2], argv[3], NULL, NULL, NULL);
    if (argc == 5 && wcscmp(argv[1], L"--replace-link-file-on-open") == 0)
        return edit_on_open(argv[2], argv[3], argv[4], NULL, NULL);
    if (argc == 7 && wcscmp(argv[1], L"--replace-object-on-open") == 0)
        return edit_on_open(argv[2], argv[3], argv[4], argv[5], argv[6]);
    if (argc == 3 && wcscmp(argv[1], L"--lock") == 0) {
        HANDLE file = CreateFileW(argv[2], GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        if (file == INVALID_HANDLE_VALUE) return 125;
        puts("locked");
        fflush(stdout);
        getchar();
        CloseHandle(file);
        return 0;
    }
    const wchar_t *program = wcsrchr(argv[0], L'\\');
    const wchar_t *slash = wcsrchr(argv[0], L'/');
    if (slash && (!program || slash > program)) program = slash;
    program = program ? program + 1 : argv[0];
    const int linking = _wcsicmp(program, L"link.exe") == 0;
    const wchar_t *real = _wgetenv(linking ? L"ZEO_TEST_REAL_LINK" : L"ZEO_TEST_REAL_CL");
    if (!real) return 125;
#ifdef ZEO_NATIVE_CACHE_COUNT_I
    const wchar_t *log = _wgetenv(L"ZEO_TEST_PREPROCESS_BYTES");
    if (log) {
        const int status = run_real(real);
        if (status == 0 && !linking && !zdev_test_count_preprocessed_files(argc, argv, log)) return 125;
        return status;
    }
#endif
    const wchar_t *mode = _wgetenv(L"ZEO_TEST_MUTATION");
    if (!mode) return run_real(real);
    const wchar_t *header = _wgetenv(L"ZEO_TEST_HEADER");
    int preprocess = 0, compile = 0, plan = 0, left_source = 0, right_source = 0, cpp_source = 0, live_replay = 0, frozen = 0;
    const wchar_t *compile_input = NULL;
    const wchar_t *preprocess_output = NULL;
    const wchar_t *generated_marker = NULL;
    size_t c_sources = 0;
    for (int i = 1; i < argc; ++i) {
        if (wcscmp(argv[i], L"-###") == 0) plan = 1;
        if (wcscmp(argv[i], L"/P") == 0 || wcscmp(argv[i], L"/EP") == 0) preprocess = 1;
        if (wcscmp(argv[i], L"/c") == 0) compile = 1;
        if (wcscmp(argv[i], L"/Fiverify.i") == 0) live_replay = 1;
        if (wcsncmp(argv[i], L"/FI", 3) == 0)
            generated_marker = argv[i] + 3;
        if (wcsncmp(argv[i], L"/Fi", 3) == 0) {
            preprocess_output = argv[i][3] ? argv[i] + 3 : (i + 1 < argc ? argv[i + 1] : L"");
        }
        if (i + 1 < argc && wcscmp(argv[i], L"/sourceDependencies") == 0 &&
            wcsstr(argv[i + 1], L".verify-deps.json")) live_replay = 1;
        if (wcscmp(argv[i], L"/X") == 0) frozen = 1;
        if (wcsncmp(argv[i], L"/Tp", 3) == 0 && wcsstr(argv[i], L"value.cpp")) cpp_source = 1;
        if (wcsncmp(argv[i], L"/Tc", 3) == 0) {
            ++c_sources;
            compile_input = argv[i] + 3;
            if (wcsstr(compile_input, L"left_probe.c")) left_source = 1;
            if (wcsstr(compile_input, L"value.c")) right_source = 1;
        }
    }
    if (!linking && !plan && wcscmp(mode, L"clang-fallback-locks") == 0) {
        if (preprocess && (!header || !captured_file_locked(STD_OUTPUT_HANDLE) || !append_marker(header, 'P'))) {
            fputs("clang fallback preprocessor output was writable\n", stderr);
            return 125;
        }
        if (compile && (!header || !compile_input || !file_write_locked(compile_input) || !append_marker(header, 'C'))) {
            fputs("clang fallback compile input was writable\n", stderr);
            return 125;
        }
    }
    if (linking && wcscmp(mode, L"clang-link-object-locks") == 0) {
        for (int i = 1; i < argc; ++i) {
            const size_t len = wcslen(argv[i]);
            if (len >= 4 && _wcsicmp(argv[i] + len - 4, L".obj") == 0 &&
                (!header || !file_write_locked(argv[i]) || !append_marker(header, 'O'))) {
                fputs("staged Clang object was writable during the link\n", stderr);
                return 125;
            }
        }
    }
    if (preprocess && (generated_marker || c_sources > 1) && wcscmp(mode, L"reject-generated-batches") == 0) return 125;
    if (preprocess && live_replay && wcscmp(mode, L"native-replay-overlap") == 0) {
        if (!header) return 125;
        if (right_source && (!captured_file_locked(STD_OUTPUT_HANDLE) ||
                             !captured_file_locked(STD_ERROR_HANDLE) || !append_marker(header, 'R'))) return 125;
        if (left_source && !wait_for_marker(header)) {
            fputs("native replay peer did not reach its exclusive captures\n", stderr);
            return 125;
        }
    }
    if (preprocess && live_replay && wcscmp(mode, L"native-replay-ordered-error") == 0) {
        if (right_source) {
            if (!start_native_capture_holder(_wgetenv(L"ZEO_TEST_NATIVE_DESCENDANT"))) return 125;
            fputs("SECOND_NATIVE_REPLAY_ERROR\n", stderr);
            if (fflush(stderr) != 0 || !header || !append_marker(header, 'R')) return 125;
            return 98;
        }
        if (left_source) {
            if (!header || !wait_for_marker(header)) return 125;
            fputs("FIRST_NATIVE_REPLAY_ERROR\n", stderr);
            return 97;
        }
    }
    if (preprocess && live_replay && right_source && wcscmp(mode, L"native-replay-writer-timeout") == 0) {
        return start_native_capture_holder(_wgetenv(L"ZEO_TEST_NATIVE_DESCENDANT")) ? 0 : 125;
    }
    if (preprocess && live_replay && right_source && wcscmp(mode, L"native-serial-writer-error") == 0) {
        if (!start_native_capture_holder(_wgetenv(L"ZEO_TEST_NATIVE_DESCENDANT"))) return 125;
        fputs("SERIAL_NATIVE_REPLAY_ERROR\n", stderr);
        return 97;
    }
    const int replay_namespace = wcscmp(mode, L"native-replay-namespace-aba") == 0;
    const int replay_timestamp = wcscmp(mode, L"native-replay-timestamp-aba") == 0;
    if (preprocess && live_replay && compile_input && (replay_namespace || replay_timestamp)) {
        const wchar_t *ready = _wgetenv(L"ZEO_TEST_NATIVE_READY");
        if (!ready) return 125;
        if (wcsstr(compile_input, L"later_right.c")) {
            const wchar_t *backup = _wgetenv(L"ZEO_TEST_FLAG_BACKUP");
            FILETIME previous;
            const int restored = replay_namespace
                ? header && backup && MoveFileW(backup, header) && MoveFileW(header, backup)
                : change_header_time(header, &previous) && set_header_time(header, &previous, NULL);
            if (!restored || !append_marker(ready, 'R')) return 125;
        }
        if (wcsstr(compile_input, L"later_left.c") && !wait_for_marker(ready)) return 125;
    }
    const int refill = wcscmp(mode, L"generated-refill") == 0;
    const int ordered_failure = wcscmp(mode, L"generated-ordered-failure") == 0;
    const int staging_failure = wcscmp(mode, L"generated-staging-failure") == 0;
    if (compile && compile_input && (refill || ordered_failure || staging_failure)) {
        const wchar_t *tick = _wgetenv(L"ZEO_TEST_GENERATED_TICK");
        const wchar_t *ready = _wgetenv(L"ZEO_TEST_GENERATED_READY");
        if (!tick || !ready) return 125;
        if (wcscmp(compile_input, refill ? L"2.i" : L"1.i") == 0) {
            if (ordered_failure) {
                if (!publish_generated_peer(tick, ready)) return 125;
                fputs("SECOND_GENERATED_COMPILE_ERROR\n", stderr);
                return 97;
            }
            if (staging_failure) {
                const int result = run_real(real);
                if (result != 0 || !CreateDirectoryW(L"2.i", NULL) || !publish_generated_peer(tick, ready)) return 125;
                return 0;
            }
            if (!append_marker(tick, '1')) return 125;
        }
        if (wcscmp(compile_input, L"0.i") == 0) {
            if (refill && !wait_for_marker(tick)) {
                fputs("next generated compile never started\n", stderr);
                return 125;
            }
            if (!refill) {
                // Remember the batch directory before acknowledging the peer's exit.
                wchar_t batch[MAX_PATH];
                if (staging_failure && !generated_batch_name(batch)) {
                    fputs("could not identify generated batch directory\n", stderr);
                    return 125;
                }
                if (!wait_for_generated_peer(tick, ready, ordered_failure ? 97 : 0)) return 125;
                if (staging_failure) {
                    // Batch cleanup runs while unwinding the staging failure,
                    // before the driver waits for this earlier compile.
                    if (!wait_for_generated_batch_cleanup(batch) || !RemoveDirectoryW(L"2.i")) {
                        fputs("could not release staging obstruction after batch cleanup\n", stderr);
                        return 125;
                    }
                } else if (!wait_for_generated_input_release()) {
                    fputs("peer compile did not release its guarded input\n", stderr);
                    return 125;
                }
                fputs("FIRST_GENERATED_COMPILE_ERROR\n", stderr);
                return 96;
            }
        }
    }
    const int restore = preprocess && left_source && wcscmp(mode, L"header-aba") == 0;
    if (restore || (linking && wcscmp(mode, L"link-edit") == 0)) {
        if (!header || !write_header(header, 21)) return 125;
    }
    if (linking && wcscmp(mode, L"link-remove") == 0 && (!header || !DeleteFileW(header))) return 125;
    if (preprocess && frozen && left_source && wcscmp(mode, L"frozen-copy-edit") == 0) {
        wchar_t sibling[4096];
        if (wcscpy_s(sibling, sizeof(sibling) / sizeof(*sibling), compile_input)) return 125;
        wchar_t *name = wcsrchr(sibling, L'/');
        wchar_t *backslash = wcsrchr(sibling, L'\\');
        if (backslash && (!name || backslash > name)) name = backslash;
        if (!name || wcscpy_s(name + 1, sizeof(sibling) / sizeof(*sibling) - (size_t)(name + 1 - sibling), L"nested_value.h")) return 125;
        if (!write_header(sibling, 21)) {
            fputs("frozen header mutation denied\n", stderr);
            return 125;
        }
    }
    if (compile && wcscmp(mode, L"backend-edit") == 0) {
        const wchar_t *backend = _wgetenv(L"ZEO_TEST_BACKEND");
        if (!backend || !append_marker(backend, 'B')) return 125;
    }
    if (compile && compile_input && wcscmp(mode, L"transcript-edit") == 0) {
        wchar_t backup[512];
        if (replace_left(compile_input, backup, sizeof(backup) / sizeof(*backup)) < 0) {
            fputs("staged transcript mutation denied\n", stderr);
            return 125;
        }
    }
    const int split = preprocess && right_source && wcscmp(mode, L"shared-header-aba") == 0;
    const int late = preprocess && right_source && live_replay && wcscmp(mode, L"late-header-edit") == 0;
    if ((split || late) && (!header || !write_header(header, 21))) {
        fputs("shared header mutation denied\n", stderr);
        return 125;
    }
    const int source_aba = preprocess && right_source && wcscmp(mode, L"source-aba") == 0;
    if (source_aba || (preprocess && right_source && !live_replay && wcscmp(mode, L"source-slot-edit") == 0)) {
        FILE *source = NULL;
        if (_wfopen_s(&source, compile_input, L"wb") != 0) {
            fputs("fallback source mutation denied\n", stderr);
            return 125;
        }
        int written = fputs("int right(void) { return 99; }\n", source);
        if (fclose(source) != 0 || written < 0) return 125;
    }
    const int presence_aba = preprocess && right_source && wcscmp(mode, L"presence-aba") == 0;
    const wchar_t *flag_backup = _wgetenv(L"ZEO_TEST_FLAG_BACKUP");
    if (presence_aba && (!header || !flag_backup || !MoveFileW(flag_backup, header))) return 125;
    const int timestamp_aba = preprocess && right_source && wcscmp(mode, L"timestamp-aba") == 0;
    FILETIME previous;
    if (timestamp_aba && !change_header_time(header, &previous)) return 125;
    if (preprocess && generated_marker && wcscmp(mode, L"early-generated-marker") == 0 &&
        fwprintf(stderr, L"Note: including file: %ls\n", generated_marker) < 0) return 125;
    const int code = run_real(real);
    if (code == 0 && preprocess && generated_marker) {
        if (wcscmp(mode, L"duplicate-generated-marker") == 0 &&
            fwprintf(stderr, L"Note: including file: %ls\n", generated_marker) < 0) return 125;
        if (wcscmp(mode, L"change-generated-span") == 0) {
            DWORD written;
            if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), " ", 1, &written, NULL) || written != 1) return 125;
        }
        if (wcscmp(mode, L"later-generated-shadow") == 0) {
            const wchar_t *tick = _wgetenv(L"ZEO_TEST_GENERATED_TICK");
            const wchar_t *replacement = _wgetenv(L"ZEO_TEST_GENERATED_REPLACEMENT");
            if (!tick || !replacement || !header) return 125;
            if (GetFileAttributesW(tick) == INVALID_FILE_ATTRIBUTES) {
                if (!append_marker(tick, '1')) return 125;
            } else if (!CopyFileW(replacement, header, TRUE)) {
                return 125;
            }
        }
    }
    if (presence_aba && !MoveFileW(header, flag_backup)) return 125;
    if (timestamp_aba && !set_header_time(header, &previous, NULL)) return 125;
    const int literal_edit = frozen && left_source && wcscmp(mode, L"early-transcript-edit") == 0;
    const int observed_edit = right_source && wcscmp(mode, L"observed-transcript-edit") == 0;
    if (code == 0 && preprocess && (literal_edit || observed_edit)) {
        wchar_t path[4096];
        if (!preprocess_output) {
            DWORD length = GetFinalPathNameByHandleW(GetStdHandle(STD_OUTPUT_HANDLE), path,
                                                     sizeof(path) / sizeof(*path), FILE_NAME_NORMALIZED);
            if (!length || length >= sizeof(path) / sizeof(*path)) return 125;
            preprocess_output = path;
        }
        const wchar_t *extension = wcsrchr(preprocess_output, L'.');
        if (!extension || _wcsicmp(extension, L".i") != 0) return 125;
        HANDLE edit = CreateFileW(preprocess_output, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                  NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (edit != INVALID_HANDLE_VALUE) {
            CloseHandle(edit);
            return 125;
        }
        const int marker = literal_edit ? 'B' : (live_replay ? 'R' : 'I');
        if (GetLastError() != ERROR_SHARING_VIOLATION || !header || !append_marker(header, marker)) return 125;
    }
    if (split && !write_header(header, 20)) return 125;
    if (source_aba) {
        FILE *source = NULL;
        if (_wfopen_s(&source, compile_input, L"wb") != 0) return 125;
        int written = fputs("#define HEADER \"search_value.h\"\n#include HEADER\nint right(void) { return RIGHT; }\n", source);
        if (fclose(source) != 0 || written < 0) return 125;
    }
    if (code == 0 && preprocess && wcscmp(mode, L"generated-header-edit") == 0) {
        FILE *target = NULL;
        if (!header || _wfopen_s(&target, header, L"ab") != 0) return 125;
        int written = fputs("typedef int added_type;\n", target);
        if (fclose(target) != 0 || written < 0) return 125;
    }
    if (restore && !write_header(header, 20)) return 125;
    if (code == 0 && preprocess && frozen && left_source && wcscmp(mode, L"post-capture-header-edit") == 0) {
        if (!header || !write_header(header, 21)) return 125;
    }
    if (code == 0 && preprocess && live_replay && cpp_source && wcscmp(mode, L"post-replay-frontend-edit") == 0) {
        const wchar_t *frontend = _wgetenv(L"ZEO_TEST_CPP_FRONTEND");
        if (!frontend || !append_marker(frontend, 'B')) return 125;
    }
    return code;
}
