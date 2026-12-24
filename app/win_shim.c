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

// Files stay under the user's own AppData, whose ACL already keeps other users out.
void ytm_app_set_private_umask(void) {}

void ytm_app_prepare_process(void) {
    // Must match the Start menu shortcut, or the taskbar and media controls show a second app.
    SetCurrentProcessExplicitAppUserModelID(L"io.github.heditwo.ytm");
}

void ytm_app_exit_after(uint32_t seconds, int32_t code) {
    if (ytm_exit_timer) return;
    CreateTimerQueueTimer(&ytm_exit_timer, NULL, ytm_on_exit_timer, (void *)(uintptr_t)(uint32_t)code,
                          seconds * 1000u, 0, WT_EXECUTEONLYONCE);
}

void ytm_app_cancel_exit(void) {
    if (!ytm_exit_timer) return;
    (void)DeleteTimerQueueTimer(NULL, ytm_exit_timer, NULL);
    ytm_exit_timer = NULL;
}

// pkg/ui's Windows host (vendor/patches/win-unified-titlebar.patch).
uint64_t blood_ui_win_set_titlebar(uint64_t host, float height_pt, const float *spans, uint32_t count);
uint64_t blood_ui_win_is_maximized(uint64_t host);

uint32_t ytm_app_draws_titlebar(void) { return 1; }

void ytm_app_set_titlebar(uint64_t host, float height, float left, float left_end,
                          float mid, float mid_end, float right, float right_end) {
    const float spans[] = { left, left_end, mid, mid_end, right, right_end };
    (void)blood_ui_win_set_titlebar(host, height, spans, 3);
}

uint32_t ytm_app_is_maximized(uint64_t host) { return (uint32_t)blood_ui_win_is_maximized(host); }
