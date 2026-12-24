#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef COBJMACROS
#define COBJMACROS
#endif
#include <windows.h>
#include <objbase.h>
#include <roapi.h>
#include <winstring.h>
#include <windows.foundation.h>
#include <windows.media.h>
#include <windows.storage.streams.h>
#include <systemmediatransportcontrolsinterop.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef __x_ABI_CWindows_CMedia_CISystemMediaTransportControls Smtc;
typedef __x_ABI_CWindows_CMedia_CISystemMediaTransportControls2 Smtc2;
typedef __x_ABI_CWindows_CMedia_CISystemMediaTransportControlsDisplayUpdater Updater;
typedef __x_ABI_CWindows_CMedia_CISystemMediaTransportControlsTimelineProperties Timeline;
typedef __x_ABI_CWindows_CMedia_CIMusicDisplayProperties Music;
typedef __x_ABI_CWindows_CMedia_CIMusicDisplayProperties2 Music2;
typedef __x_ABI_CWindows_CMedia_CISystemMediaTransportControlsButtonPressedEventArgs ButtonArgs;
typedef __x_ABI_CWindows_CMedia_CIPlaybackPositionChangeRequestedEventArgs PositionArgs;
typedef __x_ABI_CWindows_CMedia_CIShuffleEnabledChangeRequestedEventArgs ShuffleArgs;
typedef __x_ABI_CWindows_CMedia_CIAutoRepeatModeChangeRequestedEventArgs RepeatArgs;
typedef __x_ABI_CWindows_CFoundation_CIUriRuntimeClass Uri;
typedef __x_ABI_CWindows_CFoundation_CIUriRuntimeClassFactory UriFactory;
typedef __x_ABI_CWindows_CStorage_CStreams_CIRandomAccessStreamReference StreamRef;
typedef __x_ABI_CWindows_CStorage_CStreams_CIRandomAccessStreamReferenceStatics StreamRefStatics;
typedef __x_ABI_CWindows_CFoundation_CTimeSpan TimeSpan;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CSystemMediaTransportControlsButtonPressedEventArgs ButtonHandler;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CPlaybackPositionChangeRequestedEventArgs PositionHandler;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CShuffleEnabledChangeRequestedEventArgs ShuffleHandler;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CAutoRepeatModeChangeRequestedEventArgs RepeatHandler;

// The Windows.Media IIDs are not in any SDK import library, so they are copied from windows.media.h.
static const IID IID_Smtc = {0x99fa3ff4, 0x1742, 0x42a6, {0x90, 0x2e, 0x08, 0x7d, 0x41, 0xf9, 0x65, 0xec}};
static const IID IID_Smtc2 = {0xea98d2f6, 0x7f3c, 0x4af2, {0xa5, 0x86, 0x72, 0x88, 0x98, 0x08, 0xef, 0xb1}};
static const IID IID_SmtcInterop = {0xddb0472d, 0xc911, 0x4a1f, {0x86, 0xd9, 0xdc, 0x3d, 0x71, 0xa9, 0x5f, 0x5a}};
static const IID IID_Timeline = {0x5125316a, 0xc3a2, 0x475b, {0x85, 0x07, 0x93, 0x53, 0x4d, 0xc8, 0x8f, 0x15}};
static const IID IID_Music2 = {0x00368462, 0x97d3, 0x44b9, {0xb0, 0x0f, 0x00, 0x8a, 0xfc, 0xef, 0xaf, 0x18}};
static const IID IID_UriFactory = {0x44a9796f, 0x723e, 0x4fdf, {0xa2, 0x18, 0x03, 0x3e, 0x75, 0xb0, 0xc0, 0x84}};
static const IID IID_StreamRefStatics = {0x857309dc, 0x3fbf, 0x4e7d, {0x98, 0x6f, 0xef, 0x3b, 0x1a, 0x07, 0xa9, 0x64}};
static const IID IID_ButtonHandler = {0x0557e996, 0x7b23, 0x5bae, {0xaa, 0x81, 0xea, 0x0d, 0x67, 0x11, 0x43, 0xa4}};
static const IID IID_PositionHandler = {0x44e34f15, 0xbdc0, 0x50a7, {0xac, 0xe4, 0x39, 0xe9, 0x1f, 0xb7, 0x53, 0xf1}};
static const IID IID_ShuffleHandler = {0x17ecea80, 0x27e4, 0x5dae, {0xab, 0xb4, 0xc8, 0x58, 0xad, 0x1c, 0x53, 0x07}};
static const IID IID_RepeatHandler = {0xa6214bde, 0x02d5, 0x55b3, {0xab, 0x0d, 0xc6, 0x03, 0x1b, 0xe7, 0x0d, 0xa1}};

