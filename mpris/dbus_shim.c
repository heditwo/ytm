#include <dbus/dbus.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define MPRIS_PATH "/org/mpris/MediaPlayer2"
#define MPRIS_NAME "org.mpris.MediaPlayer2.ytm"
#define ROOT_IFACE "org.mpris.MediaPlayer2"
#define PLAYER_IFACE "org.mpris.MediaPlayer2.Player"
#define PROPS_IFACE "org.freedesktop.DBus.Properties"
#define INTROSPECT_IFACE "org.freedesktop.DBus.Introspectable"
#define PEER_IFACE "org.freedesktop.DBus.Peer"

/* Seek offsets and positions from D-Bus are client-controlled i64 values; cap internal
   positions at 1e15 us (about 31 years) so extrapolation cannot overflow. */
#define MAX_POSITION_US 1000000000000000LL

enum { CMD_NONE = 0, CMD_PLAY = 1, CMD_PAUSE = 2, CMD_TOGGLE = 3, CMD_STOP = 4,
       CMD_NEXT = 5, CMD_PREVIOUS = 6, CMD_SEEK = 7, CMD_SET_POSITION = 8,
       CMD_SET_VOLUME = 9, CMD_SET_SHUFFLE = 10, CMD_SET_LOOP = 11,
       CMD_RAISE = 12, CMD_QUIT = 13, CMD_OPEN_TRACK = 14 };
enum { STATUS_STOPPED = 0, STATUS_PLAYING = 1, STATUS_PAUSED = 2 };
enum { LOOP_NONE = 0, LOOP_PLAYLIST = 1, LOOP_TRACK = 2 };

#define TITLE_MAX 512
#define ARTISTS_MAX 1024
#define ALBUM_MAX 512
#define ART_MAX 1024
#define TRACK_MAX 512
#define ADDR_MAX 1024
#define QMAX 64

/* MediaControls.Live is called from one thread only (the app UI thread); see mpris.blood. */

typedef struct {
    int32_t cmd;
    int64_t iarg;
    double darg;
    char sarg[TRACK_MAX];
} Pending;

typedef struct {
    DBusConnection *conn;
    char address[ADDR_MAX];
    int32_t status;
    int64_t base_us;
    int64_t anchor_ns;
    int64_t duration_us;
    char track_id[TRACK_MAX];
    char title[TITLE_MAX];
    char artists[ARTISTS_MAX];
    char album[ALBUM_MAX];
    char art_url[ART_MAX];
    char track_path[TRACK_MAX];
    int32_t has_album;
    int32_t has_art;
    double volume;
    int32_t shuffle;
    int32_t loop_status;
    int32_t can_next;
    int32_t can_prev;
    uint64_t reconnects;
    Pending q[QMAX];
    uint32_t ncmd;
    int64_t last_arg;
    double last_darg;
    char last_sarg[TRACK_MAX];
} Handle;

static const char *status_str(Handle *h);
static const char *loop_str(Handle *h);
static const char *prop_sig(int player, const char *p);
static int append_prop_value(Handle *h, DBusMessageIter *v, int player, const char *p);

