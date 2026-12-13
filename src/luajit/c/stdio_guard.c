#include <stdint.h>
#include <stdio.h>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <fcntl.h>
#include <io.h>
#include <windows.h>

void *hk_lua_protect_stdout_handle(void) {
    fflush(stdout);
    _setmode(_fileno(stdin), _O_BINARY);
    HANDLE orig = GetStdHandle(STD_OUTPUT_HANDLE);
    HANDLE dup_h = INVALID_HANDLE_VALUE;
    if (!DuplicateHandle(GetCurrentProcess(), orig, GetCurrentProcess(), &dup_h, 0, FALSE,
                         DUPLICATE_SAME_ACCESS)) {
        return NULL;
    }
    _dup2(2, 1);
    SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
    return dup_h;
}
#else
#include <unistd.h>

int32_t hk_lua_protect_stdout(void) {
    fflush(stdout);
    int fd = dup(1);
    if (fd >= 0) {
        (void)dup2(2, 1);
    }
    return (int32_t)fd;
}
#endif
