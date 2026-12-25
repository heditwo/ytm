#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#else
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <unistd.h>
#endif
#include <mpv/client.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef _WIN32
// libmpv is loaded at run time: mpv ships no MSVC import library, and a missing DLL then only
// disables playback instead of stopping ytm.exe from starting.
#define MPV_FUNCTIONS(X)      \
    X(client_api_version)     \
    X(command)                \
    X(create)                 \
    X(free)                   \
    X(get_property)           \
    X(get_property_string)    \
    X(initialize)             \
    X(observe_property)       \
    X(request_log_messages)   \
    X(set_option_string)      \
    X(set_property)           \
    X(set_property_string)    \
    X(set_wakeup_callback)    \
    X(terminate_destroy)      \
    X(wait_event)

static struct {
#define X(name) __typeof__(mpv_##name) *name;
    MPV_FUNCTIONS(X)
#undef X
} libmpv;

static BOOL CALLBACK load_libmpv(PINIT_ONCE once, void *param, void **context) {
    (void)once;
    (void)param;
    (void)context;
    static const wchar_t *const names[] = {L"libmpv-2.dll", L"mpv-2.dll"};
    HMODULE dll = NULL;
    for (size_t i = 0; !dll && i < sizeof(names) / sizeof(names[0]); i++)
        dll = LoadLibraryExW(names[i], NULL, LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!dll) return FALSE;
#define X(name)                                                                       \
    libmpv.name = (__typeof__(libmpv.name))(void *)GetProcAddress(dll, "mpv_" #name); \
    if (!libmpv.name) goto incomplete;
    MPV_FUNCTIONS(X)
#undef X
    return TRUE;
incomplete:
    FreeLibrary(dll);
    return FALSE;
}

static int have_libmpv(void) {
    static INIT_ONCE once = INIT_ONCE_STATIC_INIT;
    return InitOnceExecuteOnce(&once, load_libmpv, NULL, NULL);
}

#define mpv_client_api_version libmpv.client_api_version
#define mpv_command libmpv.command
#define mpv_create libmpv.create
#define mpv_free libmpv.free
#define mpv_get_property libmpv.get_property
#define mpv_get_property_string libmpv.get_property_string
#define mpv_initialize libmpv.initialize
#define mpv_observe_property libmpv.observe_property
#define mpv_request_log_messages libmpv.request_log_messages
#define mpv_set_option_string libmpv.set_option_string
#define mpv_set_property libmpv.set_property
#define mpv_set_property_string libmpv.set_property_string
#define mpv_set_wakeup_callback libmpv.set_wakeup_callback
#define mpv_terminate_destroy libmpv.terminate_destroy
#define mpv_wait_event libmpv.wait_event
#else
static int have_libmpv(void) { return 1; }
#endif

// What an mpv event says, kept apart from the event, which mpv reuses.
typedef struct {
    mpv_event_id id;
    uint32_t prop;
    uint32_t reason;
    int error;
    double value;
} Note;

#define HELD_MAX 64

typedef struct {
    mpv_handle *mpv;
    int wake_r;
    int wake_w;
    double last_value;
    double seen_position;
    double seen_duration;
    int last_error;
    int failed;
    int32_t http_status;
    uint64_t expires_at;
    char *url;
    int normalize_volume;
    int32_t audio_quality;
    int old_gain;
    Note held[HELD_MAX];
    size_t held_next;
    size_t held_count;
} ytm_mpv;

enum {
    EV_NONE = 0,
    EV_FILE_LOADED = 1,
    EV_END_FILE = 2,
    EV_PROPERTY = 3,
    EV_SHUTDOWN = 4,
};

enum { PROP_TIME_POS = 1, PROP_DURATION = 2, PROP_PAUSE = 3 };
enum { END_EOF = 0, END_ERROR = 1, END_STOP = 2, END_OTHER = 3 };

static uint64_t pack_event(uint32_t kind, uint32_t prop, uint32_t reason) {
    return (uint64_t)kind | ((uint64_t)prop << 8) | ((uint64_t)reason << 16);
}

#ifdef _WIN32
// The Windows UI loop cannot wait on file descriptors, so the app polls mpv on a timer instead.
static int wake_open(ytm_mpv *s) {
    (void)s;
    return 0;
}

static void wake_close(ytm_mpv *s) { (void)s; }

static void wake_attach(ytm_mpv *s) { (void)s; }
#else
static void on_wakeup(void *data) {
    ytm_mpv *s = data;
    char byte = 0;
    ssize_t n = write(s->wake_w, &byte, 1);
    (void)n;
}

static void wake_close(ytm_mpv *s) {
    if (s->wake_r >= 0) close(s->wake_r);
    if (s->wake_w >= 0) close(s->wake_w);
    s->wake_r = -1;
    s->wake_w = -1;
}

static int wake_open(ytm_mpv *s) {
    int fds[2];
    if (pipe(fds) != 0) return -1;
    s->wake_r = fds[0];
    s->wake_w = fds[1];
    for (int i = 0; i < 2; i++) {
        int fl = fcntl(fds[i], F_GETFL, 0);
        int fdfl = fcntl(fds[i], F_GETFD, 0);
        if (fl < 0 || fdfl < 0 ||
            fcntl(fds[i], F_SETFL, fl | O_NONBLOCK) < 0 ||
            fcntl(fds[i], F_SETFD, fdfl | FD_CLOEXEC) < 0) {
            wake_close(s);
            return -1;
        }
    }
    return 0;
}

static void wake_attach(ytm_mpv *s) { mpv_set_wakeup_callback(s->mpv, on_wakeup, s); }
#endif

static int copy_name(const uint8_t *p, size_t n, char *out, size_t cap) {
    if (!out || cap == 0 || n >= cap) return -1;
    if (n && (!p || memchr(p, 0, n))) return -1;
    if (n) memcpy(out, p, n);
    out[n] = '\0';
    return 0;
}

static char *dup_bytes(const uint8_t *p, size_t n) {
    if (n == (size_t)-1) return NULL;
    if (n && (!p || memchr(p, 0, n))) return NULL;
    char *out = malloc(n + 1);
    if (!out) return NULL;
    if (n) memcpy(out, p, n);
    out[n] = '\0';
    return out;
}

static double clamp_volume(double percent) {
    if (!(percent >= 0.0)) return 0.0;
    if (percent > 100.0) return 100.0;
    return percent;
}

uint64_t ytm_mpv_now_ns(void) {
#ifdef _WIN32
    LARGE_INTEGER now, freq;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&freq);
    uint64_t ticks = (uint64_t)now.QuadPart;
    uint64_t per_second = (uint64_t)freq.QuadPart;
    return ticks / per_second * 1000000000ull + ticks % per_second * 1000000000ull / per_second;
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
#endif
}

