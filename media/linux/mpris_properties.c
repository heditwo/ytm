// The properties of the player as D-Bus values, and the signals that announce their changes.
#include "mpris.h"
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

int64_t mpris_now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

void mpris_copy_bytes(char *out, size_t cap, const uint8_t *p, size_t n) {
    if (cap == 0) return;
    size_t k = n < cap - 1 ? n : cap - 1;
    if (k > 0 && p) memcpy(out, p, k);
    for (size_t i = 0; i < k; i++) {
        if (out[i] == 0) out[i] = ' ';
    }
    size_t o = 0;
    while (o < k) {
        unsigned char c = (unsigned char)out[o];
        size_t len = c < 0x80 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : (c & 0xF8) == 0xF0 ? 4 : 1;
        if (o + len > k) break;
        o += len;
    }
    out[o] = 0;
}

void mpris_make_track_path(char *out, size_t cap, const uint8_t *id, size_t n) {
    static const char hex[] = "0123456789abcdef";
    if (n == 0) {
        snprintf(out, cap, "/org/mpris/MediaPlayer2/TrackList/NoTrack");
        return;
    }
    size_t o = 0;
    const char *prefix = "/io/github/heditwo/ytm/track/t";
    for (const char *s = prefix; *s && o + 1 < cap; s++) out[o++] = *s;
    for (size_t i = 0; i < n && o + 4 < cap; i++) {
        unsigned char c = id[i];
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')) {
            out[o++] = (char)c;
        } else {
            out[o++] = '_';
            out[o++] = hex[c >> 4];
            out[o++] = hex[c & 15];
        }
    }
    out[o] = 0;
}

double mpris_clean_volume(double v) {
    if (!isfinite(v)) return 0.0;
    if (v < 0.0) return 0.0;
    if (v > 1.0) return 1.0;
    return v;
}

int mpris_connected(Handle *h) {
    return h && h->conn && dbus_connection_get_is_connected(h->conn);
}

static const char *status_str(Handle *h);
static const char *loop_str(Handle *h);

int64_t mpris_position_us(Handle *h) {
    if (h->status == STATUS_STOPPED) return 0;
    int64_t pos = h->base_us;
    if (pos < 0) pos = 0;
    if (pos > MAX_POSITION_US) pos = MAX_POSITION_US;
    if (h->status == STATUS_PLAYING) {
        int64_t d = mpris_now_ns() - h->anchor_ns;
        if (d > 0) {
            int64_t add = d / 1000;
            if (add > MAX_POSITION_US - pos) pos = MAX_POSITION_US;
            else pos += add;
        }
    }
    if (h->duration_us >= 0 && h->duration_us < pos) pos = h->duration_us;
    return pos < 0 ? 0 : pos;
}

int mpris_flush_send(Handle *h, DBusMessage *m) {
    if (!mpris_connected(h) || !m) return 0;
    if (!dbus_connection_send(h->conn, m, NULL)) return 0;
    dbus_connection_flush(h->conn);
    return 1;
}

static int append_basic_str(DBusMessageIter *it, const char *value) {
    return dbus_message_iter_append_basic(it, DBUS_TYPE_STRING, &value) ? 1 : 0;
}

static int append_basic_path(DBusMessageIter *it, const char *value) {
    return dbus_message_iter_append_basic(it, DBUS_TYPE_OBJECT_PATH, &value) ? 1 : 0;
}

static int append_basic_i64(DBusMessageIter *it, int64_t value) {
    return dbus_message_iter_append_basic(it, DBUS_TYPE_INT64, &value) ? 1 : 0;
}

static int append_basic_double(DBusMessageIter *it, double value) {
    return dbus_message_iter_append_basic(it, DBUS_TYPE_DOUBLE, &value) ? 1 : 0;
}

static int append_basic_bool(DBusMessageIter *it, dbus_bool_t value) {
    return dbus_message_iter_append_basic(it, DBUS_TYPE_BOOLEAN, &value) ? 1 : 0;
}

