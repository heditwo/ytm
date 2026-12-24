#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef COBJMACROS
#define COBJMACROS
#endif
#include <windows.h>
#include <objbase.h>
#include <propkey.h>
#include <propsys.h>
#include <shlobj.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <winhttp.h>

static wchar_t *widen(const uint8_t *text, size_t len) {
    if (len > INT_MAX - 1 || (len && (!text || memchr(text, 0, len)))) return NULL;
    int need = len ? MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)text, (int)len, NULL, 0) : 0;
    if (len && need <= 0) return NULL;
    wchar_t *out = calloc((size_t)need + 1, sizeof(wchar_t));
    if (out && need) MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)text, (int)len, out, need);
    return out;
}

static HRESULT set_app_id(IShellLinkW *link, wchar_t *app_id) {
    IPropertyStore *store = NULL;
    HRESULT hr = IShellLinkW_QueryInterface(link, &IID_IPropertyStore, (void **)&store);
    if (FAILED(hr)) return hr;
    // SetValue copies the string, so the PROPVARIANT only borrows it.
    PROPVARIANT value = {0};
    value.vt = VT_LPWSTR;
    value.pwszVal = app_id;
    hr = IPropertyStore_SetValue(store, &PKEY_AppUserModel_ID, &value);
    if (SUCCEEDED(hr)) hr = IPropertyStore_Commit(store);
    IPropertyStore_Release(store);
    return hr;
}

static HRESULT save_shortcut(const wchar_t *path, const wchar_t *target, const wchar_t *dir, const wchar_t *description,
                             wchar_t *app_id) {
    IShellLinkW *link = NULL;
    HRESULT hr = CoCreateInstance(&CLSID_ShellLink, NULL, CLSCTX_INPROC_SERVER, &IID_IShellLinkW, (void **)&link);
    if (FAILED(hr)) return hr;
    IPersistFile *file = NULL;
    hr = IShellLinkW_SetPath(link, target);
    if (SUCCEEDED(hr)) hr = IShellLinkW_SetWorkingDirectory(link, dir);
    if (SUCCEEDED(hr)) hr = IShellLinkW_SetDescription(link, description);
    if (SUCCEEDED(hr)) hr = IShellLinkW_SetIconLocation(link, target, 0);
    if (SUCCEEDED(hr)) hr = set_app_id(link, app_id);
    if (SUCCEEDED(hr)) hr = IShellLinkW_QueryInterface(link, &IID_IPersistFile, (void **)&file);
    if (SUCCEEDED(hr)) {
        hr = IPersistFile_Save(file, path, TRUE);
        IPersistFile_Release(file);
    }
    IShellLinkW_Release(link);
    return hr;
}

// Returns 0, or the failing HRESULT.
int32_t ytm_win_create_shortcut(const uint8_t *path, size_t path_len, const uint8_t *target, size_t target_len,
                                const uint8_t *dir, size_t dir_len, const uint8_t *description,
                                size_t description_len, const uint8_t *app_id, size_t app_id_len) {
    wchar_t *wpath = widen(path, path_len);
    wchar_t *wtarget = widen(target, target_len);
    wchar_t *wdir = widen(dir, dir_len);
    wchar_t *wdescription = widen(description, description_len);
    wchar_t *wapp_id = widen(app_id, app_id_len);
    HRESULT hr = E_INVALIDARG;
    if (wpath && wtarget && wdir && wdescription && wapp_id) {
        HRESULT com = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        hr = save_shortcut(wpath, wtarget, wdir, wdescription, wapp_id);
        if (SUCCEEDED(com)) CoUninitialize();
    }
    free(wpath);
    free(wtarget);
    free(wdir);
    free(wdescription);
    free(wapp_id);
    return FAILED(hr) ? (int32_t)hr : 0;
}

// Sets a string value under HKEY_CURRENT_USER. Returns 0, or the Win32 error.
int32_t ytm_win_reg_set(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len,
                        const uint8_t *value, size_t value_len) {
    wchar_t *wkey = widen(key, key_len);
    wchar_t *wname = widen(name, name_len);
    wchar_t *wvalue = widen(value, value_len);
    LSTATUS status = ERROR_INVALID_PARAMETER;
    if (wkey && wname && wvalue)
        status = RegSetKeyValueW(HKEY_CURRENT_USER, wkey, wname, REG_SZ, wvalue,
                                 (DWORD)((wcslen(wvalue) + 1) * sizeof(wchar_t)));
    free(wkey);
    free(wname);
    free(wvalue);
    return (int32_t)status;
}