static double monotonic_seconds(void) { return (double)ytm_mpv_now_ns() / 1e9; }

static int set_flag(ytm_mpv *s, const char *name, int value) {
    int rc = mpv_set_property(s->mpv, name, MPV_FORMAT_FLAG, &value);
    return rc < 0 ? rc : 0;
}

uint64_t ytm_mpv_api_version(void) {
    return have_libmpv() ? (uint64_t)mpv_client_api_version() : 0;
}

static uint64_t create_impl(const uint8_t *ao, size_t ao_len, double volume,
                            const uint8_t *log_path, size_t log_len) {
    if (!have_libmpv()) return 0;
    ytm_mpv *s = calloc(1, sizeof(*s));
    if (!s) return 0;
    s->wake_r = -1;
    s->wake_w = -1;
    s->last_value = -1.0;
    s->normalize_volume = 1;
    s->audio_quality = 0;

    if (wake_open(s) != 0) {
        free(s);
        return 0;
    }

    char *ao_str = NULL;
    if (ao_len > 0) {
        ao_str = dup_bytes(ao, ao_len);
        if (!ao_str) {
            wake_close(s);
            free(s);
            return 0;
        }
    }

    char *log_str = NULL;
    if (log_len > 0) {
        log_str = dup_bytes(log_path, log_len);
        if (!log_str) {
            free(ao_str);
            wake_close(s);
            free(s);
            return 0;
        }
    }

    s->mpv = mpv_create();
    if (!s->mpv) {
        free(ao_str);
        free(log_str);
        wake_close(s);
        free(s);
        return 0;
    }

    static const char *const opts[][2] = {
        {"vid", "no"},
        {"video", "no"},
        {"audio-display", "no"},
        {"ytdl", "no"},
        {"idle", "yes"},
        {"cache", "yes"},
        {"demuxer-max-bytes", "64MiB"},
        {"gapless-audio", "weak"},
        {"prefetch-playlist", "yes"},
        {"network-timeout", "60"},
        {"audio-client-name", "ytm"},
        // Without a sound device every track would fail at once and skip through the whole queue.
        {"audio-fallback-to-null", "yes"},
        {"hr-seek", "yes"},
        {"msg-level", "all=warn"},
        {"terminal", "no"},
    };
    int rc = 0;
    for (size_t i = 0; i < sizeof(opts) / sizeof(opts[0]); i++) {
        if (mpv_set_option_string(s->mpv, opts[i][0], opts[i][1]) < 0) rc = -1;
    }
    if (ao_str) {
        if (mpv_set_option_string(s->mpv, "ao", ao_str) < 0) rc = -1;
        free(ao_str);
    }
    if (log_str) {
        if (mpv_set_option_string(s->mpv, "log-file", log_str) < 0) rc = -1;
        free(log_str);
    }
    if (rc != 0 || mpv_initialize(s->mpv) < 0) {
        mpv_terminate_destroy(s->mpv);
        wake_close(s);
        free(s);
        return 0;
    }

    double initial = clamp_volume(volume);
    if (mpv_set_property(s->mpv, "volume", MPV_FORMAT_DOUBLE, &initial) < 0) {
        mpv_terminate_destroy(s->mpv);
        wake_close(s);
        free(s);
        return 0;
    }
    double gain = 0.0;
    if (mpv_get_property(s->mpv, "volume-gain", MPV_FORMAT_DOUBLE, &gain) < 0) {
        s->old_gain = 1;
        mpv_set_property_string(s->mpv, "replaygain", "track");
    }
    mpv_request_log_messages(s->mpv, "warn");
    wake_attach(s);
    return (uint64_t)(uintptr_t)s;
}

