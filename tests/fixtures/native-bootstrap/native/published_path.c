#include <windows.h>
#include <string.h>

static HANDLE writer;
static unsigned waits;
static void release_on_wait(DWORD delay) {
    ++waits;
    if (writer != INVALID_HANDLE_VALUE) {
        CloseHandle(writer);
        writer = INVALID_HANDLE_VALUE;
    }
}

// Release the real conflicting handle at the retry boundary without a timing race.
#define Sleep release_on_wait
#include "payload_path.c"
#undef Sleep

int main(void) {
    uint8_t path[] = "store/source.zeo";
    if (!CreateDirectoryW(L"store", NULL)) return 1;
    HANDLE file = CreateFileW(L"store/source.zeo", GENERIC_WRITE, FILE_SHARE_READ,
                              NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) return 2;
    writer = INVALID_HANDLE_VALUE;
    if (open_published_path(path, sizeof(path)-1) != INVALID_HANDLE_VALUE || waits != 6) return 3;
    writer = file;
    HANDLE input = open_published_path(path, sizeof(path)-1);
    if (input == INVALID_HANDLE_VALUE || waits != 7) return 4;
    CloseHandle(input);
    writer = CreateFileW(L"store", FILE_ADD_FILE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                         NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (writer == INVALID_HANDLE_VALUE) return 5;
    input = open_published_path(path, sizeof(path)-1);
    if (input == INVALID_HANDLE_VALUE || waits != 8) return 6;
    CloseHandle(input);
    if (!DeleteFileW(L"store/source.zeo")) return 7;
    if (open_published_path(path, sizeof(path)-1) != INVALID_HANDLE_VALUE || waits != 8) return 8;
    return 0;
}
