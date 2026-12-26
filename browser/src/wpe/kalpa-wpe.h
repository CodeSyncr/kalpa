/*
 * The C side of Kalpa Browser's WebKit platform (ADR-0021).
 *
 * WebKit's WPE port draws a page into buffers and asks a "platform" to show
 * them. Kalpa Browser is that platform: kalpa-wpe.c defines the GObject
 * classes WebKit talks to (a display, its views and toplevels, a clipboard),
 * and hands every buffer, cursor change and page change to the Rust side
 * through KalpaCallbacks. The Rust side puts the buffers on screen and sends
 * input back through the kalpa_web_* calls.
 *
 * Every page callback carries the tab id given to kalpa_web_new (or made
 * with next_id for a window a page opened). Callbacks may come from inside
 * a kalpa_* call: the Rust side only queues them.
 */
#ifndef KALPA_WPE_H
#define KALPA_WPE_H

#include <stdint.h>

typedef struct _WebKitWebView WebKitWebView;
typedef struct _WPEBuffer WPEBuffer;

/* What is under the pointer for a right-click menu. */
typedef struct {
    int link, image, media, editable, selection;
    const char *link_uri;
    const char *image_uri;
    const char *media_uri;
} KalpaHit;

typedef struct {
    /* A new frame for the tab: show it, then call kalpa_buffer_rendered when
     * it is on screen and kalpa_buffer_released when it may be reused. */
    void (*buffer)(uint64_t id, WPEBuffer *buffer);
    /* WebKit replaced its set of buffers: forget any cached for the tab. */
    void (*buffers_changed)(uint64_t id);
    /* A CSS cursor name ("default", "pointer", "text", ...). */
    void (*cursor)(uint64_t id, const char *name);
    void (*title)(uint64_t id, const char *title);
    void (*uri)(uint64_t id, const char *uri);
    /* 0..1 while loading; loading is 0 or 1. */
    void (*progress)(uint64_t id, double progress, int loading);
    void (*history)(uint64_t id, int can_go_back, int can_go_forward);
    /* A link to open in another tab (Ctrl- or middle-click). */
    void (*open_tab)(uint64_t id, const char *uri, int background);
    /* The page opened a window (target=_blank, window.open): `web` is its
     * view, already tied to the opener; `id` came from next_id. */
    void (*created)(uint64_t opener, uint64_t id, WebKitWebView *web);
    /* The web process for the tab went away. */
    void (*crashed)(uint64_t id);
    /* The page called window.close(). */
    void (*close)(uint64_t id);
    /* The main frame finished loading, or could not load. */
    void (*finished)(uint64_t id);
    void (*failed)(uint64_t id, const char *uri, const char *message);
    /* Find in page: count is 0 when not known. */
    void (*find_result)(uint64_t id, int found, unsigned count);
    /* A message from a kalpa:// page (JSON text). */
    void (*message)(uint64_t id, const char *json);
    /* A kalpa:// address to answer: call kalpa_scheme_finish once. */
    void (*scheme)(uint64_t id, void *request, const char *uri);
    void (*download_started)(uint64_t download, const char *uri, const char *path, uint64_t size);
    void (*download_progress)(uint64_t download, uint64_t received, uint64_t size);
    void (*download_finished)(uint64_t download, int ok, int cancelled);
    /* The site's icon (straight RGBA), asked for with kalpa_web_fetch_icon. */
    void (*icon)(uint64_t id, int width, int height, const uint8_t *rgba);
    /* The page wants full screen (a video) or to leave it: call
     * kalpa_web_fullscreen_done once the window has changed. */
    void (*fullscreen)(uint64_t id, int on);
    /* Right-click on the page. */
    void (*context_menu)(uint64_t id, const KalpaHit *hit);
    /* A page copied text: put it on the system clipboard. */
    void (*copied)(const char *text);
    /* A page asks the user something (KALPA_ASK_*): answer once with
     * kalpa_ask_answer, or for KALPA_ASK_FILES with kalpa_ask_files.
     * `origin` is the site asking; `text` the message, the permission
     * wanted or the sign-in realm; `value` a prompt's default text, the
     * user name WebKit proposes, or "1" if several files may be chosen. */
    void (*ask)(uint64_t id, uint64_t ask, int kind, const char *origin, const char *text, const char *value);
    /* WebKit dropped a question (the page went away): don't answer it. */
    void (*ask_gone)(uint64_t ask);
    /* A new tab or download id (the Rust side's counter). */
    uint64_t (*next_id)(void);
    /* A passkey request (ADR-0028): JSON from the bridge script, in a page's
     * top frame. WebKit doesn't say which view sent it, so `views` and `uris`
     * are the views that share its content manager (a page and the windows
     * it opened) and their addresses: the Rust side takes the one whose
     * origin the bridge reports. Answer once with kalpa_passkey_reply. */
    void (*passkey)(uint64_t req, const char *json, const uint64_t *views, const char *const *uris, unsigned n);
} KalpaCallbacks;