uint64_t ytm_mpv_create(const uint8_t *ao, size_t ao_len, double volume) {
    return create_impl(ao, ao_len, volume, NULL, 0);
}

uint64_t ytm_mpv_create_ex(const uint8_t *ao, size_t ao_len, double volume,
                           const uint8_t *log_path, size_t log_len) {
    return create_impl(ao, ao_len, volume, log_path, log_len);
}

void ytm_mpv_destroy(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s) return;
    if (s->mpv) {
        mpv_set_wakeup_callback(s->mpv, NULL, NULL);
        mpv_terminate_destroy(s->mpv);
    }
    wake_close(s);
    free(s->url);
    free(s);
}

int32_t ytm_mpv_observe(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    if (mpv_observe_property(s->mpv, PROP_TIME_POS, "time-pos", MPV_FORMAT_DOUBLE) < 0) return -1;
    if (mpv_observe_property(s->mpv, PROP_DURATION, "duration", MPV_FORMAT_DOUBLE) < 0) return -1;
    if (mpv_observe_property(s->mpv, PROP_PAUSE, "pause", MPV_FORMAT_FLAG) < 0) return -1;
    return 0;
}

int32_t ytm_mpv_loadfile(uint64_t h, const uint8_t *url, size_t url_len, int32_t mode) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv || url_len == 0) return -1;
    char *u = dup_bytes(url, url_len);
    if (!u) return -1;
    const char *how = mode == 1 ? "append-play" : mode == 2 ? "append" : "replace";
    const char *cmd[] = {"loadfile", u, how, NULL};
    int rc = mpv_command(s->mpv, cmd);
    free(u);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_set_source(uint64_t h, const uint8_t *url, size_t url_len, uint64_t expires_at) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv || url_len == 0) return -1;
    char *u = dup_bytes(url, url_len);
    if (!u) return -1;
    free(s->url);
    s->url = u;
    s->expires_at = expires_at;
    s->http_status = 0;
    s->last_error = 0;
    s->failed = 0;
    return 0;
}

