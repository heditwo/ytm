// What the MPRIS service knows, and the parts its files share.
#pragma once
#include <dbus/dbus.h>
#include <stdint.h>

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

/* MediaControls.Live is called from one thread only, the UI thread. */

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

// mpris_properties.c
int64_t mpris_now_ns(void);
void mpris_copy_bytes(char *out, size_t cap, const uint8_t *p, size_t n);
void mpris_make_track_path(char *out, size_t cap, const uint8_t *id, size_t n);
double mpris_clean_volume(double v);
int mpris_connected(Handle *h);
int64_t mpris_position_us(Handle *h);
int mpris_flush_send(Handle *h, DBusMessage *m);
int mpris_append_prop_value(Handle *h, DBusMessageIter *v, int player, const char *p);
int mpris_append_all_props(Handle *h, DBusMessageIter *dict, int player);
int mpris_emit_props_changed(Handle *h, int player, const char *const *props, int n);
void mpris_emit_seeked(Handle *h, int64_t pos_us);
int mpris_is_player_prop(const char *p);
int mpris_is_root_prop(const char *p);
const char *mpris_prop_sig(int player, const char *p);

// mpris_requests.c
DBusHandlerResult mpris_on_message(DBusConnection *conn, DBusMessage *msg, void *ud);
