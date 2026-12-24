#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <shobjidl.h>
#include <stdint.h>

static HANDLE ytm_exit_timer;

static void CALLBACK ytm_on_exit_timer(void *code, BOOLEAN fired) {
    (void)fired;
    TerminateProcess(GetCurrentProcess(), (UINT)(uintptr_t)code);
}

// Files need no umask here: the ACL of the user's AppData keeps other users out.
void ytm_process_prepare(void) {
    // Must match the Start menu shortcut, or the taskbar and media controls show a second app.
    SetCurrentProcessExplicitAppUserModelID(L"io.github.heditwo.ytm");
}

void ytm_process_exit_after(uint32_t seconds, int32_t code) {
    if (ytm_exit_timer) return;
    CreateTimerQueueTimer(&ytm_exit_timer, NULL, ytm_on_exit_timer, (void *)(uintptr_t)(uint32_t)code,
                          seconds * 1000u, 0, WT_EXECUTEONLYONCE);
}

void ytm_process_cancel_exit(void) {
    if (!ytm_exit_timer) return;
    (void)DeleteTimerQueueTimer(NULL, ytm_exit_timer, NULL);
    ytm_exit_timer = NULL;
}