// mpv before 0.39 has no `volume-gain`. Its ReplayGain fallback does the same for files without
// ReplayGain tags, which YouTube's never have.
static int copy_property(const ytm_mpv *s, const uint8_t *name, size_t len, char *out, size_t cap) {
    if (copy_name(name, len, out, cap) != 0) return -1;
    if (s->old_gain && !strcmp(out, "volume-gain")) snprintf(out, cap, "replaygain-fallback");
    return 0;
}

int32_t ytm_mpv_set_string(uint64_t h, const uint8_t *name, size_t name_len,
                           const uint8_t *value, size_t value_len) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    char n[128];
    if (!s || !s->mpv || copy_property(s, name, name_len, n, sizeof n) != 0) return -1;
    char *v = dup_bytes(value, value_len);
    if (!v) return -1;
    int rc = mpv_set_property_string(s->mpv, n, v);
    free(v);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_set_double(uint64_t h, const uint8_t *name, size_t name_len, double value) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    char n[128];
    if (!s || !s->mpv || copy_property(s, name, name_len, n, sizeof n) != 0) return -1;
    int rc = mpv_set_property(s->mpv, n, MPV_FORMAT_DOUBLE, &value);
    return rc < 0 ? rc : 0;
}

double ytm_mpv_get_double(uint64_t h, const uint8_t *name, size_t name_len) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    char n[128];
    if (!s || !s->mpv || copy_property(s, name, name_len, n, sizeof n) != 0) return -1.0;
    double value = 0.0;
    if (mpv_get_property(s->mpv, n, MPV_FORMAT_DOUBLE, &value) < 0) return -1.0;
    return value;
}

int32_t ytm_mpv_get_flag(uint64_t h, const uint8_t *name, size_t name_len) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    char n[128];
    if (!s || !s->mpv || copy_property(s, name, name_len, n, sizeof n) != 0) return -1;
    int flag = 0;
    if (mpv_get_property(s->mpv, n, MPV_FORMAT_FLAG, &flag) < 0) return -1;
    return flag ? 1 : 0;
}

int32_t ytm_mpv_get_string(uint64_t h, const uint8_t *name, size_t name_len,
                           uint8_t *out, size_t out_len) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    char n[128];
    if (!s || !s->mpv || !out || out_len == 0 || copy_property(s, name, name_len, n, sizeof n) != 0) return -1;
    char *v = mpv_get_property_string(s->mpv, n);
    if (!v) return -1;
    size_t len = strlen(v);
    if (len > INT32_MAX - 1) {
        mpv_free(v);
        return -1;
    }
    if (len + 1 > out_len) {
        mpv_free(v);
        return -(int32_t)(len + 1);
    }
    memcpy(out, v, len + 1);
    mpv_free(v);
    return (int32_t)len;
}

int32_t ytm_mpv_set_normalize(uint64_t h, int32_t on) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    s->normalize_volume = on ? 1 : 0;
    return 0;
}

int32_t ytm_mpv_normalize_enabled(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? (s->normalize_volume ? 1 : 0) : 0;
}

int32_t ytm_mpv_set_audio_quality(uint64_t h, int32_t quality) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    s->audio_quality = quality;
    return 0;
}

int32_t ytm_mpv_audio_quality(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? s->audio_quality : 0;
}

double ytm_mpv_seen_position(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? s->seen_position : 0.0;
}

double ytm_mpv_seen_duration(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? s->seen_duration : 0.0;
}

int32_t ytm_mpv_pause(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    return set_flag(s, "pause", 1);
}

int32_t ytm_mpv_resume(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    return set_flag(s, "pause", 0);
}