enum {
    KALPA_ASK_ALERT = 0,
    KALPA_ASK_CONFIRM = 1,
    KALPA_ASK_PROMPT = 2,
    /* beforeunload: leave the page and lose what was typed? */
    KALPA_ASK_LEAVE = 3,
    KALPA_ASK_PERMISSION = 4,
    KALPA_ASK_SIGN_IN = 5,
    /* A sign-in again: the name or password was wrong. */
    KALPA_ASK_SIGN_IN_AGAIN = 6,
    KALPA_ASK_FILES = 7,
};

/* ok: OK, Allow, Leave or Sign In (0 cancels). text: a prompt's answer or
 * the user name; password: the password. */
void kalpa_ask_answer(uint64_t ask, int ok, const char *text, const char *password);
/* The files chosen for an upload; none cancels. */
void kalpa_ask_files(uint64_t ask, const char *const *paths, unsigned n);

/* Set up WebKit with Kalpa's platform. Returns 0 on success; on failure, a
 * message is in *error (static storage). */
int kalpa_wpe_init(const KalpaCallbacks *callbacks, const char *data_dir, const char *cache_dir, const char *downloads_dir,
    const char **error);

/* A page view; a private one keeps nothing (its own ephemeral session). */
WebKitWebView *kalpa_web_new(uint64_t id, int is_private);
void kalpa_web_destroy(WebKitWebView *web);
void kalpa_web_load(WebKitWebView *web, const char *uri);
void kalpa_web_load_html(WebKitWebView *web, const char *html, const char *base_uri);
void kalpa_web_back(WebKitWebView *web);
void kalpa_web_forward(WebKitWebView *web);
void kalpa_web_reload(WebKitWebView *web, int bypass_cache);
void kalpa_web_stop(WebKitWebView *web);
/* Zoom of the page content (1.0 = 100%). */
void kalpa_web_set_zoom(WebKitWebView *web, double zoom);
double kalpa_web_get_zoom(WebKitWebView *web);
/* Find `text` (again: the next or, backwards, the previous match). */
void kalpa_web_find(WebKitWebView *web, const char *text, int backwards);
void kalpa_web_find_clear(WebKitWebView *web);
void kalpa_web_eval(WebKitWebView *web, const char *script);
/* "Copy", "Cut", "Paste", "SelectAll", "Undo", "Redo". */
void kalpa_web_editing(WebKitWebView *web, const char *command);
void kalpa_web_fetch_icon(WebKitWebView *web);
void kalpa_web_fullscreen_done(WebKitWebView *web, int on);

/* The tab's area in logical pixels and the output scale (1.5 at 150%). */
void kalpa_web_resize(WebKitWebView *web, int width, int height, double scale);
void kalpa_web_set_visible(WebKitWebView *web, int visible);

/* A monitor, new or changed: place and size in logical pixels, size in
 * millimetres, refresh rate in mHz (-1 if not known). `output` is never 0. */
void kalpa_screen_set(uint32_t output, int x, int y, int width, int height, int width_mm, int height_mm, double scale, int refresh);
void kalpa_screen_removed(uint32_t output);
/* Which of these the machine has now. */
void kalpa_input_devices(int mouse, int keyboard);
/* The monitor the page's window is on. */
void kalpa_web_set_output(WebKitWebView *web, uint32_t output);

/* Keyboard focus (and the window being the active one). */
void kalpa_web_focus(WebKitWebView *web, int focused);