// Removes a key under HKEY_CURRENT_USER. Returns 0 when it is gone, or the Win32 error.
int32_t ytm_win_reg_delete(const uint8_t *key, size_t key_len) {
    if (key_len == 0) return ERROR_INVALID_PARAMETER;
    wchar_t *wkey = widen(key, key_len);
    if (!wkey) return ERROR_INVALID_PARAMETER;
    LSTATUS status = RegDeleteTreeW(HKEY_CURRENT_USER, wkey);
    free(wkey);
    return status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND ? 0 : (int32_t)status;
}

// Discord clears the presence when its pipe closes, so the connection outlives each update.
static SRWLOCK pipe_lock = SRWLOCK_INIT;
static HANDLE pipe_handle = INVALID_HANDLE_VALUE;

// One read is always open, as a server without a pipe buffer waits for it before its write ends.
static OVERLAPPED read_ov;
static uint8_t read_buf[4096];
static BOOL read_open;

static void pipe_close_locked(void) {
    if (pipe_handle != INVALID_HANDLE_VALUE) {
        if (read_open) {
            DWORD done = 0;
            CancelIoEx(pipe_handle, &read_ov);
            GetOverlappedResult(pipe_handle, &read_ov, &done, TRUE);
        }
        CloseHandle(pipe_handle);
    }
    if (read_ov.hEvent) CloseHandle(read_ov.hEvent);
    read_ov = (OVERLAPPED){0};
    read_open = FALSE;
    pipe_handle = INVALID_HANDLE_VALUE;
}

int32_t ytm_win_pipe_connect(const uint8_t *path, size_t path_len) {
    wchar_t *wpath = widen(path, path_len);
    if (!wpath) return 0;
    // SECURITY_IDENTIFICATION stops a fake server from acting as this user.
    HANDLE h = CreateFileW(wpath, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING,
                           FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, NULL);
    free(wpath);
    if (h == INVALID_HANDLE_VALUE) return 0;
    AcquireSRWLockExclusive(&pipe_lock);
    pipe_close_locked();
    pipe_handle = h;
    ReleaseSRWLockExclusive(&pipe_lock);
    return 1;
}

void ytm_win_pipe_disconnect(void) {
    AcquireSRWLockExclusive(&pipe_lock);
    pipe_close_locked();
    ReleaseSRWLockExclusive(&pipe_lock);
}

// Writes some of the bytes. Returns the byte count, or -1 on failure or timeout.
int32_t ytm_win_pipe_write(const uint8_t *bytes, size_t len, uint32_t timeout_ms) {
    if (!bytes || len == 0) return 0;
    DWORD want = len > INT32_MAX ? INT32_MAX : (DWORD)len;
    int32_t result = -1;
    AcquireSRWLockExclusive(&pipe_lock);
    OVERLAPPED ov = {0};
    ov.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (pipe_handle != INVALID_HANDLE_VALUE && ov.hEvent) {
        if (WriteFile(pipe_handle, bytes, want, NULL, &ov) || GetLastError() == ERROR_IO_PENDING) {
            if (WaitForSingleObject(ov.hEvent, timeout_ms) != WAIT_OBJECT_0) CancelIoEx(pipe_handle, &ov);
            // Waits also after a cancel, because the kernel owns bytes and ov until the I/O ends.
            DWORD done = 0;
            if (GetOverlappedResult(pipe_handle, &ov, &done, TRUE)) result = (int32_t)done;
        }
    }
    if (ov.hEvent) CloseHandle(ov.hEvent);
    ReleaseSRWLockExclusive(&pipe_lock);
    return result;
}

// Copies what has arrived, without waiting. Returns the byte count, or -1 once the pipe is closed.
int32_t ytm_win_pipe_receive(uint8_t *out, size_t cap) {
    if (!out || cap < sizeof read_buf) return -1;
    int32_t result = -1;
    AcquireSRWLockExclusive(&pipe_lock);
    if (pipe_handle != INVALID_HANDLE_VALUE) {
        if (!read_open) {
            if (!read_ov.hEvent) read_ov.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
            read_open = read_ov.hEvent && (ReadFile(pipe_handle, read_buf, sizeof read_buf, NULL, &read_ov) ||
                                           GetLastError() == ERROR_IO_PENDING);
        }
        DWORD done = 0;
        if (read_open && GetOverlappedResult(pipe_handle, &read_ov, &done, FALSE)) {
            memcpy(out, read_buf, done);
            read_open = FALSE;
            result = (int32_t)done;
        } else if (read_open && GetLastError() == ERROR_IO_INCOMPLETE) {
            result = 0;
        } else {
            read_open = FALSE;
        }
    }
    ReleaseSRWLockExclusive(&pipe_lock);
    return result;
}