static int append_str_array(DBusMessageIter *iter, const char *const *items, int n) {
    DBusMessageIter arr;
    if (!dbus_message_iter_open_container(iter, DBUS_TYPE_ARRAY, "s", &arr)) return 0;
    for (int i = 0; i < n; i++) {
        if (!append_basic_str(&arr, items[i])) {
            dbus_message_iter_abandon_container(iter, &arr);
            return 0;
        }
    }
    return dbus_message_iter_close_container(iter, &arr) ? 1 : 0;
}

static int dict_open(DBusMessageIter *dict, DBusMessageIter *entry, DBusMessageIter *var, const char *key,
                     const char *sig) {
    if (!dbus_message_iter_open_container(dict, DBUS_TYPE_DICT_ENTRY, NULL, entry)) return 0;
    if (!append_basic_str(entry, key)) {
        dbus_message_iter_abandon_container(dict, entry);
        return 0;
    }
    if (!dbus_message_iter_open_container(entry, DBUS_TYPE_VARIANT, sig, var)) {
        dbus_message_iter_abandon_container(dict, entry);
        return 0;
    }
    return 1;
}

static int dict_close(DBusMessageIter *dict, DBusMessageIter *entry, DBusMessageIter *var) {
    if (!dbus_message_iter_close_container(entry, var)) {
        dbus_message_iter_abandon_container_if_open(dict, entry);
        return 0;
    }
    return dbus_message_iter_close_container(dict, entry) ? 1 : 0;
}

static void dict_abort(DBusMessageIter *dict, DBusMessageIter *entry, DBusMessageIter *var) {
    dbus_message_iter_abandon_container_if_open(entry, var);
    dbus_message_iter_abandon_container_if_open(dict, entry);
}

static int dict_add_str(DBusMessageIter *dict, const char *key, const char *value) {
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, key, "s")) return 0;
    if (!append_basic_str(&v, value)) {
        dict_abort(dict, &e, &v);
        return 0;
    }
    return dict_close(dict, &e, &v);
}

static int dict_add_path(DBusMessageIter *dict, const char *key, const char *value) {
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, key, "o")) return 0;
    if (!append_basic_path(&v, value)) {
        dict_abort(dict, &e, &v);
        return 0;
    }
    return dict_close(dict, &e, &v);
}

static int dict_add_i64(DBusMessageIter *dict, const char *key, int64_t value) {
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, key, "x")) return 0;
    if (!append_basic_i64(&v, value)) {
        dict_abort(dict, &e, &v);
        return 0;
    }
    return dict_close(dict, &e, &v);
}

static int dict_add_str_array(DBusMessageIter *dict, const char *key, const char *const *items, int n) {
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, key, "as")) return 0;
    if (!append_str_array(&v, items, n)) {
        dict_abort(dict, &e, &v);
        return 0;
    }
    return dict_close(dict, &e, &v);
}

static int dict_add_artists(DBusMessageIter *dict, const char *key, const char *artists) {
    char tmp[ARTISTS_MAX];
    strncpy(tmp, artists, sizeof tmp - 1);
    tmp[sizeof tmp - 1] = 0;
    const char *arts[32];
    int n = 0;
    char *p = tmp;
    while (*p && n < 32) {
        char *comma = strstr(p, ", ");
        if (comma) *comma = 0;
        while (*p == ' ' || *p == '\t') p++;
        char *end = p + strlen(p);
        while (end > p && (end[-1] == ' ' || end[-1] == '\t')) end--;
        *end = 0;
        if (*p) arts[n++] = p;
        if (!comma) break;
        p = comma + 2;
    }
    return dict_add_str_array(dict, key, arts, n);
}

