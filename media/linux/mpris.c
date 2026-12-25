// The D-Bus connection of the MPRIS service, and the functions that Blood calls.
#include "mpris.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>

static const DBusObjectPathVTable VTABLE = {NULL, mpris_on_message, NULL, NULL, NULL, NULL};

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
    mpris_emit_props_changed(h, 1, props, (int)(sizeof props / sizeof *props));
    return 1;
}

uint64_t ytm_media_open(const uint8_t *addr, size_t alen) {
    Handle *h = calloc(1, sizeof *h);
    if (!h) return 0;
    if (alen > 0 && addr) mpris_copy_bytes(h->address, sizeof h->address, addr, alen);
    h->status = STATUS_STOPPED;
    h->duration_us = -1;
    h->volume = 1.0;
    h->shuffle = 0;
    h->loop_status = LOOP_NONE;
    h->can_next = 1;
    h->can_prev = 1;
    h->anchor_ns = mpris_now_ns();
    mpris_make_track_path(h->track_path, sizeof h->track_path, (const uint8_t *)"", 0);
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
    return mpris_connected(h) ? 1 : 0;
}

uint64_t ytm_media_reconnects(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    return h ? h->reconnects : 0;
}

int32_t ytm_media_poll(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return CMD_NONE;
    if (!mpris_connected(h)) {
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
    mpris_copy_bytes(new_id, sizeof new_id, id, idn);
    mpris_copy_bytes(new_title, sizeof new_title, title, tn);
    mpris_copy_bytes(new_artists, sizeof new_artists, artists, an);
    mpris_copy_bytes(new_album, sizeof new_album, album, albn);
    mpris_copy_bytes(new_art, sizeof new_art, art, artn);
    mpris_make_track_path(new_path, sizeof new_path, (const uint8_t *)new_id, strlen(new_id));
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
        h->anchor_ns = mpris_now_ns();
    }
    const char *props[2];
    int n = 0;
    props[n++] = "Metadata";
    if (can_seek_old != (h->duration_us >= 0)) props[n++] = "CanSeek";
    mpris_emit_props_changed(h, 1, props, n);
}

void ytm_media_set_playback(uint64_t u, int32_t playing, double position_secs) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int64_t old_pos = mpris_position_us(h);
    int32_t old_status = h->status;
    double secs = (isfinite(position_secs) && position_secs > 0.0) ? position_secs : 0.0;
    double max_secs = (double)MAX_POSITION_US / 1000000.0;
    if (secs > max_secs) secs = max_secs;
    int64_t base = (int64_t)(secs * 1000000.0 + 0.5);
    if (base < 0) base = 0;
    if (base > MAX_POSITION_US) base = MAX_POSITION_US;
    h->status = playing ? STATUS_PLAYING : STATUS_PAUSED;
    h->base_us = base;
    h->anchor_ns = mpris_now_ns();
    if (old_status != h->status) {
        const char *changed[] = {"PlaybackStatus"};
        mpris_emit_props_changed(h, 1, changed, 1);
    } else {
        int64_t new_pos = mpris_position_us(h);
        int64_t diff = new_pos - old_pos;
        if (diff >= 250000 || diff <= -250000) mpris_emit_seeked(h, new_pos);
    }
}

void ytm_media_set_stopped(uint64_t u) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int32_t old_status = h->status;
    h->status = STATUS_STOPPED;
    h->base_us = 0;
    h->anchor_ns = mpris_now_ns();
    if (old_status != STATUS_STOPPED) {
        const char *changed[] = {"PlaybackStatus"};
        mpris_emit_props_changed(h, 1, changed, 1);
    }
}

void ytm_media_set_volume(uint64_t u, double volume) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    double v = mpris_clean_volume(volume);
    if (h->volume == v) return;
    h->volume = v;
    const char *changed[] = {"Volume"};
    mpris_emit_props_changed(h, 1, changed, 1);
}

void ytm_media_set_shuffle(uint64_t u, int32_t shuffle) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    int32_t v = shuffle ? 1 : 0;
    if (h->shuffle == v) return;
    h->shuffle = v;
    const char *changed[] = {"Shuffle"};
    mpris_emit_props_changed(h, 1, changed, 1);
}

void ytm_media_set_loop_status(uint64_t u, int32_t status) {
    Handle *h = (Handle *)(uintptr_t)u;
    if (!h) return;
    if (status < LOOP_NONE || status > LOOP_TRACK) return;
    if (h->loop_status == status) return;
    h->loop_status = status;
    const char *changed[] = {"LoopStatus"};
    mpris_emit_props_changed(h, 1, changed, 1);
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
    if (n > 0) mpris_emit_props_changed(h, 1, changed, n);
}