// HTTPS GET through WinHTTP, which follows redirects, uses the system proxy and, unlike the root
// store that Blood's TLS reads, downloads trusted roots that a new PC does not have yet.
typedef struct {
    size_t len;
    uint8_t bytes[];
} FetchedBody;

static FetchedBody *read_body(HINTERNET request, uint64_t max_bytes, DWORD *error) {
    size_t cap = 1u << 16;
    FetchedBody *body = malloc(sizeof *body + cap);
    if (!body) {
        *error = ERROR_NOT_ENOUGH_MEMORY;
        return NULL;
    }
    body->len = 0;
    for (;;) {
        if (body->len == cap) {
            FetchedBody *grown = realloc(body, sizeof *body + cap * 2);
            if (!grown) {
                *error = ERROR_NOT_ENOUGH_MEMORY;
                break;
            }
            body = grown;
            cap *= 2;
        }
        size_t room = cap - body->len;
        DWORD got = 0;
        if (!WinHttpReadData(request, body->bytes + body->len, room > 1u << 20 ? 1u << 20 : (DWORD)room, &got)) {
            *error = GetLastError();
            break;
        }
        if (got == 0) return body;
        body->len += got;
        if (body->len > max_bytes) {
            *error = ERROR_FILE_TOO_LARGE;
            break;
        }
    }
    free(body);
    return NULL;
}

static void close_internet(HINTERNET h) {
    if (h) WinHttpCloseHandle(h);
}

// Returns the HTTP status, or a negative Win32 error. A body is owned by the caller until
// ytm_win_fetch_free.
int32_t ytm_win_fetch(const uint8_t *url, size_t url_len, const uint8_t *agent, size_t agent_len,
                      const uint8_t *accept, size_t accept_len, uint64_t max_bytes, uint64_t *body_out,
                      uint64_t *len_out) {
    *body_out = 0;
    *len_out = 0;
    wchar_t *wurl = widen(url, url_len);
    wchar_t *wagent = widen(agent, agent_len);
    wchar_t *waccept = widen(accept, accept_len);
    HINTERNET session = NULL, connection = NULL, request = NULL;
    DWORD error = ERROR_INVALID_PARAMETER;
    DWORD status = 0;
    if (!wurl || !wagent || !waccept) goto done;

    wchar_t host[256];
    URL_COMPONENTS parts = {0};
    parts.dwStructSize = sizeof parts;
    parts.lpszHostName = host;
    parts.dwHostNameLength = sizeof(host) / sizeof(host[0]);
    parts.dwUrlPathLength = (DWORD)-1;
    parts.dwExtraInfoLength = (DWORD)-1;
    if (!WinHttpCrackUrl(wurl, 0, 0, &parts)) goto failed;
    session = WinHttpOpen(wagent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session || !WinHttpSetTimeouts(session, 10000, 10000, 30000, 60000)) goto failed;
    connection = WinHttpConnect(session, host, parts.nPort, 0);
    if (!connection) goto failed;
    const wchar_t *types[] = {*waccept ? waccept : L"*/*", NULL};
    request = WinHttpOpenRequest(connection, L"GET", parts.lpszUrlPath, NULL, WINHTTP_NO_REFERER, types,
                                 parts.nScheme == INTERNET_SCHEME_HTTPS ? WINHTTP_FLAG_SECURE : 0);
    if (!request || !WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) ||
        !WinHttpReceiveResponse(request, NULL))
        goto failed;
    DWORD size = sizeof status;
    if (!WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX,
                             &status, &size, WINHTTP_NO_HEADER_INDEX))
        goto failed;
    FetchedBody *body = read_body(request, max_bytes, &error);
    if (!body) {
        status = 0;
        goto done;
    }
    *body_out = (uint64_t)(uintptr_t)body;
    *len_out = body->len;
    goto done;
failed:
    error = GetLastError();
    status = 0;
done:
    close_internet(request);
    close_internet(connection);
    close_internet(session);
    free(wurl);
    free(wagent);
    free(waccept);
    return status ? (int32_t)status : -(int32_t)(error ? error : ERROR_GEN_FAILURE);
}

void ytm_win_fetch_copy(uint64_t handle, uint8_t *out, size_t cap) {
    const FetchedBody *body = (const FetchedBody *)(uintptr_t)handle;
    if (body && out && cap >= body->len) memcpy(out, body->bytes, body->len);
}

void ytm_win_fetch_free(uint64_t handle) { free((void *)(uintptr_t)handle); }