static int append_metadata(Handle *h, DBusMessageIter *iter) {
    DBusMessageIter dict;
    if (!dbus_message_iter_open_container(iter, DBUS_TYPE_ARRAY, "{sv}", &dict)) return 0;
    int ok = dict_add_path(&dict, "mpris:trackid", h->track_path);
    if (ok && h->track_id[0]) {
        if (ok && h->duration_us >= 0) ok = dict_add_i64(&dict, "mpris:length", h->duration_us);
        if (ok && h->has_art) ok = dict_add_str(&dict, "mpris:artUrl", h->art_url);
        if (ok) ok = dict_add_str(&dict, "xesam:title", h->title);
        if (ok) ok = dict_add_artists(&dict, "xesam:artist", h->artists);
        if (ok && h->has_album) ok = dict_add_str(&dict, "xesam:album", h->album);
        if (ok) {
            char urlbuf[TRACK_MAX + 64];
            snprintf(urlbuf, sizeof urlbuf, "https://music.youtube.com/watch?v=%s", h->track_id);
            ok = dict_add_str(&dict, "xesam:url", urlbuf);
        }
    }
    if (!ok) {
        dbus_message_iter_abandon_container(iter, &dict);
        return 0;
    }
    return dbus_message_iter_close_container(iter, &dict) ? 1 : 0;
}

int mpris_append_prop_value(Handle *h, DBusMessageIter *v, int player, const char *p) {
    if (player) {
        if (!strcmp(p, "PlaybackStatus")) return append_basic_str(v, status_str(h));
        if (!strcmp(p, "LoopStatus")) return append_basic_str(v, loop_str(h));
        if (!strcmp(p, "Metadata")) return append_metadata(h, v);
        if (!strcmp(p, "Position")) return append_basic_i64(v, mpris_position_us(h));
        if (!strcmp(p, "Volume")) return append_basic_double(v, h->volume);
        if (!strcmp(p, "Rate") || !strcmp(p, "MinimumRate") || !strcmp(p, "MaximumRate"))
            return append_basic_double(v, 1.0);
        if (!strcmp(p, "Shuffle")) return append_basic_bool(v, h->shuffle ? TRUE : FALSE);
        if (!strcmp(p, "CanGoNext")) return append_basic_bool(v, h->can_next ? TRUE : FALSE);
        if (!strcmp(p, "CanGoPrevious")) return append_basic_bool(v, h->can_prev ? TRUE : FALSE);
        if (!strcmp(p, "CanSeek")) return append_basic_bool(v, h->duration_us >= 0 ? TRUE : FALSE);
        if (!strcmp(p, "CanPlay") || !strcmp(p, "CanPause") || !strcmp(p, "CanControl"))
            return append_basic_bool(v, TRUE);
        return 0;
    }
    if (!strcmp(p, "Identity")) return append_basic_str(v, "YouTube Music");
    if (!strcmp(p, "DesktopEntry")) return append_basic_str(v, "io.github.heditwo.ytm");
    if (!strcmp(p, "CanQuit") || !strcmp(p, "CanRaise")) return append_basic_bool(v, TRUE);
    if (!strcmp(p, "HasTrackList")) return append_basic_bool(v, FALSE);
    if (!strcmp(p, "SupportedUriSchemes")) {
        static const char *const schemes[] = {"https", "http"};
        return append_str_array(v, schemes, 2);
    }
    if (!strcmp(p, "SupportedMimeTypes")) return append_str_array(v, NULL, 0);
    return 0;
}

static int append_dict_entry(Handle *h, DBusMessageIter *dict, int player, const char *p) {
    const char *sig = mpris_prop_sig(player, p);
    if (!sig) return 1;
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, p, sig)) return 0;
    if (!mpris_append_prop_value(h, &v, player, p)) {
        dict_abort(dict, &e, &v);
        return 0;
    }
    return dict_close(dict, &e, &v);
}

static const char *const ROOT_PROPS[] = {"Identity", "CanQuit", "CanRaise", "HasTrackList", "DesktopEntry",
                                         "SupportedUriSchemes", "SupportedMimeTypes"};
static const char *const PLAYER_PROPS[] = {"PlaybackStatus", "LoopStatus", "Rate", "Shuffle", "Metadata",
                                           "Volume", "Position", "MinimumRate", "MaximumRate", "CanGoNext",
                                           "CanGoPrevious", "CanPlay", "CanPause", "CanSeek", "CanControl"};