// Command codes shared with dbus_shim.c and MediaControls.Live.
enum {
    CMD_NONE = 0,
    CMD_PLAY = 1,
    CMD_PAUSE = 2,
    CMD_STOP = 4,
    CMD_NEXT = 5,
    CMD_PREVIOUS = 6,
    CMD_SET_POSITION = 8,
    CMD_SHUFFLE = 10,
    CMD_LOOP = 11,
};

enum { LOOP_NONE = 0, LOOP_PLAYLIST = 1, LOOP_TRACK = 2 };
enum { QUEUE_CAP = 64 };
enum { REBIND_DELAY_MS = 2000 };
#define TICKS_PER_SECOND 10000000.0

typedef struct {
    int32_t code;
    int64_t arg;
} Command;

// Shared with the event handlers, which Windows can still be running after they are removed.
typedef struct {
    LONG refs;
    SRWLOCK lock;
    uint32_t head;
    uint32_t len;
    Command items[QUEUE_CAP];
} CommandQueue;

static CommandQueue *queue_new(void) {
    CommandQueue *q = calloc(1, sizeof *q);
    if (!q) return NULL;
    q->refs = 1;
    InitializeSRWLock(&q->lock);
    return q;
}

static void queue_retain(CommandQueue *q) { InterlockedIncrement(&q->refs); }

static void queue_release(CommandQueue *q) {
    if (q && InterlockedDecrement(&q->refs) == 0) free(q);
}

static void queue_push(CommandQueue *q, int32_t code, int64_t arg) {
    AcquireSRWLockExclusive(&q->lock);
    if (q->len < QUEUE_CAP) {
        q->items[(q->head + q->len) % QUEUE_CAP] = (Command){code, arg};
        q->len++;
    }
    ReleaseSRWLockExclusive(&q->lock);
}

static bool queue_pop(CommandQueue *q, Command *out) {
    AcquireSRWLockExclusive(&q->lock);
    bool some = q->len > 0;
    if (some) {
        *out = q->items[q->head];
        q->head = (q->head + 1) % QUEUE_CAP;
        q->len--;
    }
    ReleaseSRWLockExclusive(&q->lock);
    return some;
}

typedef enum { ON_BUTTON, ON_POSITION, ON_SHUFFLE, ON_REPEAT } HandlerKind;

typedef struct Handler Handler;

// The four TypedEventHandler interfaces differ only in the type of the args pointer.
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(Handler *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(Handler *);
    ULONG(STDMETHODCALLTYPE *Release)(Handler *);
    HRESULT(STDMETHODCALLTYPE *Invoke)(Handler *, Smtc *, void *);
} HandlerVtbl;

struct Handler {
    const HandlerVtbl *vtbl;
    LONG refs;
    HandlerKind kind;
    const IID *iid;
    CommandQueue *queue;
    IUnknown *marshaler;
};

static ULONG STDMETHODCALLTYPE handler_add_ref(Handler *h) {
    return (ULONG)InterlockedIncrement(&h->refs);
}

static ULONG STDMETHODCALLTYPE handler_release(Handler *h) {
    LONG refs = InterlockedDecrement(&h->refs);
    if (refs == 0) {
        if (h->marshaler) IUnknown_Release(h->marshaler);
        queue_release(h->queue);
        free(h);
    }
    return (ULONG)refs;
}

