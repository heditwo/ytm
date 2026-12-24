// Fonts compiled into the program, so a window looks the same on systems without them.
// A host's text engine defines UI_BUILTIN_FONTS_IMPL before it includes this and holds the files.
// ui.Window.font takes "builtin:Inter" or "builtin:IBM Plex Mono" where it takes a family name.
#ifndef UI_BUILTIN_FONTS_H
#define UI_BUILTIN_FONTS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#define UI_BUILTIN_FONT_PREFIX "builtin:"

// A built-in face's lines are 1.25 em apart unless its own ascent and descent need more, so text
// takes the same room in every face.
#define UI_BUILTIN_LINE_EM 1.25f

typedef struct UiBuiltinFont {
    const uint8_t *data;
    size_t         len;
} UiBuiltinFont;

static inline bool ui_is_builtin_font_spec(const uint8_t *spec, uint64_t len) {
    const size_t n = sizeof(UI_BUILTIN_FONT_PREFIX) - 1u;
    return spec != NULL && len > n && memcmp(spec, UI_BUILTIN_FONT_PREFIX, n) == 0;
}

// The face of `spec` nearest to `weight` (0 regular, 1 medium, 2 semibold, 3 bold), else false.
// The bytes are static.
bool ui_builtin_font(const uint8_t *spec, uint64_t len, uint32_t weight, UiBuiltinFont *out);

#ifdef UI_BUILTIN_FONTS_IMPL
static const uint8_t inter_regular[] = {
#embed "fonts/Inter-Regular.ttf"
};
static const uint8_t inter_medium[] = {
#embed "fonts/Inter-Medium.ttf"
};
static const uint8_t inter_semibold[] = {
#embed "fonts/Inter-SemiBold.ttf"
};
static const uint8_t plex_mono_regular[] = {
#embed "fonts/IBMPlexMono-Regular.ttf"
};

static bool ui_builtin_name_is(const uint8_t *spec, uint64_t len, const char *name) {
    const size_t skip = sizeof(UI_BUILTIN_FONT_PREFIX) - 1u;
    size_t n = strlen(name);
    return len == skip + n && memcmp(spec + skip, name, n) == 0;
}

bool ui_builtin_font(const uint8_t *spec, uint64_t len, uint32_t weight, UiBuiltinFont *out) {
    if (!out || !ui_is_builtin_font_spec(spec, len)) return false;
    if (ui_builtin_name_is(spec, len, "Inter")) {
        switch (weight) {
            case 0u: *out = (UiBuiltinFont){ inter_regular, sizeof(inter_regular) }; break;
            case 1u: *out = (UiBuiltinFont){ inter_medium, sizeof(inter_medium) }; break;
            default: *out = (UiBuiltinFont){ inter_semibold, sizeof(inter_semibold) }; break;
        }
        return true;
    }
    if (ui_builtin_name_is(spec, len, "IBM Plex Mono")) {
        *out = (UiBuiltinFont){ plex_mono_regular, sizeof(plex_mono_regular) };
        return true;
    }
    return false;
}

#endif

#endif
