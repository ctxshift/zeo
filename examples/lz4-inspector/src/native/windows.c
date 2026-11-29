#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <fcntl.h>
#include <io.h>
#include <stdio.h>
#include <wchar.h>
#include "inspector.h"

#pragma comment(lib, "shell32.lib")

// One console and argument list belong to the single-threaded entry point.
static HANDLE input;
static HANDLE output;
static DWORD original_output_mode;
static int alternate_screen;
static wchar_t **arguments;

int inspector_init(void) {
    int count;
    arguments = CommandLineToArgvW(GetCommandLineW(), &count);
    return arguments ? count - 1 : -1;
}

int inspector_help(void) {
    return wcscmp(arguments[1], L"--help") == 0;
}

void inspector_usage(void) {
    fputs("Usage: lz4-inspector FILE [FILE ...]\n"
          "Compare LZ4 block sizes in an interactive Windows terminal.\n",
          stdout);
}

void inspector_write(const unsigned char *text, int length) {
    DWORD written;
    WriteConsoleA(output, text, (DWORD)length, &written, NULL);
}

#define WRITE_LITERAL(text) inspector_write((const unsigned char *)(text), sizeof(text) - 1)

int inspector_terminal(void) {
    DWORD input_mode;
    input = GetStdHandle(STD_INPUT_HANDLE);
    output = GetStdHandle(STD_OUTPUT_HANDLE);
    if (!GetConsoleMode(input, &input_mode) ||
        !GetConsoleMode(output, &original_output_mode) ||
        !SetConsoleMode(output, original_output_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING)) {
        fputs("lz4-inspector requires an interactive Windows terminal.\n", stderr);
        return 0;
    }
    alternate_screen = 1;
    WRITE_LITERAL("\x1b[?1049h");
    return 1;
}

void inspector_finish(void) {
    if (alternate_screen) {
        WRITE_LITERAL("\x1b[?1049l");
        SetConsoleMode(output, original_output_mode);
    }
    LocalFree(arguments);
}

int inspector_key(void) {
    INPUT_RECORD record;
    DWORD read;
    while (ReadConsoleInputW(input, &record, 1, &read) && read == 1) {
        if (record.EventType == KEY_EVENT && record.Event.KeyEvent.bKeyDown) {
            switch (record.Event.KeyEvent.wVirtualKeyCode) {
                case VK_UP: return 'k';
                case VK_DOWN: return 'j';
                case VK_LEFT: return 'h';
                case VK_RIGHT: return 'l';
                case VK_RETURN: return '\r';
                case VK_ESCAPE: return 'q';
            }
            wchar_t key = record.Event.KeyEvent.uChar.UnicodeChar;
            if (key != 0) {
                return key;
            }
        }
    }
    return 'q';
}

void inspector_show_path(int index) {
    const wchar_t *path = arguments[index + 1];
    const wchar_t *start = path;
    DWORD written;
    while (*path) {
        if (*path < L' ' || *path == 0x7f) {
            if (path != start) {
                WriteConsoleW(output, start, (DWORD)(path - start), &written, NULL);
            }
            WriteConsoleW(output, L"?", 1, &written, NULL);
            start = path + 1;
        }
        ++path;
    }
    if (path != start) {
        WriteConsoleW(output, start, (DWORD)(path - start), &written, NULL);
    }
}

void inspector_number(unsigned long long value) {
    char text[32];
    int length = snprintf(text, sizeof(text), "%llu", value);
    if (length > 0 && (size_t)length < sizeof(text)) {
        inspector_write((const unsigned char *)text, length);
    }
}

int inspector_open(int index) {
    // Reject devices and named pipes so a selected file is ordinary disk input.
    const wchar_t *path = arguments[index + 1];
    DWORD attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES ||
        (attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        return -1;
    }
    HANDLE handle = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL,
                                OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, NULL);
    if (handle == INVALID_HANDLE_VALUE) {
        return -1;
    }
    if (GetFileType(handle) != FILE_TYPE_DISK) {
        CloseHandle(handle);
        return -1;
    }
    int fd = _open_osfhandle((intptr_t)handle, _O_RDONLY | _O_BINARY);
    if (fd < 0) {
        CloseHandle(handle);
    }
    return fd;
}

void inspector_close(int fd) {
    _close(fd);
}

int inspector_read(int fd, unsigned char *buffer, int length) {
    return _read(fd, buffer, (unsigned int)length);
}