static HRESULT STDMETHODCALLTYPE handler_query(Handler *h, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = NULL;
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IAgileObject) || IsEqualIID(iid, h->iid)) {
        handler_add_ref(h);
        *out = h;
        return S_OK;
    }
    if (h->marshaler && IsEqualIID(iid, &IID_IMarshal)) return IUnknown_QueryInterface(h->marshaler, iid, out);
    return E_NOINTERFACE;
}

static int32_t button_command(__x_ABI_CWindows_CMedia_CSystemMediaTransportControlsButton button) {
    switch (button) {
    case SystemMediaTransportControlsButton_Play: return CMD_PLAY;
    case SystemMediaTransportControlsButton_Pause: return CMD_PAUSE;
    case SystemMediaTransportControlsButton_Stop: return CMD_STOP;
    case SystemMediaTransportControlsButton_Next: return CMD_NEXT;
    case SystemMediaTransportControlsButton_Previous: return CMD_PREVIOUS;
    default: return CMD_NONE;
    }
}

static HRESULT STDMETHODCALLTYPE handler_invoke(Handler *h, Smtc *sender, void *args) {
    (void)sender;
    if (!args) return S_OK;
    HRESULT hr = S_OK;
    switch (h->kind) {
    case ON_BUTTON: {
        ButtonArgs *a = args;
        __x_ABI_CWindows_CMedia_CSystemMediaTransportControlsButton button;
        hr = a->lpVtbl->get_Button(a, &button);
        if (SUCCEEDED(hr)) {
            int32_t code = button_command(button);
            if (code != CMD_NONE) queue_push(h->queue, code, 0);
        }
        break;
    }
    case ON_POSITION: {
        PositionArgs *a = args;
        TimeSpan at = {0};
        hr = a->lpVtbl->get_RequestedPlaybackPosition(a, &at);
        if (SUCCEEDED(hr)) queue_push(h->queue, CMD_SET_POSITION, at.Duration / 10);
        break;
    }
    case ON_SHUFFLE: {
        ShuffleArgs *a = args;
        boolean on = 0;
        hr = a->lpVtbl->get_RequestedShuffleEnabled(a, &on);
        if (SUCCEEDED(hr)) queue_push(h->queue, CMD_SHUFFLE, on ? 1 : 0);
        break;
    }
    case ON_REPEAT: {
        RepeatArgs *a = args;
        __x_ABI_CWindows_CMedia_CMediaPlaybackAutoRepeatMode mode;
        hr = a->lpVtbl->get_RequestedAutoRepeatMode(a, &mode);
        if (SUCCEEDED(hr)) {
            int64_t loop = mode == MediaPlaybackAutoRepeatMode_Track  ? LOOP_TRACK
                           : mode == MediaPlaybackAutoRepeatMode_List ? LOOP_PLAYLIST
                                                                      : LOOP_NONE;
            queue_push(h->queue, CMD_LOOP, loop);
        }
        break;
    }
    }
    return hr;
}

static const HandlerVtbl HANDLER_VTBL = {handler_query, handler_add_ref, handler_release, handler_invoke};

static Handler *handler_new(HandlerKind kind, const IID *iid, CommandQueue *queue) {
    Handler *h = calloc(1, sizeof *h);
    if (!h) return NULL;
    h->vtbl = &HANDLER_VTBL;
    h->refs = 1;
    h->kind = kind;
    h->iid = iid;
    h->queue = queue;
    queue_retain(queue);
    // Events come from a system thread, so the handler must be callable from any apartment.
    if (FAILED(CoCreateFreeThreadedMarshaler((IUnknown *)h, &h->marshaler))) h->marshaler = NULL;
    return h;
}

typedef struct {
    wchar_t *title;
    wchar_t *artist;
    wchar_t *album;
    wchar_t *art;
    int64_t duration_us;
    bool present;
} Metadata;

typedef struct {
    CommandQueue *queue;
    int64_t arg;
    HWND hwnd;
    ULONGLONG retry_at;
    bool ro_ready;
    uint64_t rebinds;
    Smtc *smtc;
    Smtc2 *smtc2;
    Updater *updater;
    EventRegistrationToken on_button;
    EventRegistrationToken on_position;
    EventRegistrationToken on_shuffle;
    EventRegistrationToken on_repeat;
    Metadata meta;
    __x_ABI_CWindows_CMedia_CMediaPlaybackStatus status;
    double position;
    bool shuffle;
    int32_t loop;
    bool can_next;
    bool can_prev;
} Controls;

