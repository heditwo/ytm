#include <windows.h>

int mainCRTStartup(void);

static BOOL has_arguments(void) {
    const wchar_t *p = GetCommandLineW();
    BOOL quoted = FALSE;
    while (*p && (quoted || (*p != L' ' && *p != L'\t'))) {
        if (*p == L'"') quoted = !quoted;
        p++;
    }
    while (*p == L' ' || *p == L'\t') p++;
    return *p != 0;
}

// The GUI subsystem starts without a console. Command-line use borrows the parent's before the C
// runtime opens stdout; redirected handles stay as the caller set them.
int ytm_entry(void) {
    if (has_arguments()) {
        static const DWORD ids[3] = { STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE };
        HANDLE old[3];
        for (int i = 0; i < 3; i++) old[i] = GetStdHandle(ids[i]);
        if (AttachConsole(ATTACH_PARENT_PROCESS)) {
            for (int i = 0; i < 3; i++) {
                if (old[i] && old[i] != INVALID_HANDLE_VALUE) SetStdHandle(ids[i], old[i]);
            }
        }
    }
    return mainCRTStartup();
}