static const char INTROSPECT_XML[] =
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n"
    "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n"
    "<node>\n"
    "  <interface name=\"org.freedesktop.DBus.Introspectable\">\n"
    "    <method name=\"Introspect\"><arg name=\"xml\" type=\"s\" direction=\"out\"/></method>\n"
    "  </interface>\n"
    "  <interface name=\"org.freedesktop.DBus.Peer\">\n"
    "    <method name=\"Ping\"/>\n"
    "    <method name=\"GetMachineId\"><arg name=\"machine_uuid\" type=\"s\" direction=\"out\"/></method>\n"
    "  </interface>\n"
    "  <interface name=\"org.freedesktop.DBus.Properties\">\n"
    "    <method name=\"Get\"><arg name=\"interface_name\" type=\"s\" direction=\"in\"/><arg name=\"property_name\" type=\"s\" direction=\"in\"/><arg name=\"value\" type=\"v\" direction=\"out\"/></method>\n"
    "    <method name=\"GetAll\"><arg name=\"interface_name\" type=\"s\" direction=\"in\"/><arg name=\"properties\" type=\"a{sv}\" direction=\"out\"/></method>\n"
    "    <method name=\"Set\"><arg name=\"interface_name\" type=\"s\" direction=\"in\"/><arg name=\"property_name\" type=\"s\" direction=\"in\"/><arg name=\"value\" type=\"v\" direction=\"in\"/></method>\n"
    "    <signal name=\"PropertiesChanged\"><arg name=\"interface_name\" type=\"s\"/><arg name=\"changed_properties\" type=\"a{sv}\"/><arg name=\"invalidated_properties\" type=\"as\"/></signal>\n"
    "  </interface>\n"
    "  <interface name=\"org.mpris.MediaPlayer2\">\n"
    "    <method name=\"Raise\"/>\n"
    "    <method name=\"Quit\"/>\n"
    "    <property name=\"CanQuit\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanRaise\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"HasTrackList\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"Identity\" type=\"s\" access=\"read\"/>\n"
    "    <property name=\"DesktopEntry\" type=\"s\" access=\"read\"/>\n"
    "    <property name=\"SupportedUriSchemes\" type=\"as\" access=\"read\"/>\n"
    "    <property name=\"SupportedMimeTypes\" type=\"as\" access=\"read\"/>\n"
    "  </interface>\n"
    "  <interface name=\"org.mpris.MediaPlayer2.Player\">\n"
    "    <method name=\"Next\"/>\n"
    "    <method name=\"Previous\"/>\n"
    "    <method name=\"Pause\"/>\n"
    "    <method name=\"PlayPause\"/>\n"
    "    <method name=\"Stop\"/>\n"
    "    <method name=\"Play\"/>\n"
    "    <method name=\"Seek\"><arg name=\"Offset\" type=\"x\" direction=\"in\"/></method>\n"
    "    <method name=\"SetPosition\"><arg name=\"TrackId\" type=\"o\" direction=\"in\"/><arg name=\"Position\" type=\"x\" direction=\"in\"/></method>\n"
    "    <method name=\"OpenUri\"><arg name=\"Uri\" type=\"s\" direction=\"in\"/></method>\n"
    "    <property name=\"PlaybackStatus\" type=\"s\" access=\"read\"/>\n"
    "    <property name=\"LoopStatus\" type=\"s\" access=\"readwrite\"/>\n"
    "    <property name=\"Rate\" type=\"d\" access=\"read\"/>\n"
    "    <property name=\"Shuffle\" type=\"b\" access=\"readwrite\"/>\n"
    "    <property name=\"Metadata\" type=\"a{sv}\" access=\"read\"/>\n"
    "    <property name=\"Volume\" type=\"d\" access=\"readwrite\"/>\n"
    "    <property name=\"Position\" type=\"x\" access=\"read\"/>\n"
    "    <property name=\"MinimumRate\" type=\"d\" access=\"read\"/>\n"
    "    <property name=\"MaximumRate\" type=\"d\" access=\"read\"/>\n"
    "    <property name=\"CanGoNext\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanGoPrevious\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanPlay\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanPause\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanSeek\" type=\"b\" access=\"read\"/>\n"
    "    <property name=\"CanControl\" type=\"b\" access=\"read\"/>\n"
    "    <signal name=\"Seeked\"><arg name=\"Position\" type=\"x\"/></signal>\n"
    "  </interface>\n"
    "</node>\n";

static int64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