static wchar_t *widen(const uint8_t *text, size_t len) {
    if (len == 0 || !text || len > INT_MAX) return calloc(1, sizeof(wchar_t));
    int need = MultiByteToWideChar(CP_UTF8, 0, (const char *)text, (int)len, NULL, 0);
    if (need <= 0) return calloc(1, sizeof(wchar_t));
    wchar_t *out = calloc((size_t)need + 1, sizeof(wchar_t));
    if (out) MultiByteToWideChar(CP_UTF8, 0, (const char *)text, (int)len, out, need);
    return out;
}

static HSTRING hstring(const wchar_t *text) {
    HSTRING out = NULL;
    if (text && *text) WindowsCreateString(text, (UINT32)wcslen(text), &out);
    return out;
}

static HRESULT factory(const wchar_t *class_name, const IID *iid, void **out) {
    HSTRING name = hstring(class_name);
    if (!name) return E_OUTOFMEMORY;
    HRESULT hr = RoGetActivationFactory(name, iid, out);
    WindowsDeleteString(name);
    return hr;
}

static void meta_free(Metadata *m) {
    free(m->title);
    free(m->artist);
    free(m->album);
    free(m->art);
    memset(m, 0, sizeof *m);
}

static BOOL CALLBACK pick_window(HWND hwnd, LPARAM out) {
    if (!IsWindowVisible(hwnd) || GetWindow(hwnd, GW_OWNER)) return TRUE;
    *(HWND *)out = hwnd;
    return FALSE;
}

static HWND app_window(void) {
    HWND found = NULL;
    EnumThreadWindows(GetCurrentThreadId(), pick_window, (LPARAM)&found);
    return found;
}

static StreamRef *open_art(const wchar_t *url) {
    // CreateFromUri rejects file: URLs for unpackaged apps.
    if (!url || (wcsncmp(url, L"https://", 8) != 0 && wcsncmp(url, L"http://", 7) != 0)) return NULL;
    UriFactory *uris = NULL;
    StreamRefStatics *refs = NULL;
    Uri *uri = NULL;
    StreamRef *art = NULL;
    HSTRING text = hstring(url);
    if (SUCCEEDED(factory(RuntimeClass_Windows_Foundation_Uri, &IID_UriFactory, (void **)&uris)) &&
        SUCCEEDED(uris->lpVtbl->CreateUri(uris, text, &uri)) &&
        SUCCEEDED(factory(RuntimeClass_Windows_Storage_Streams_RandomAccessStreamReference, &IID_StreamRefStatics,
                          (void **)&refs))) {
        if (FAILED(refs->lpVtbl->CreateFromUri(refs, uri, &art))) art = NULL;
    }
    WindowsDeleteString(text);
    if (refs) refs->lpVtbl->Release(refs);
    if (uri) uri->lpVtbl->Release(uri);
    if (uris) uris->lpVtbl->Release(uris);
    return art;
}

static void apply_metadata(Controls *c) {
    if (!c->updater) return;
    Updater *u = c->updater;
    u->lpVtbl->ClearAll(u);
    if (c->meta.present) {
        u->lpVtbl->put_Type(u, MediaPlaybackType_Music);
        Music *music = NULL;
        if (SUCCEEDED(u->lpVtbl->get_MusicProperties(u, &music)) && music) {
            HSTRING title = hstring(c->meta.title);
            HSTRING artist = hstring(c->meta.artist);
            music->lpVtbl->put_Title(music, title);
            music->lpVtbl->put_Artist(music, artist);
            WindowsDeleteString(title);
            WindowsDeleteString(artist);
            Music2 *music2 = NULL;
            if (SUCCEEDED(music->lpVtbl->QueryInterface(music, &IID_Music2, (void **)&music2))) {
                HSTRING album = hstring(c->meta.album);
                music2->lpVtbl->put_AlbumTitle(music2, album);
                WindowsDeleteString(album);
                music2->lpVtbl->Release(music2);
            }
            music->lpVtbl->Release(music);
        }
        StreamRef *art = open_art(c->meta.art);
        if (art) {
            u->lpVtbl->put_Thumbnail(u, art);
            art->lpVtbl->Release(art);
        }
    }
    u->lpVtbl->Update(u);
}

