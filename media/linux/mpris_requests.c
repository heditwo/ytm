// Answers what other programs ask, and queues their commands for the app.
#include "mpris.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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

static void send_reply(Handle *h, DBusMessage *req) {
    DBusMessage *r = dbus_message_new_method_return(req);
    if (!r) return;
    mpris_flush_send(h, r);
    dbus_message_unref(r);
}

static void send_error(Handle *h, DBusMessage *req, const char *name, const char *text) {
    DBusMessage *r = dbus_message_new_error(req, name, text);
    if (!r) return;
    mpris_flush_send(h, r);
    dbus_message_unref(r);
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
    if (root || !mpris_is_player_prop(prop)) {
        if (root && mpris_is_root_prop(prop)) {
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
            volume = mpris_clean_volume(volume);
            int changed = h->volume != volume;
            h->volume = volume;
            queue_cmd_str(h, CMD_SET_VOLUME, 0, volume, NULL);
            send_reply(h, msg);
            if (changed) {
                const char *changed_props[] = {"Volume"};
                mpris_emit_props_changed(h, 1, changed_props, 1);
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
            mpris_emit_props_changed(h, 1, changed_props, 1);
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
            mpris_emit_props_changed(h, 1, changed_props, 1);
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
    const char *sig = (player || root) ? mpris_prop_sig(player, prop) : NULL;
    if (!sig) {
        send_error(h, msg, "org.freedesktop.DBus.Error.UnknownProperty", "Unknown property");
        return;
    }
    DBusMessage *r = dbus_message_new_method_return(msg);
    if (!r) return;
    DBusMessageIter it, v;
    dbus_message_iter_init_append(r, &it);
    if (dbus_message_iter_open_container(&it, DBUS_TYPE_VARIANT, sig, &v)) {
        if (mpris_append_prop_value(h, &v, player, prop)) {
            if (dbus_message_iter_close_container(&it, &v)) mpris_flush_send(h, r);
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
        ok = mpris_append_all_props(h, &dict, player);
        if (ok) ok = dbus_message_iter_close_container(&it, &dict) ? 1 : 0;
        else dbus_message_iter_abandon_container(&it, &dict);
    }
    if (ok) mpris_flush_send(h, r);
    dbus_message_unref(r);
}

DBusHandlerResult mpris_on_message(DBusConnection *conn, DBusMessage *msg, void *ud) {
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
                const char *xml = INTROSPECT_XML;
                if (dbus_message_iter_append_basic(&it, DBUS_TYPE_STRING, &xml)) mpris_flush_send(h, r);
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
            int64_t cur = mpris_position_us(h);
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
            h->anchor_ns = mpris_now_ns();
            mpris_emit_seeked(h, mpris_position_us(h));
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
            h->anchor_ns = mpris_now_ns();
            mpris_emit_seeked(h, pos);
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