int32_t ytm_mpv_toggle_pause(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    const char *cmd[] = {"cycle", "pause", NULL};
    int rc = mpv_command(s->mpv, cmd);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_seek(uint64_t h, double seconds) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv || !(seconds >= 0.0) || seconds > 1e15) return -1;
    char buf[64];
    int n = snprintf(buf, sizeof buf, "%.17g", seconds);
    if (n <= 0 || (size_t)n >= sizeof buf) return -1;
    const char *cmd[] = {"seek", buf, "absolute", NULL};
    int rc = mpv_command(s->mpv, cmd);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_seek_relative(uint64_t h, double seconds) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv || !(seconds >= -1e15 && seconds <= 1e15)) return -1;
    char buf[64];
    int n = snprintf(buf, sizeof buf, "%.17g", seconds);
    if (n <= 0 || (size_t)n >= sizeof buf) return -1;
    const char *cmd[] = {"seek", buf, "relative", NULL};
    int rc = mpv_command(s->mpv, cmd);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_set_volume(uint64_t h, double percent) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    double clamped = clamp_volume(percent);
    int rc = mpv_set_property(s->mpv, "volume", MPV_FORMAT_DOUBLE, &clamped);
    return rc < 0 ? rc : 0;
}

int32_t ytm_mpv_stop(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return -1;
    const char *cmd[] = {"stop", NULL};
    int rc = mpv_command(s->mpv, cmd);
    return rc < 0 ? rc : 0;
}

static void read_log(ytm_mpv *s, const mpv_event_log_message *m) {
    if (!m || !m->text) return;
    const char *p = strstr(m->text, "HTTP error ");
    if (p) {
        int code = 0;
        if (sscanf(p, "HTTP error %d", &code) == 1 && code >= 400 && code < 600) s->http_status = code;
    } else if (strstr(m->text, "403") || strstr(m->text, "Forbidden")) {
        s->http_status = 403;
    } else if (strstr(m->text, "404") || strstr(m->text, "Not Found")) {
        s->http_status = 404;
    }
}

// Takes in a log message at once. Returns 1 when `n` has another event that the app wants to know.
static int read_event(ytm_mpv *s, const mpv_event *e, Note *n) {
    *n = (Note){ .id = e->event_id, .reason = END_OTHER, .value = -1.0 };
    switch (e->event_id) {
    case MPV_EVENT_LOG_MESSAGE:
        read_log(s, e->data);
        return 0;
    case MPV_EVENT_FILE_LOADED:
    case MPV_EVENT_SHUTDOWN:
        return 1;
    case MPV_EVENT_END_FILE: {
        const mpv_event_end_file *ef = e->data;
        if (!ef) return 1;
        n->error = ef->error;
        if (ef->reason == MPV_END_FILE_REASON_EOF) n->reason = END_EOF;
        else if (ef->reason == MPV_END_FILE_REASON_ERROR) n->reason = END_ERROR;
        else if (ef->reason == MPV_END_FILE_REASON_STOP) n->reason = END_STOP;
        return 1;
    }
    case MPV_EVENT_PROPERTY_CHANGE: {
        const mpv_event_property *p = e->data;
        n->prop = (uint32_t)e->reply_userdata;
        if (n->prop < PROP_TIME_POS || n->prop > PROP_PAUSE) return 0;
        if (p && p->data) {
            if (p->format == MPV_FORMAT_DOUBLE) n->value = *(double *)p->data;
            else if (p->format == MPV_FORMAT_FLAG) n->value = (*(int *)p->data) ? 1.0 : 0.0;
        }
        return 1;
    }
    default:
        return 0;
    }
}

static uint64_t deliver(ytm_mpv *s, const Note *n) {
    switch (n->id) {
    case MPV_EVENT_FILE_LOADED:
        s->seen_position = 0.0;
        s->last_error = 0;
        s->failed = 0;
        s->http_status = 0;
        return pack_event(EV_FILE_LOADED, 0, 0);
    case MPV_EVENT_END_FILE:
        s->last_error = n->error;
        s->failed = n->reason == END_ERROR;
        return pack_event(EV_END_FILE, 0, n->reason);
    case MPV_EVENT_PROPERTY_CHANGE:
        s->last_value = n->value;
        // Unset before the end-of-file event, so keep the last real ones.
        if (n->value >= 0.0 && n->prop == PROP_TIME_POS) s->seen_position = n->value;
        if (n->value >= 0.0 && n->prop == PROP_DURATION) s->seen_duration = n->value;
        return pack_event(EV_PROPERTY, n->prop, 0);
    default:
        return pack_event(EV_SHUTDOWN, 0, 0);
    }
}