static TimeSpan time_span(double seconds) {
    TimeSpan span = {0};
    if (seconds > 0.0 && seconds < 1e9) span.Duration = (INT64)(seconds * TICKS_PER_SECOND);
    return span;
}

static void apply_timeline(Controls *c) {
    if (!c->smtc2 || !c->meta.present || c->meta.duration_us < 0) return;
    HSTRING name = hstring(RuntimeClass_Windows_Media_SystemMediaTransportControlsTimelineProperties);
    IInspectable *made = NULL;
    HRESULT hr = RoActivateInstance(name, &made);
    WindowsDeleteString(name);
    if (FAILED(hr)) return;
    Timeline *t = NULL;
    hr = IInspectable_QueryInterface(made, &IID_Timeline, (void **)&t);
    IInspectable_Release(made);
    if (FAILED(hr)) return;
    double duration = (double)c->meta.duration_us / 1e6;
    double position = c->position < duration ? c->position : duration;
    t->lpVtbl->put_StartTime(t, time_span(0.0));
    t->lpVtbl->put_MinSeekTime(t, time_span(0.0));
    t->lpVtbl->put_EndTime(t, time_span(duration));
    t->lpVtbl->put_MaxSeekTime(t, time_span(duration));
    t->lpVtbl->put_Position(t, time_span(position));
    c->smtc2->lpVtbl->UpdateTimelineProperties(c->smtc2, t);
    t->lpVtbl->Release(t);
}

static __x_ABI_CWindows_CMedia_CMediaPlaybackAutoRepeatMode repeat_mode(int32_t loop) {
    if (loop == LOOP_TRACK) return MediaPlaybackAutoRepeatMode_Track;
    if (loop == LOOP_PLAYLIST) return MediaPlaybackAutoRepeatMode_List;
    return MediaPlaybackAutoRepeatMode_None;
}

static void unbind(Controls *c) {
    if (c->smtc2) {
        c->smtc2->lpVtbl->remove_PlaybackPositionChangeRequested(c->smtc2, c->on_position);
        c->smtc2->lpVtbl->remove_ShuffleEnabledChangeRequested(c->smtc2, c->on_shuffle);
        c->smtc2->lpVtbl->remove_AutoRepeatModeChangeRequested(c->smtc2, c->on_repeat);
        c->smtc2->lpVtbl->Release(c->smtc2);
    }
    if (c->updater) {
        c->updater->lpVtbl->ClearAll(c->updater);
        c->updater->lpVtbl->Update(c->updater);
        c->updater->lpVtbl->Release(c->updater);
    }
    if (c->smtc) {
        c->smtc->lpVtbl->remove_ButtonPressed(c->smtc, c->on_button);
        c->smtc->lpVtbl->put_IsEnabled(c->smtc, 0);
        c->smtc->lpVtbl->Release(c->smtc);
    }
    c->smtc = NULL;
    c->smtc2 = NULL;
    c->updater = NULL;
    c->hwnd = NULL;
}

static HRESULT listen(Controls *c) {
    Handler *button = handler_new(ON_BUTTON, &IID_ButtonHandler, c->queue);
    if (!button) return E_OUTOFMEMORY;
    HRESULT hr = c->smtc->lpVtbl->add_ButtonPressed(c->smtc, (ButtonHandler *)button, &c->on_button);
    handler_release(button);
    if (FAILED(hr) || !c->smtc2) return hr;

    Handler *position = handler_new(ON_POSITION, &IID_PositionHandler, c->queue);
    Handler *shuffle = handler_new(ON_SHUFFLE, &IID_ShuffleHandler, c->queue);
    Handler *repeat = handler_new(ON_REPEAT, &IID_RepeatHandler, c->queue);
    if (position) {
        c->smtc2->lpVtbl->add_PlaybackPositionChangeRequested(c->smtc2, (PositionHandler *)position, &c->on_position);
        handler_release(position);
    }
    if (shuffle) {
        c->smtc2->lpVtbl->add_ShuffleEnabledChangeRequested(c->smtc2, (ShuffleHandler *)shuffle, &c->on_shuffle);
        handler_release(shuffle);
    }
    if (repeat) {
        c->smtc2->lpVtbl->add_AutoRepeatModeChangeRequested(c->smtc2, (RepeatHandler *)repeat, &c->on_repeat);
        handler_release(repeat);
    }
    return S_OK;
}

