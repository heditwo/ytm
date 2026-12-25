#include <stdint.h>

// pkg/ui's Windows host (vendor/patches/win-unified-titlebar.patch).
uint64_t blood_ui_win_set_titlebar(uint64_t host, float height_pt, const float *spans, uint32_t count);
uint64_t blood_ui_win_is_maximized(uint64_t host);

void ytm_titlebar_set(uint64_t host, float height, float left, float left_end,
                          float mid, float mid_end, float right, float right_end) {
    const float spans[] = { left, left_end, mid, mid_end, right, right_end };
    (void)blood_ui_win_set_titlebar(host, height, spans, 3);
}

uint32_t ytm_titlebar_is_maximized(uint64_t host) { return (uint32_t)blood_ui_win_is_maximized(host); }