enum {
    KALPA_POINTER_MOVE = 0,
    KALPA_POINTER_DOWN = 1,
    KALPA_POINTER_UP = 2,
    KALPA_POINTER_ENTER = 3,
    KALPA_POINTER_LEAVE = 4,
};

/* Modifiers: the WPE_MODIFIER_* bits (control 1, shift 2, alt 4, meta 8,
 * caps lock 16; pointer buttons 1..5 at bits 8..12). Coordinates are
 * logical pixels in the tab's area; buttons are 1 primary, 2 middle,
 * 3 secondary. */
void kalpa_web_pointer(WebKitWebView *web, int kind, uint32_t time, double x, double y, unsigned button, unsigned modifiers);
void kalpa_web_scroll(WebKitWebView *web, uint32_t time, double dx, double dy, int precise, int stop, double x, double y, unsigned modifiers);
/* keycode: the xkb keycode (evdev + 8); keyval: the keysym. */
void kalpa_web_key(WebKitWebView *web, int pressed, uint32_t time, unsigned keycode, unsigned keyval, unsigned modifiers);
/* The compositor's keymap (wl_keyboard.keymap, xkb v1 format), and its
 * modifier state (wl_keyboard.modifiers). */
void kalpa_keymap_update(int fd, unsigned size);
void kalpa_keymap_update_mask(uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group);

/* Passkeys (ADR-0028): the page's script, in the page's world, and the
 * bridge, in `world` with message handler `handler`; both in top frames.
 * Call before kalpa_wpe_init. */
void kalpa_set_passkey_scripts(const char *page, const char *bridge, const char *world, const char *handler);
/* The page's answer to passkey request `req` (JSON). */
void kalpa_passkey_reply(uint64_t req, const char *json);

/* Answer a kalpa:// request (from the scheme callback). */
void kalpa_scheme_finish(void *request, const char *data, uint64_t length, const char *content_type);
/* What pages block: trackers and ads (WebKit content-blocker JSON, from
 * blocklist.rs), named by `version`; compiled once and kept by WebKit. A new
 * version replaces the old once it's ready; not enabled, nothing. */
void kalpa_set_content_filter(const char *json, const char *version, int enabled);
/* New rules were asked for and aren't in place yet. */
int kalpa_content_filter_pending(void);
void kalpa_clear_data(int cookies, int cache);
void kalpa_clear_site_data(const char *domain, WebKitWebView *reload);
void kalpa_download_cancel(uint64_t download);
/* Text from the system clipboard, for pages to paste. */
void kalpa_clipboard_set_text(const char *text);

void kalpa_buffer_rendered(WebKitWebView *web, WPEBuffer *buffer);
void kalpa_buffer_released(WebKitWebView *web, WPEBuffer *buffer);

enum {
    KALPA_BUFFER_SHM = 1,
    KALPA_BUFFER_DMABUF = 2,
};

typedef struct {
    int kind;
    int width, height;
    /* SHM: ARGB8888 (premultiplied, the wl_shm format), rows `stride` bytes apart. */
    const uint8_t *data;
    uint64_t size;
    uint32_t stride;
    /* DMA-BUF */
    uint32_t format;
    uint32_t n_planes;
    int fds[4];
    uint32_t offsets[4];
    uint32_t strides[4];
    uint64_t modifier;
} KalpaBufferInfo;

/* 0 on success. The pointers stay valid until the buffer is released. */
int kalpa_buffer_info(WPEBuffer *buffer, KalpaBufferInfo *info);

/* The main loop is GLib's, which WebKit needs; the Rust side hooks its
 * Wayland connection and timers into it with these. Each returns a source
 * id for kalpa_loop_cancel. Idle and timeout callbacks run once; an fd
 * callback runs every time the fd is readable (or closed) until cancelled. */
typedef void (*KalpaLoopFn)(void *data);
unsigned kalpa_loop_watch_fd(int fd, KalpaLoopFn fn, void *data);
unsigned kalpa_loop_idle(KalpaLoopFn fn, void *data);
unsigned kalpa_loop_timeout(unsigned ms, KalpaLoopFn fn, void *data);
void kalpa_loop_cancel(unsigned id);
void kalpa_loop_run(void);
void kalpa_loop_quit(void);

#endif