static HRESULT bind_to(Controls *c, HWND hwnd) {
    ISystemMediaTransportControlsInterop *interop = NULL;
    HRESULT hr = factory(RuntimeClass_Windows_Media_SystemMediaTransportControls, &IID_SmtcInterop, (void **)&interop);
    if (FAILED(hr)) return hr;
    hr = interop->lpVtbl->GetForWindow(interop, hwnd, &IID_Smtc, (void **)&c->smtc);
    interop->lpVtbl->Release(interop);
    if (FAILED(hr)) {
        c->smtc = NULL;
        return hr;
    }
    if (FAILED(c->smtc->lpVtbl->QueryInterface(c->smtc, &IID_Smtc2, (void **)&c->smtc2))) c->smtc2 = NULL;
    if (FAILED(c->smtc->lpVtbl->get_DisplayUpdater(c->smtc, &c->updater))) c->updater = NULL;
    hr = listen(c);
    if (FAILED(hr)) return hr;
    c->smtc->lpVtbl->put_IsPlayEnabled(c->smtc, 1);
    c->smtc->lpVtbl->put_IsPauseEnabled(c->smtc, 1);
    c->smtc->lpVtbl->put_IsStopEnabled(c->smtc, 1);
    c->smtc->lpVtbl->put_IsNextEnabled(c->smtc, c->can_next);
    c->smtc->lpVtbl->put_IsPreviousEnabled(c->smtc, c->can_prev);
    if (c->smtc2) {
        c->smtc2->lpVtbl->put_ShuffleEnabled(c->smtc2, c->shuffle);
        c->smtc2->lpVtbl->put_AutoRepeatMode(c->smtc2, repeat_mode(c->loop));
    }
    c->smtc->lpVtbl->put_IsEnabled(c->smtc, 1);
    c->smtc->lpVtbl->put_PlaybackStatus(c->smtc, c->status);
    apply_metadata(c);
    apply_timeline(c);
    c->hwnd = hwnd;
    return S_OK;
}

// GetForWindow needs the app's window, which opens after the controls, so binding is retried from
// poll until the window is up, and again if the window is replaced.
static void ensure_bound(Controls *c) {
    if (c->smtc) {
        if (IsWindow(c->hwnd)) return;
        unbind(c);
        c->rebinds++;
    }
    ULONGLONG now = GetTickCount64();
    if (now < c->retry_at) return;
    HWND hwnd = app_window();
    if (!hwnd) return;
    if (!c->ro_ready) c->ro_ready = SUCCEEDED(RoInitialize(RO_INIT_SINGLETHREADED));
    if (FAILED(bind_to(c, hwnd))) {
        unbind(c);
        c->retry_at = now + REBIND_DELAY_MS;
    }
}

static Controls *controls(uint64_t h) { return (Controls *)(uintptr_t)h; }

uint64_t ytm_media_open(const uint8_t *address, size_t address_len) {
    (void)address;
    (void)address_len;
    Controls *c = calloc(1, sizeof *c);
    if (!c) return 0;
    c->queue = queue_new();
    if (!c->queue) {
        free(c);
        return 0;
    }
    c->status = MediaPlaybackStatus_Stopped;
    c->meta.duration_us = -1;
    ensure_bound(c);
    return (uint64_t)(uintptr_t)c;
}

void ytm_media_close(uint64_t h) {
    Controls *c = controls(h);
    if (!c) return;
    unbind(c);
    if (c->ro_ready) RoUninitialize();
    meta_free(&c->meta);
    queue_release(c->queue);
    free(c);
}

int32_t ytm_media_fd(uint64_t h) {
    (void)h;
    return -1;
}