int mpris_emit_props_changed(Handle *h, int player, const char *const *props, int n) {
    if (!mpris_connected(h)) return 0;
    DBusMessage *m = dbus_message_new_signal(MPRIS_PATH, PROPS_IFACE, "PropertiesChanged");
    if (!m) return 0;
    DBusMessageIter it, dict, arr;
    const char *iface = player ? PLAYER_IFACE : ROOT_IFACE;
    dbus_message_iter_init_append(m, &it);
    int ok = append_basic_str(&it, iface);
    if (ok && !dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict)) ok = 0;
    if (ok) {
        for (int i = 0; i < n && ok; i++) ok = append_dict_entry(h, &dict, player, props[i]);
        if (ok) ok = dbus_message_iter_close_container(&it, &dict) ? 1 : 0;
        else dbus_message_iter_abandon_container(&it, &dict);
    }
    if (ok && !dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "s", &arr)) ok = 0;
    if (ok) {
        if (!dbus_message_iter_close_container(&it, &arr)) ok = 0;
    }
    int sent = ok ? mpris_flush_send(h, m) : 0;
    dbus_message_unref(m);
    return sent;
}

void mpris_emit_seeked(Handle *h, int64_t pos_us) {
    if (!mpris_connected(h)) return;
    DBusMessage *m = dbus_message_new_signal(MPRIS_PATH, PLAYER_IFACE, "Seeked");
    if (!m) return;
    DBusMessageIter it;
    dbus_message_iter_init_append(m, &it);
    if (append_basic_i64(&it, pos_us)) mpris_flush_send(h, m);
    dbus_message_unref(m);
}

int mpris_is_player_prop(const char *p) {
    for (size_t i = 0; i < sizeof PLAYER_PROPS / sizeof *PLAYER_PROPS; i++)
        if (!strcmp(p, PLAYER_PROPS[i])) return 1;
    return 0;
}

int mpris_is_root_prop(const char *p) {
    for (size_t i = 0; i < sizeof ROOT_PROPS / sizeof *ROOT_PROPS; i++)
        if (!strcmp(p, ROOT_PROPS[i])) return 1;
    return 0;
}

const char *mpris_prop_sig(int player, const char *p) {
    if (player) {
        if (!strcmp(p, "PlaybackStatus") || !strcmp(p, "LoopStatus")) return "s";
        if (!strcmp(p, "Metadata")) return "a{sv}";
        if (!strcmp(p, "Position")) return "x";
        if (!strcmp(p, "Volume") || !strcmp(p, "Rate") || !strcmp(p, "MinimumRate") || !strcmp(p, "MaximumRate"))
            return "d";
        if (!strcmp(p, "Shuffle") || !strcmp(p, "CanPlay") || !strcmp(p, "CanPause") || !strcmp(p, "CanGoNext") ||
            !strcmp(p, "CanGoPrevious") || !strcmp(p, "CanSeek") || !strcmp(p, "CanControl"))
            return "b";
        return NULL;
    }
    if (!strcmp(p, "Identity") || !strcmp(p, "DesktopEntry")) return "s";
    if (!strcmp(p, "CanQuit") || !strcmp(p, "CanRaise") || !strcmp(p, "HasTrackList")) return "b";
    if (!strcmp(p, "SupportedUriSchemes") || !strcmp(p, "SupportedMimeTypes")) return "as";
    return NULL;
}

static const char *status_str(Handle *h) {
    if (h->status == STATUS_PLAYING) return "Playing";
    if (h->status == STATUS_PAUSED) return "Paused";
    return "Stopped";
}

static const char *loop_str(Handle *h) {
    if (h->loop_status == LOOP_PLAYLIST) return "Playlist";
    if (h->loop_status == LOOP_TRACK) return "Track";
    return "None";
}

int mpris_append_all_props(Handle *h, DBusMessageIter *dict, int player) {
    const char *const *props = player ? PLAYER_PROPS : ROOT_PROPS;
    size_t n = player ? sizeof PLAYER_PROPS / sizeof *PLAYER_PROPS : sizeof ROOT_PROPS / sizeof *ROOT_PROPS;
    for (size_t i = 0; i < n; i++) {
        if (!append_dict_entry(h, dict, player, props[i])) return 0;
    }
    return 1;
}