static void copy_bytes(char *out, size_t cap, const uint8_t *p, size_t n) {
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

static void make_track_path(char *out, size_t cap, const uint8_t *id, size_t n) {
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

static double clean_volume(double v) {
    if (!isfinite(v)) return 0.0;
    if (v < 0.0) return 0.0;
    if (v > 1.0) return 1.0;
    return v;
}

static int connected(Handle *h) {
    return h && h->conn && dbus_connection_get_is_connected(h->conn);
}

static int64_t position_us(Handle *h) {
    if (h->status == STATUS_STOPPED) return 0;
    int64_t pos = h->base_us;
    if (pos < 0) pos = 0;
    if (pos > MAX_POSITION_US) pos = MAX_POSITION_US;
    if (h->status == STATUS_PLAYING) {
        int64_t d = now_ns() - h->anchor_ns;
        if (d > 0) {
            int64_t add = d / 1000;
            if (add > MAX_POSITION_US - pos) pos = MAX_POSITION_US;
            else pos += add;
        }
    }
    if (h->duration_us >= 0 && h->duration_us < pos) pos = h->duration_us;
    return pos < 0 ? 0 : pos;
}

static int flush_send(Handle *h, DBusMessage *m) {
    if (!connected(h) || !m) return 0;
    if (!dbus_connection_send(h->conn, m, NULL)) return 0;
    dbus_connection_flush(h->conn);
    return 1;
}

static void send_reply(Handle *h, DBusMessage *req) {
    DBusMessage *r = dbus_message_new_method_return(req);
    if (!r) return;
    flush_send(h, r);
    dbus_message_unref(r);
}

static void send_error(Handle *h, DBusMessage *req, const char *name, const char *text) {
    DBusMessage *r = dbus_message_new_error(req, name, text);
    if (!r) return;
    flush_send(h, r);
    dbus_message_unref(r);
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

static int append_prop_value(Handle *h, DBusMessageIter *v, int player, const char *p) {
    if (player) {
        if (!strcmp(p, "PlaybackStatus")) return append_basic_str(v, status_str(h));
        if (!strcmp(p, "LoopStatus")) return append_basic_str(v, loop_str(h));
        if (!strcmp(p, "Metadata")) return append_metadata(h, v);
        if (!strcmp(p, "Position")) return append_basic_i64(v, position_us(h));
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
    const char *sig = prop_sig(player, p);
    if (!sig) return 1;
    DBusMessageIter e, v;
    if (!dict_open(dict, &e, &v, p, sig)) return 0;
    if (!append_prop_value(h, &v, player, p)) {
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

static int emit_props_changed(Handle *h, int player, const char *const *props, int n) {
    if (!connected(h)) return 0;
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
    int sent = ok ? flush_send(h, m) : 0;
    dbus_message_unref(m);
    return sent;
}

static void emit_seeked(Handle *h, int64_t pos_us) {
    if (!connected(h)) return;
    DBusMessage *m = dbus_message_new_signal(MPRIS_PATH, PLAYER_IFACE, "Seeked");
    if (!m) return;
    DBusMessageIter it;
    dbus_message_iter_init_append(m, &it);
    if (append_basic_i64(&it, pos_us)) flush_send(h, m);
    dbus_message_unref(m);
}

static int is_player_prop(const char *p) {
    for (size_t i = 0; i < sizeof PLAYER_PROPS / sizeof *PLAYER_PROPS; i++)
        if (!strcmp(p, PLAYER_PROPS[i])) return 1;
    return 0;
}

static int is_root_prop(const char *p) {
    for (size_t i = 0; i < sizeof ROOT_PROPS / sizeof *ROOT_PROPS; i++)
        if (!strcmp(p, ROOT_PROPS[i])) return 1;
    return 0;
}

static const char *prop_sig(int player, const char *p) {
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

static void queue_cmd_str(Handle *h, int32_t cmd, int64_t iarg, double darg, const char *sarg) {
    if (h->ncmd >= QMAX) return;
    Pending *p = &h->q[h->ncmd++];
    p->cmd = cmd;
    p->iarg = iarg;
    p->darg = darg;
    if (sarg) {
        strncpy(p->sarg, sarg, TRACK_MAX - 1);
        p->sarg[TRACK_MAX - 1] = 0;
    } else {
        p->sarg[0] = 0;
    }
}

static void queue_cmd(Handle *h, int32_t cmd, int64_t arg) {
    queue_cmd_str(h, cmd, arg, 0.0, NULL);
}

static int parse_watch_uri(const char *uri, char *out, size_t cap) {
    const char *p = uri;
    if (!strncmp(p, "https://", 8)) p += 8;
    else if (!strncmp(p, "http://", 7)) p += 7;
    else return 0;
    const char *host_end = strchr(p, '/');
    if (!host_end) return 0;
    size_t hlen = (size_t)(host_end - p);
    const char *want = "music.youtube.com";
    if (hlen != strlen(want) || strncmp(p, want, hlen) != 0) return 0;
    if (strncmp(host_end, "/watch", 6) != 0) return 0;
    char after = host_end[6];
    if (after != '?' && after != '#' && after != 0) return 0;
    const char *q = strchr(host_end, '?');
    if (!q) return 0;
    const char *end = q + 1;
    while (*end && *end != '#') end++;
    const char *s = q + 1;
    while (s < end) {
        const char *amp = memchr(s, '&', (size_t)(end - s));
        const char *pe = amp ? amp : end;
        if (pe - s > 2 && s[0] == 'v' && s[1] == '=') {
            size_t vlen = (size_t)(pe - s - 2);
            if (vlen > 0 && vlen < cap) {
                memcpy(out, s + 2, vlen);
                out[vlen] = 0;
                return 1;
            }
        }
        if (!amp) break;
        s = amp + 1;
    }
    return 0;
}

static DBusHandlerResult handle_set(Handle *h, DBusMessage *msg) {
    DBusMessageIter it, var;
    if (!dbus_message_iter_init(msg, &it) || dbus_message_iter_get_arg_type(&it) != DBUS_TYPE_STRING) {
        send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected interface and property strings");
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    const char *ri = NULL;
    dbus_message_iter_get_basic(&it, &ri);
    if (!dbus_message_iter_next(&it) || dbus_message_iter_get_arg_type(&it) != DBUS_TYPE_STRING) {
        send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected interface and property strings");
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    const char *prop = NULL;
    dbus_message_iter_get_basic(&it, &prop);
    if (!dbus_message_iter_next(&it) || dbus_message_iter_get_arg_type(&it) != DBUS_TYPE_VARIANT) {
        send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected a variant value");
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    dbus_message_iter_recurse(&it, &var);

    int player = !strcmp(ri, PLAYER_IFACE);
    int root = !strcmp(ri, ROOT_IFACE);
    if (!player && !root) {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownInterface", "Unknown interface");
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if (root || !is_player_prop(prop)) {
        if (root && is_root_prop(prop)) {
            send_error(h, msg, "org.freedesktop.DBus.Error.PropertyReadOnly", "Property is read-only");
        } else {
            send_error(h, msg, "org.freedesktop.DBus.Error.UnknownProperty", "Unknown property");
        }
        return DBUS_HANDLER_RESULT_HANDLED;
    }

    if (!strcmp(prop, "Volume")) {
        if (dbus_message_iter_get_arg_type(&var) != DBUS_TYPE_DOUBLE) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Volume is a double");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        double volume = 0.0;
        dbus_message_iter_get_basic(&var, &volume);
        if (isfinite(volume)) {
            volume = clean_volume(volume);
            int changed = h->volume != volume;
            h->volume = volume;
            queue_cmd_str(h, CMD_SET_VOLUME, 0, volume, NULL);
            send_reply(h, msg);
            if (changed) {
                const char *changed_props[] = {"Volume"};
                emit_props_changed(h, 1, changed_props, 1);
            }
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        send_reply(h, msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if (!strcmp(prop, "Shuffle")) {
        if (dbus_message_iter_get_arg_type(&var) != DBUS_TYPE_BOOLEAN) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Shuffle is a boolean");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        dbus_bool_t on = FALSE;
        dbus_message_iter_get_basic(&var, &on);
        int32_t val = on ? 1 : 0;
        int changed = h->shuffle != val;
        h->shuffle = val;
        queue_cmd(h, CMD_SET_SHUFFLE, val);
        send_reply(h, msg);
        if (changed) {
            const char *changed_props[] = {"Shuffle"};
            emit_props_changed(h, 1, changed_props, 1);
        }
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if (!strcmp(prop, "LoopStatus")) {
        if (dbus_message_iter_get_arg_type(&var) != DBUS_TYPE_STRING) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "LoopStatus is a string");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        const char *value = NULL;
        dbus_message_iter_get_basic(&var, &value);
        int32_t mode = -1;
        if (value && !strcmp(value, "None")) mode = LOOP_NONE;
        else if (value && !strcmp(value, "Playlist")) mode = LOOP_PLAYLIST;
        else if (value && !strcmp(value, "Track")) mode = LOOP_TRACK;
        if (mode < 0) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "bad LoopStatus value");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        int changed = h->loop_status != mode;
        h->loop_status = mode;
        queue_cmd(h, CMD_SET_LOOP, mode);
        send_reply(h, msg);
        if (changed) {
            const char *changed_props[] = {"LoopStatus"};
            emit_props_changed(h, 1, changed_props, 1);
        }
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    send_error(h, msg, "org.freedesktop.DBus.Error.PropertyReadOnly", "Property is read-only");
    return DBUS_HANDLER_RESULT_HANDLED;
}

static void handle_get(Handle *h, DBusMessage *msg) {
    const char *ri = NULL;
    const char *prop = NULL;
    if (!dbus_message_get_args(msg, NULL, DBUS_TYPE_STRING, &ri, DBUS_TYPE_STRING, &prop, DBUS_TYPE_INVALID)) {
        send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected interface and property strings");
        return;
    }
    int player = !strcmp(ri, PLAYER_IFACE);
    int root = !strcmp(ri, ROOT_IFACE);
    const char *sig = (player || root) ? prop_sig(player, prop) : NULL;
    if (!sig) {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownProperty", "Unknown property");
        return;
    }
    DBusMessage *r = dbus_message_new_method_return(msg);
    if (!r) return;
    DBusMessageIter it, v;
    dbus_message_iter_init_append(r, &it);
    if (dbus_message_iter_open_container(&it, DBUS_TYPE_VARIANT, sig, &v)) {
        if (append_prop_value(h, &v, player, prop)) {
            if (dbus_message_iter_close_container(&it, &v)) flush_send(h, r);
        } else {
            dbus_message_iter_abandon_container(&it, &v);
        }
    }
    dbus_message_unref(r);
}

static void handle_get_all(Handle *h, DBusMessage *msg) {
    const char *ri = NULL;
    if (!dbus_message_get_args(msg, NULL, DBUS_TYPE_STRING, &ri, DBUS_TYPE_INVALID)) {
        send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected interface string");
        return;
    }
    int player = !strcmp(ri, PLAYER_IFACE);
    int root = !strcmp(ri, ROOT_IFACE);
    if (!player && !root) {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownInterface", "Unknown interface");
        return;
    }
    DBusMessage *r = dbus_message_new_method_return(msg);
    if (!r) return;
    DBusMessageIter it, dict;
    dbus_message_iter_init_append(r, &it);
    int ok = dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
    if (ok) {
        if (player) {
            for (size_t i = 0; i < sizeof PLAYER_PROPS / sizeof *PLAYER_PROPS && ok; i++)
                ok = append_dict_entry(h, &dict, 1, PLAYER_PROPS[i]);
        } else {
            for (size_t i = 0; i < sizeof ROOT_PROPS / sizeof *ROOT_PROPS && ok; i++)
                ok = append_dict_entry(h, &dict, 0, ROOT_PROPS[i]);
        }
        if (ok) ok = dbus_message_iter_close_container(&it, &dict) ? 1 : 0;
        else dbus_message_iter_abandon_container(&it, &dict);
    }
    if (ok) flush_send(h, r);
    dbus_message_unref(r);
}

static DBusHandlerResult on_message(DBusConnection *conn, DBusMessage *msg, void *ud) {
    (void)conn;
    Handle *h = ud;
    if (dbus_message_get_type(msg) != DBUS_MESSAGE_TYPE_METHOD_CALL)
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    const char *iface = dbus_message_get_interface(msg);
    const char *member = dbus_message_get_member(msg);
    if (!iface || !member) return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;

    if (!strcmp(iface, INTROSPECT_IFACE)) {
        if (!strcmp(member, "Introspect")) {
            DBusMessage *r = dbus_message_new_method_return(msg);
            if (r) {
                DBusMessageIter it;
                dbus_message_iter_init_append(r, &it);
                if (append_basic_str(&it, INTROSPECT_XML)) flush_send(h, r);
                dbus_message_unref(r);
            }
        } else {
            send_error(h, msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
        }
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if (!strcmp(iface, PEER_IFACE)) {
        if (!strcmp(member, "Ping")) {
            send_reply(h, msg);
        } else {
            send_error(h, msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
        }
        return DBUS_HANDLER_RESULT_HANDLED;
    }

    if (!strcmp(iface, PROPS_IFACE)) {
        if (!strcmp(member, "Get")) handle_get(h, msg);
        else if (!strcmp(member, "GetAll")) handle_get_all(h, msg);
        else if (!strcmp(member, "Set")) handle_set(h, msg);
        else send_error(h, msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
        return DBUS_HANDLER_RESULT_HANDLED;
    }

    if (!strcmp(iface, ROOT_IFACE)) {
        if (!strcmp(member, "Raise")) {
            queue_cmd(h, CMD_RAISE, 0);
        } else if (!strcmp(member, "Quit")) {
            queue_cmd(h, CMD_QUIT, 0);
        } else {
            send_error(h, msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        send_reply(h, msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    }

    if (strcmp(iface, PLAYER_IFACE)) {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownInterface", "Unknown interface");
        return DBUS_HANDLER_RESULT_HANDLED;
    }

    if (!strcmp(member, "Play")) queue_cmd(h, CMD_PLAY, 0);
    else if (!strcmp(member, "Pause")) queue_cmd(h, CMD_PAUSE, 0);
    else if (!strcmp(member, "PlayPause")) queue_cmd(h, CMD_TOGGLE, 0);
    else if (!strcmp(member, "Stop")) queue_cmd(h, CMD_STOP, 0);
    else if (!strcmp(member, "Next")) queue_cmd(h, CMD_NEXT, 0);
    else if (!strcmp(member, "Previous")) queue_cmd(h, CMD_PREVIOUS, 0);
    else if (!strcmp(member, "Seek")) {
        dbus_int64_t off_dbus = 0;
        if (!dbus_message_get_args(msg, NULL, DBUS_TYPE_INT64, &off_dbus, DBUS_TYPE_INVALID)) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected int64 offset");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        int64_t off = (int64_t)off_dbus;
        if (off != 0 && h->status != STATUS_STOPPED) {
            int64_t cur = position_us(h);
            int64_t cap = MAX_POSITION_US;
            if (h->duration_us >= 0 && h->duration_us < cap) cap = h->duration_us;
            if (cur > cap) cur = cap;
            int64_t target;
            if (off > 0) {
                uint64_t step = (uint64_t)off;
                if (step >= (uint64_t)(cap - cur)) target = cap;
                else target = cur + (int64_t)step;
            } else {
                uint64_t step = (uint64_t)(-(off + 1)) + 1u;
                if (step >= (uint64_t)cur) target = 0;
                else target = cur - (int64_t)step;
            }
            h->base_us = target;
            h->anchor_ns = now_ns();
            emit_seeked(h, position_us(h));
            queue_cmd(h, CMD_SEEK, off);
        }
        send_reply(h, msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    } else if (!strcmp(member, "SetPosition")) {
        const char *tid = NULL;
        dbus_int64_t pos_dbus = 0;
        if (!dbus_message_get_args(msg, NULL, DBUS_TYPE_OBJECT_PATH, &tid, DBUS_TYPE_INT64, &pos_dbus,
                                   DBUS_TYPE_INVALID)) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected object path and int64 position");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        int64_t pos = (int64_t)pos_dbus;
        if (tid && pos >= 0 && pos <= MAX_POSITION_US && h->status != STATUS_STOPPED && !strcmp(tid, h->track_path) &&
            (h->duration_us < 0 || pos <= h->duration_us)) {
            h->base_us = pos;
            h->anchor_ns = now_ns();
            emit_seeked(h, pos);
            queue_cmd(h, CMD_SET_POSITION, pos);
        }
        send_reply(h, msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    } else if (!strcmp(member, "OpenUri")) {
        const char *uri = NULL;
        if (!dbus_message_get_args(msg, NULL, DBUS_TYPE_STRING, &uri, DBUS_TYPE_INVALID)) {
            send_error(h, msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected URI string");
            return DBUS_HANDLER_RESULT_HANDLED;
        }
        char id[TRACK_MAX];
        if (uri && parse_watch_uri(uri, id, sizeof id)) queue_cmd_str(h, CMD_OPEN_TRACK, 0, 0.0, id);
        send_reply(h, msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    } else {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    send_reply(h, msg);
    return DBUS_HANDLER_RESULT_HANDLED;
}

static const DBusObjectPathVTable VTABLE = {NULL, on_message, NULL, NULL, NULL, NULL};

static void close_conn(DBusConnection *conn) {
    if (!conn) return;
    dbus_connection_close(conn);
    dbus_connection_unref(conn);
}

static int open_connection(Handle *h) {
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *conn = NULL;
    if (h->address[0]) {
        conn = dbus_connection_open_private(h->address, &err);
        if (!conn) {
            if (dbus_error_is_set(&err)) dbus_error_free(&err);
            return 0;
        }
        if (!dbus_bus_register(conn, &err)) {
            if (dbus_error_is_set(&err)) dbus_error_free(&err);
            close_conn(conn);
            return 0;
        }
    } else {
        conn = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
        if (!conn) {
            if (dbus_error_is_set(&err)) dbus_error_free(&err);
            return 0;
        }
    }
    dbus_connection_set_exit_on_disconnect(conn, FALSE);
    if (!dbus_connection_register_object_path(conn, MPRIS_PATH, &VTABLE, h)) {
        close_conn(conn);
        return 0;
    }
    // After an update the old process can still own the name. The bus hands it over when that one ends.
    int ret = dbus_bus_request_name(conn, MPRIS_NAME, 0, &err);
    if (dbus_error_is_set(&err) ||
        (ret != DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER && ret != DBUS_REQUEST_NAME_REPLY_ALREADY_OWNER &&
         ret != DBUS_REQUEST_NAME_REPLY_IN_QUEUE)) {
        if (dbus_error_is_set(&err)) dbus_error_free(&err);
        dbus_connection_unregister_object_path(conn, MPRIS_PATH);
        close_conn(conn);
        return 0;
    }
    dbus_connection_flush(conn);
    h->conn = conn;
    return 1;
}

static int try_reconnect(Handle *h) {
    if (h->conn) {
        if (dbus_connection_get_is_connected(h->conn)) return 1;
        close_conn(h->conn);
        h->conn = NULL;
    }
    if (!open_connection(h)) return 0;
    h->reconnects++;
    static const char *const props[] = {"PlaybackStatus", "Metadata", "Volume", "Shuffle", "LoopStatus",
                                        "CanGoNext", "CanGoPrevious", "CanSeek"};
    emit_props_changed(h, 1, props, (int)(sizeof props / sizeof *props));
    return 1;
}

uint64_t ytm_media_open(const uint8_t *addr, size_t alen) {
    Handle *h = calloc(1, sizeof *h);
    if (!h) return 0;
    if (alen > 0 && addr) copy_bytes(h->address, sizeof h->address, addr, alen);
    h->status = STATUS_STOPPED;
    h->duration_us = -1;
    h->volume = 1.0;
    h->shuffle = 0;
    h->loop_status = LOOP_NONE;
    h->can_next = 1;
    h->can_prev = 1;
    h->anchor_ns = now_ns();
    make_track_path(h->track_path, sizeof h->track_path, (const uint8_t *)"", 0);
    if (!open_connection(h)) {
        free(h);
        return 0;
    }
    return (uint64_t)(uintptr_t)h;
}

void ytm_media_close(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    if (h->conn) {
        if (dbus_connection_get_is_connected(h->conn)) {
            DBusError err;
            dbus_error_init(&err);
            dbus_bus_release_name(h->conn, MPRIS_NAME, &err);
            if (dbus_error_is_set(&err)) dbus_error_free(&err);
            dbus_connection_unregister_object_path(h->conn, MPRIS_PATH);
            dbus_connection_flush(h->conn);
        }
        close_conn(h->conn);
        h->conn = NULL;
    }
    free(h);
}

int32_t ytm_media_fd(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    int fd = -1;
    if (h && h->conn) dbus_connection_get_unix_fd(h->conn, &fd);
    return (int32_t)fd;
}

int32_t ytm_media_is_connected(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    return connected(h) ? 1 : 0;
}

uint64_t ytm_media_reconnects(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    return h ? h->reconnects : 0;
}

int32_t ytm_media_poll(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return CMD_NONE;
    if (!connected(h)) {
        if (!try_reconnect(h)) return CMD_NONE;
    }
    if (!dbus_connection_read_write(h->conn, 0)) {
        if (!try_reconnect(h)) return CMD_NONE;
    } else {
        while (dbus_connection_dispatch(h->conn) == DBUS_DISPATCH_DATA_REMAINS) {}
        dbus_connection_flush(h->conn);
    }
    if (h->ncmd == 0) return CMD_NONE;
    Pending *p = &h->q[0];
    int32_t c = p->cmd;
    h->last_arg = p->iarg;
    h->last_darg = p->darg;
    strncpy(h->last_sarg, p->sarg, TRACK_MAX - 1);
    h->last_sarg[TRACK_MAX - 1] = 0;
    h->ncmd--;
    if (h->ncmd > 0) memmove(h->q, h->q + 1, (size_t)h->ncmd * sizeof h->q[0]);
    return c;
}

int64_t ytm_media_arg(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    return h ? h->last_arg : 0;
}

double ytm_media_arg_double(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    return h ? h->last_darg : 0.0;
}

int32_t ytm_media_arg_str(uint64_t u, uint8_t *buf, size_t cap) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h || !buf || cap == 0) return 0;
    size_t n = strlen(h->last_sarg);
    if (n > cap - 1) n = cap - 1;
    if (n > 0) memcpy(buf, h->last_sarg, n);
    buf[n] = 0;
    return (int32_t)n;
}

void ytm_media_set_metadata(uint64_t u, const uint8_t *id, size_t idn, const uint8_t *title, size_t tn,
                           const uint8_t *artists, size_t an, const uint8_t *album, size_t albn, int32_t has_album,
                           int64_t duration_us, const uint8_t *art, size_t artn, int32_t has_art) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    if (duration_us < 0) duration_us = -1;
    char new_id[TRACK_MAX], new_title[TITLE_MAX], new_artists[ARTISTS_MAX], new_album[ALBUM_MAX], new_art[ART_MAX];
    char new_path[TRACK_MAX];
    copy_bytes(new_id, sizeof new_id, id, idn);
    copy_bytes(new_title, sizeof new_title, title, tn);
    copy_bytes(new_artists, sizeof new_artists, artists, an);
    copy_bytes(new_album, sizeof new_album, album, albn);
    copy_bytes(new_art, sizeof new_art, art, artn);
    make_track_path(new_path, sizeof new_path, (const uint8_t *)new_id, strlen(new_id));
    int ha = has_album ? 1 : 0;
    int hrt = has_art ? 1 : 0;
    int can_seek_old = h->duration_us >= 0;
    int changed = strcmp(new_id, h->track_id) != 0 || strcmp(new_title, h->title) != 0 ||
                  strcmp(new_artists, h->artists) != 0 || h->has_album != ha || strcmp(new_album, h->album) != 0 ||
                  h->duration_us != duration_us || h->has_art != hrt || strcmp(new_art, h->art_url) != 0;
    if (!changed) return;
    int track_changed = strcmp(new_id, h->track_id) != 0;
    strcpy(h->track_id, new_id);
    strcpy(h->track_path, new_path);
    strcpy(h->title, new_title);
    strcpy(h->artists, new_artists);
    strcpy(h->album, new_album);
    strcpy(h->art_url, new_art);
    h->has_album = ha;
    h->has_art = hrt;
    h->duration_us = duration_us;
    if (track_changed) {
        h->base_us = 0;
        h->anchor_ns = now_ns();
    }
    const char *props[2];
    int n = 0;
    props[n++] = "Metadata";
    if (can_seek_old != (h->duration_us >= 0)) props[n++] = "CanSeek";
    emit_props_changed(h, 1, props, n);
}

void ytm_media_set_playback(uint64_t u, int32_t playing, double position_secs) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int64_t old_pos = position_us(h);
    int32_t old_status = h->status;
    double secs = (isfinite(position_secs) && position_secs > 0.0) ? position_secs : 0.0;
    double max_secs = (double)MAX_POSITION_US / 1000000.0;
    if (secs > max_secs) secs = max_secs;
    int64_t base = (int64_t)(secs * 1000000.0 + 0.5);
    if (base < 0) base = 0;
    if (base > MAX_POSITION_US) base = MAX_POSITION_US;
    h->status = playing ? STATUS_PLAYING : STATUS_PAUSED;
    h->base_us = base;
    h->anchor_ns = now_ns();
    if (old_status != h->status) {
        const char *changed[] = {"PlaybackStatus"};
        emit_props_changed(h, 1, changed, 1);
    } else {
        int64_t new_pos = position_us(h);
        int64_t diff = new_pos - old_pos;
        if (diff >= 250000 || diff <= -250000) emit_seeked(h, new_pos);
    }
}

void ytm_media_set_stopped(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int32_t old_status = h->status;
    h->status = STATUS_STOPPED;
    h->base_us = 0;
    h->anchor_ns = now_ns();
    if (old_status != STATUS_STOPPED) {
        const char *changed[] = {"PlaybackStatus"};
        emit_props_changed(h, 1, changed, 1);
    }
}

void ytm_media_set_volume(uint64_t u, double volume) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    double v = clean_volume(volume);
    if (h->volume == v) return;
    h->volume = v;
    const char *changed[] = {"Volume"};
    emit_props_changed(h, 1, changed, 1);
}

void ytm_media_set_shuffle(uint64_t u, int32_t shuffle) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int32_t v = shuffle ? 1 : 0;
    if (h->shuffle == v) return;
    h->shuffle = v;
    const char *changed[] = {"Shuffle"};
    emit_props_changed(h, 1, changed, 1);
}

void ytm_media_set_loop_status(uint64_t u, int32_t status) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    if (status < LOOP_NONE || status > LOOP_TRACK) return;
    if (h->loop_status == status) return;
    h->loop_status = status;
    const char *changed[] = {"LoopStatus"};
    emit_props_changed(h, 1, changed, 1);
}

void ytm_media_set_queue(uint64_t u, int32_t can_next, int32_t can_prev) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int32_t nn = can_next ? 1 : 0;
    int32_t np = can_prev ? 1 : 0;
    const char *changed[2];
    int n = 0;
    if (h->can_next != nn) {
        h->can_next = nn;
        changed[n++] = "CanGoNext";
    }
    if (h->can_prev != np) {
        h->can_prev = np;
        changed[n++] = "CanGoPrevious";
    }
    if (n > 0) emit_props_changed(h, 1, changed, n);
}