int32_t ytm_media_poll(uint64_t h) {
    Controls *c = controls(h);
    if (!c) return CMD_NONE;
    ensure_bound(c);
    Command cmd;
    if (!queue_pop(c->queue, &cmd)) return CMD_NONE;
    c->arg = cmd.arg;
    return cmd.code;
}

int64_t ytm_media_arg(uint64_t h) {
    Controls *c = controls(h);
    return c ? c->arg : 0;
}

double ytm_media_arg_double(uint64_t h) {
    (void)h;
    return 0.0;
}

int32_t ytm_media_arg_str(uint64_t h, uint8_t *buf, size_t cap) {
    (void)h;
    (void)buf;
    (void)cap;
    return 0;
}

int32_t ytm_media_is_connected(uint64_t h) {
    Controls *c = controls(h);
    return c && c->smtc ? 1 : 0;
}

uint64_t ytm_media_reconnects(uint64_t h) {
    Controls *c = controls(h);
    return c ? c->rebinds : 0;
}

void ytm_media_set_metadata(uint64_t h, const uint8_t *id, size_t id_len, const uint8_t *title, size_t title_len,
                            const uint8_t *artists, size_t artists_len, const uint8_t *album, size_t album_len,
                            int32_t has_album, int64_t duration_us, const uint8_t *art, size_t art_len,
                            int32_t has_art) {
    (void)id;
    Controls *c = controls(h);
    if (!c) return;
    meta_free(&c->meta);
    c->meta.present = id_len > 0;
    c->meta.title = widen(title, title_len);
    c->meta.artist = widen(artists, artists_len);
    c->meta.album = widen(album, has_album ? album_len : 0);
    c->meta.art = widen(art, has_art ? art_len : 0);
    c->meta.duration_us = duration_us;
    c->position = 0.0;
    apply_metadata(c);
    apply_timeline(c);
}

static void set_status(Controls *c, __x_ABI_CWindows_CMedia_CMediaPlaybackStatus status) {
    if (c->status == status) return;
    c->status = status;
    if (c->smtc) c->smtc->lpVtbl->put_PlaybackStatus(c->smtc, status);
}

void ytm_media_set_playback(uint64_t h, int32_t playing, double position_secs) {
    Controls *c = controls(h);
    if (!c) return;
    c->position = isfinite(position_secs) && position_secs > 0.0 ? position_secs : 0.0;
    set_status(c, playing ? MediaPlaybackStatus_Playing : MediaPlaybackStatus_Paused);
    apply_timeline(c);
}

void ytm_media_set_stopped(uint64_t h) {
    Controls *c = controls(h);
    if (c) set_status(c, MediaPlaybackStatus_Stopped);
}

// SMTC has no volume; Windows shows its own per-app volume.
void ytm_media_set_volume(uint64_t h, double volume) {
    (void)h;
    (void)volume;
}

void ytm_media_set_shuffle(uint64_t h, int32_t shuffle) {
    Controls *c = controls(h);
    if (!c || c->shuffle == (shuffle != 0)) return;
    c->shuffle = shuffle != 0;
    if (c->smtc2) c->smtc2->lpVtbl->put_ShuffleEnabled(c->smtc2, c->shuffle);
}

void ytm_media_set_loop_status(uint64_t h, int32_t status) {
    Controls *c = controls(h);
    if (!c || c->loop == status) return;
    c->loop = status;
    if (c->smtc2) c->smtc2->lpVtbl->put_AutoRepeatMode(c->smtc2, repeat_mode(status));
}

void ytm_media_set_queue(uint64_t h, int32_t can_next, int32_t can_prev) {
    Controls *c = controls(h);
    if (!c) return;
    if (c->can_next != (can_next != 0)) {
        c->can_next = can_next != 0;
        if (c->smtc) c->smtc->lpVtbl->put_IsNextEnabled(c->smtc, c->can_next);
    }
    if (c->can_prev != (can_prev != 0)) {
        c->can_prev = can_prev != 0;
        if (c->smtc) c->smtc->lpVtbl->put_IsPreviousEnabled(c->smtc, c->can_prev);
    }
}