// mpv returns log messages only when it has no other event, so the reason for a failure ("HTTP error
// 403") comes after the failure. Reads on to that message and holds back the events before it.
static void read_failure_reason(ytm_mpv *s) {
    s->held_next = 0;
    s->held_count = 0;
    while (s->held_count < HELD_MAX) {
        mpv_event *e = mpv_wait_event(s->mpv, 0.0);
        if (!e || e->event_id == MPV_EVENT_NONE) return;
        if (read_event(s, e, &s->held[s->held_count])) s->held_count++;
    }
}

uint64_t ytm_mpv_wait(uint64_t h, double timeout_seconds) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->mpv) return 0;
    if (s->held_next < s->held_count) return deliver(s, &s->held[s->held_next++]);
    if (!(timeout_seconds > 0.0)) timeout_seconds = 0.0;
    if (timeout_seconds > 86400.0) timeout_seconds = 86400.0;
    double deadline = monotonic_seconds() + timeout_seconds;
    for (;;) {
        double remaining = deadline - monotonic_seconds();
        mpv_event *e = mpv_wait_event(s->mpv, remaining > 0.0 ? remaining : 0.0);
        if (!e || e->event_id == MPV_EVENT_NONE) return 0;
        Note n;
        if (read_event(s, e, &n)) {
            if (n.id == MPV_EVENT_END_FILE && n.reason == END_ERROR) read_failure_reason(s);
            return deliver(s, &n);
        }
        if (timeout_seconds > 0.0 && monotonic_seconds() >= deadline) return 0;
    }
}

uint64_t ytm_mpv_poll(uint64_t h) { return ytm_mpv_wait(h, 0.0); }

double ytm_mpv_last_value(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? s->last_value : -1.0;
}

int32_t ytm_mpv_last_error(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? (int32_t)s->last_error : 0;
}

int32_t ytm_mpv_last_http_status(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? s->http_status : 0;
}

int32_t ytm_mpv_failure_kind(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    if (!s || !s->failed) return 0;
    uint64_t now = (uint64_t)time(NULL);
    if (s->expires_at != 0 && now >= s->expires_at) return 1;
    if (s->http_status == 401 || s->http_status == 403 || s->http_status == 410) return 1;
    if (s->http_status >= 400) return 2;
    if (s->url && (strncmp(s->url, "http://", 7) == 0 || strncmp(s->url, "https://", 8) == 0)) return 2;
    return 3;
}

int32_t ytm_mpv_wakeup_fd(uint64_t h) {
    ytm_mpv *s = (ytm_mpv *)(uintptr_t)h;
    return s ? (int32_t)s->wake_r : -1;
}

#ifdef _WIN32
int32_t ytm_mpv_drain_wakeup(int32_t fd) {
    (void)fd;
    return -1;
}

int32_t ytm_mpv_fd_readable(int32_t fd, int32_t timeout_ms) {
    (void)fd;
    (void)timeout_ms;
    return -1;
}
#else
int32_t ytm_mpv_drain_wakeup(int32_t fd) {
    if (fd < 0) return -1;
    int total = 0;
    for (int i = 0; i < 64; i++) {
        char buf[256];
        ssize_t n = read(fd, buf, sizeof buf);
        if (n > 0) {
            total += (int)n;
            if (n < (ssize_t)sizeof buf) break;
        } else {
            break;
        }
    }
    return total;
}

int32_t ytm_mpv_fd_readable(int32_t fd, int32_t timeout_ms) {
    if (fd < 0) return -1;
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = POLLIN;
    pfd.revents = 0;
    int rc;
    do {
        rc = poll(&pfd, 1, timeout_ms);
    } while (rc < 0 && errno == EINTR);
    if (rc < 0) return -1;
    if (rc == 0) return 0;
    if (pfd.revents & POLLIN) return 1;
    if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
    return 0;
}
#endif
