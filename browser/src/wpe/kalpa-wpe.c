/*
 * Kalpa Browser's WebKit platform: the GObject classes WebKit's WPE port
 * draws through (ADR-0021). See kalpa-wpe.h.
 *
 *   KalpaDisplay   the connection to "the screen": our keymap, the GPU (if it
 *                  has a render node) for hardware-rendered pages, and the
 *                  views and toplevels below.
 *   KalpaView      one per tab. WebKit hands it each frame (render_buffer)
 *                  and its cursor; the Rust side shows them.
 *   KalpaToplevel  the window a view sits in: size, scale and focus come
 *                  from the Rust side; a page's full screen goes to it.
 *   KalpaClipboard WebKit's clipboard, kept in step with the system's by
 *                  the Rust side (which owns the Wayland one).
 *
 * Written in C because these are GObject subclasses of WebKit's C classes;
 * everything else in the browser is Rust.
 */
#include "kalpa-wpe.h"

#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <fcntl.h>
#include <gbm.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <wpe/webkit.h>
#include <wpe/wpe-platform.h>
#include <xkbcommon/xkbcommon.h>
#include <glib-unix.h>
#include <libsoup/soup.h>

static KalpaCallbacks callbacks;
static WPEDisplay *display;
static WPEKeymap *keymap;
static WPEClipboard *clipboard;
static WebKitNetworkSession *session;
static WebKitNetworkSession *private_session;
static WebKitSettings *settings;
static char *data_path;
static char *downloads_dir;
/* Every page view, for settings that reach all of them (not owned). */
static GPtrArray *views;
/* Download id -> WebKitDownload (owned). */
static GHashTable *downloads;
/* Ask id -> Ask: a question a page is waiting on (owned). */
static GHashTable *asks;
static uint64_t next_ask = 1;
/* Passkeys (ADR-0028): the scripts, and the requests waiting for an
 * answer (Passkey by id). */
static char *passkey_page, *passkey_bridge, *passkey_world, *passkey_handler;
static GHashTable *passkeys;
static WebKitUserContentFilterStore *filter_store;
static WebKitUserContentFilter *filter;
static gboolean filter_enabled;
/* The rule list wanted: `filter`'s, or the one being loaded or compiled. */
static char *filter_id;

#define ID_KEY "kalpa-tab-id"
#define FIND_KEY "kalpa-find-text"
#define ICON_KEY "kalpa-wants-icon"
#define FAILED_KEY "kalpa-load-failed"
#define WEB_KEY "kalpa-web"
#define DOWNLOAD_KEY "kalpa-download-id"

static uint64_t view_id(WPEView *view)
{
    return (uint64_t)(uintptr_t)g_object_get_data(G_OBJECT(view), ID_KEY);
}

/* ------------------------------------------------------------------- screens */

/* The monitors, as the compositor describes them. Without them WebKit takes
 * the page's own size for the screen's, which sites notice: they lay out
 * pop-ups and pick video sizes by it, and some take it for a robot. */

#define KALPA_TYPE_SCREEN (kalpa_screen_get_type())
G_DECLARE_FINAL_TYPE(KalpaScreen, kalpa_screen, KALPA, SCREEN, WPEScreen)

struct _KalpaScreen {
    WPEScreen parent;
    uint32_t output;
};

G_DEFINE_FINAL_TYPE(KalpaScreen, kalpa_screen, WPE_TYPE_SCREEN)

static void kalpa_screen_init(KalpaScreen *self) { (void)self; }
static void kalpa_screen_class_init(KalpaScreenClass *klass) { (void)klass; }

static GPtrArray *screens; /* KalpaScreen, the first being the main one */

static int screen_index(uint32_t output)
{
    for (guint i = 0; screens && i < screens->len; i++)
        if (KALPA_SCREEN(g_ptr_array_index(screens, i))->output == output)
            return (int)i;
    return -1;
}

/* ------------------------------------------------------------------ toplevel */

#define KALPA_TYPE_TOPLEVEL (kalpa_toplevel_get_type())
G_DECLARE_FINAL_TYPE(KalpaToplevel, kalpa_toplevel, KALPA, TOPLEVEL, WPEToplevel)

struct _KalpaToplevel {
    WPEToplevel parent;
    uint32_t output; /* the monitor the window is on; 0 if not known */
};

G_DEFINE_FINAL_TYPE(KalpaToplevel, kalpa_toplevel, WPE_TYPE_TOPLEVEL)

static gboolean kalpa_toplevel_resize(WPEToplevel *toplevel, int width, int height)
{
    /* The window's size is the browser's to choose, not the page's. */
    (void)toplevel;
    (void)width;
    (void)height;
    return FALSE;
}

/* A page asked for full screen (a video) or to leave it: the Rust side
 * changes the window, then calls kalpa_web_fullscreen_done. */
static gboolean kalpa_toplevel_set_fullscreen(WPEToplevel *toplevel, gboolean fullscreen)
{
    uint64_t id = (uint64_t)(uintptr_t)g_object_get_data(G_OBJECT(toplevel), ID_KEY);
    if (!id || !callbacks.fullscreen)
        return FALSE;
    callbacks.fullscreen(id, fullscreen);
    return TRUE;
}

static WPEScreen *kalpa_toplevel_get_screen(WPEToplevel *toplevel)
{
    if (!screens || !screens->len)
        return NULL;
    int i = screen_index(KALPA_TOPLEVEL(toplevel)->output);
    return g_ptr_array_index(screens, i < 0 ? 0 : i);
}

static void kalpa_toplevel_init(KalpaToplevel *self) { (void)self; }

static void kalpa_toplevel_class_init(KalpaToplevelClass *klass)
{
    WPE_TOPLEVEL_CLASS(klass)->get_screen = kalpa_toplevel_get_screen;
    WPE_TOPLEVEL_CLASS(klass)->resize = kalpa_toplevel_resize;
    WPE_TOPLEVEL_CLASS(klass)->set_fullscreen = kalpa_toplevel_set_fullscreen;
}

/* ------------------------------------------------------------------ clipboard */

#define KALPA_TYPE_CLIPBOARD (kalpa_clipboard_get_type())
G_DECLARE_FINAL_TYPE(KalpaClipboard, kalpa_clipboard, KALPA, CLIPBOARD, WPEClipboard)

struct _KalpaClipboard {
    WPEClipboard parent;
};

G_DEFINE_FINAL_TYPE(KalpaClipboard, kalpa_clipboard, WPE_TYPE_CLIPBOARD)

/* Set while text from the system clipboard is put in, so it isn't sent
 * back out as a page's copy. */
static gboolean clipboard_from_outside;

static void kalpa_clipboard_changed(WPEClipboard *c, GPtrArray *formats, gboolean is_local, WPEClipboardContent *content)
{
    WPEClipboardClass *parent = WPE_CLIPBOARD_CLASS(kalpa_clipboard_parent_class);
    if (parent->changed)
        parent->changed(c, formats, is_local, content);
    if (!is_local || clipboard_from_outside || !content || !callbacks.copied)
        return;
    const char *text = wpe_clipboard_content_get_text(content);
    if (text)
        callbacks.copied(text);
}

static void kalpa_clipboard_init(KalpaClipboard *self) { (void)self; }

static void kalpa_clipboard_class_init(KalpaClipboardClass *klass)
{
    WPE_CLIPBOARD_CLASS(klass)->changed = kalpa_clipboard_changed;
}

/* ------------------------------------------------------------------ view */

#define KALPA_TYPE_VIEW (kalpa_view_get_type())
G_DECLARE_FINAL_TYPE(KalpaView, kalpa_view, KALPA, VIEW, WPEView)

struct _KalpaView {
    WPEView parent;
};

G_DEFINE_FINAL_TYPE(KalpaView, kalpa_view, WPE_TYPE_VIEW)

static gboolean kalpa_view_render_buffer(WPEView *view, WPEBuffer *buffer, const WPERectangle *damage, guint n_damage, GError **error)
{
    (void)damage;
    (void)n_damage;
    (void)error;
    if (callbacks.buffer)
        callbacks.buffer(view_id(view), buffer);
    return TRUE;
}

static void kalpa_view_buffers_changed(WPEView *view, WPEBuffer **buffers, guint n_buffers)
{
    (void)buffers;
    (void)n_buffers;
    if (callbacks.buffers_changed)
        callbacks.buffers_changed(view_id(view));
}

static void kalpa_view_set_cursor_from_name(WPEView *view, const char *name)
{
    if (callbacks.cursor)
        callbacks.cursor(view_id(view), name);
}

static void kalpa_view_init(KalpaView *self) { (void)self; }

static void kalpa_view_class_init(KalpaViewClass *klass)
{
    WPEViewClass *view_class = WPE_VIEW_CLASS(klass);
    view_class->render_buffer = kalpa_view_render_buffer;
    view_class->buffers_changed = kalpa_view_buffers_changed;
    view_class->set_cursor_from_name = kalpa_view_set_cursor_from_name;
}

/* ------------------------------------------------------------------ display */

#define KALPA_TYPE_DISPLAY (kalpa_display_get_type())
G_DECLARE_FINAL_TYPE(KalpaDisplay, kalpa_display, KALPA, DISPLAY, WPEDisplay)

struct _KalpaDisplay {
    WPEDisplay parent;
    WPEDRMDevice *drm;
    gboolean drm_checked;
    int gbm_fd;
    struct gbm_device *gbm;
};

G_DEFINE_FINAL_TYPE(KalpaDisplay, kalpa_display, WPE_TYPE_DISPLAY)

static gboolean kalpa_display_connect(WPEDisplay *d, GError **error)
{
    (void)d;
    (void)error;
    return TRUE;
}

static WPEView *kalpa_display_create_view(WPEDisplay *d)
{
    return WPE_VIEW(g_object_new(KALPA_TYPE_VIEW, "display", d, NULL));
}

static WPEToplevel *kalpa_display_create_toplevel(WPEDisplay *d, guint max_views)
{
    return WPE_TOPLEVEL(g_object_new(KALPA_TYPE_TOPLEVEL, "display", d, "max-views", max_views, NULL));
}

static guint kalpa_display_get_n_screens(WPEDisplay *d)
{
    (void)d;
    return screens ? screens->len : 0;
}

static WPEScreen *kalpa_display_get_screen(WPEDisplay *d, guint index)
{
    (void)d;
    return screens && index < screens->len ? g_ptr_array_index(screens, index) : NULL;
}

static WPEKeymap *kalpa_display_get_keymap(WPEDisplay *d)
{
    (void)d;
    if (!keymap)
        keymap = wpe_keymap_xkb_new();
    return keymap;
}

static WPEClipboard *kalpa_display_get_clipboard(WPEDisplay *d)
{
    if (!clipboard)
        clipboard = WPE_CLIPBOARD(g_object_new(KALPA_TYPE_CLIPBOARD, "display", d, NULL));
    return clipboard;
}

static PFNEGLGETPLATFORMDISPLAYEXTPROC get_platform_display(void)
{
    return (PFNEGLGETPLATFORMDISPLAYEXTPROC)eglGetProcAddress("eglGetPlatformDisplayEXT");
}

/* Whether the GPU behind a render node draws in hardware. A VM's virtio-gpu
 * without 3D still has a render node, but Mesa can only offer its CPU
 * renderer (llvmpipe) there, and pages are faster drawn by WebKit's own CPU
 * path into shared memory than through llvmpipe. */
static gboolean render_node_accelerated(const char *path)
{
    gboolean accelerated = FALSE;
    int fd = open(path, O_RDWR | O_CLOEXEC);
    if (fd < 0)
        return FALSE;
    struct gbm_device *gbm = gbm_create_device(fd);
    PFNEGLGETPLATFORMDISPLAYEXTPROC get = get_platform_display();
    EGLDisplay egl = gbm && get ? get(EGL_PLATFORM_GBM_KHR, gbm, NULL) : EGL_NO_DISPLAY;
    if (egl != EGL_NO_DISPLAY && eglInitialize(egl, NULL, NULL)) {
        static const EGLint attribs[] = { EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE };
        eglBindAPI(EGL_OPENGL_ES_API);
        EGLContext ctx = eglCreateContext(egl, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, attribs);
        if (ctx != EGL_NO_CONTEXT && eglMakeCurrent(egl, EGL_NO_SURFACE, EGL_NO_SURFACE, ctx)) {
            typedef const unsigned char *(*GetString)(unsigned);
            GetString get_string = (GetString)eglGetProcAddress("glGetString");
            const char *renderer = get_string ? (const char *)get_string(0x1F01 /* GL_RENDERER */) : NULL;
            accelerated = renderer && !strstr(renderer, "llvmpipe") && !strstr(renderer, "softpipe") && !strstr(renderer, "lavapipe");
            eglMakeCurrent(egl, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
        }
        if (ctx != EGL_NO_CONTEXT)
            eglDestroyContext(egl, ctx);
        eglTerminate(egl);
    }
    if (gbm)
        gbm_device_destroy(gbm);
    close(fd);
    return accelerated;
}

/* The GPU, if it can render pages: then WebKit draws them there and hands
 * over DMA-BUFs. Otherwise (no GPU with 3D, or KALPA_BROWSER_SOFTWARE=1) it
 * draws them on the CPU into shared memory. */
static WPEDRMDevice *kalpa_display_get_drm_device(WPEDisplay *d)
{
    KalpaDisplay *self = KALPA_DISPLAY(d);
    if (self->drm_checked)
        return self->drm;
    self->drm_checked = TRUE;
    const char *sw = getenv("KALPA_BROWSER_SOFTWARE");
    if (sw && *sw && strcmp(sw, "0") != 0)
        return NULL;
    for (int i = 128; i < 192; i++) {
        char render[64], primary[64];
        snprintf(render, sizeof render, "/dev/dri/renderD%d", i);
        if (access(render, R_OK | W_OK) != 0 || !render_node_accelerated(render))
            continue;
        /* The primary node of the same device: cardN with N = i - 128 on
         * the machines Kalpa targets (one GPU, one driver). */
        snprintf(primary, sizeof primary, "/dev/dri/card%d", i - 128);
        self->drm = wpe_drm_device_new(access(primary, F_OK) == 0 ? primary : NULL, render);
        break;
    }
    return self->drm;
}

/* WebKit's EGL display in this process: GBM on the GPU's render node, or
 * surfaceless (no GPU) when pages come as shared memory. WebKit initialises
 * it. */
static gpointer kalpa_display_get_egl_display(WPEDisplay *d, GError **error)
{
    KalpaDisplay *self = KALPA_DISPLAY(d);
    PFNEGLGETPLATFORMDISPLAYEXTPROC get = get_platform_display();
    if (!get) {
        g_set_error_literal(error, WPE_EGL_ERROR, WPE_EGL_ERROR_NOT_AVAILABLE, "no eglGetPlatformDisplayEXT");
        return NULL;
    }
    WPEDRMDevice *drm = wpe_display_get_drm_device(d);
    EGLDisplay egl = EGL_NO_DISPLAY;
    if (drm) {
        self->gbm_fd = open(wpe_drm_device_get_render_node(drm), O_RDWR | O_CLOEXEC);
        self->gbm = self->gbm_fd >= 0 ? gbm_create_device(self->gbm_fd) : NULL;
        if (self->gbm)
            egl = get(EGL_PLATFORM_GBM_KHR, self->gbm, NULL);
    } else
        egl = get(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
    if (egl == EGL_NO_DISPLAY) {
        g_set_error_literal(error, WPE_EGL_ERROR, WPE_EGL_ERROR_NOT_AVAILABLE, "no EGL display");
        return NULL;
    }
    return egl;
}

static void kalpa_display_dispose(GObject *object)
{
    KalpaDisplay *self = KALPA_DISPLAY(object);
    g_clear_pointer(&self->drm, wpe_drm_device_unref);
    g_clear_pointer(&self->gbm, gbm_device_destroy);
    if (self->gbm_fd >= 0)
        close(self->gbm_fd);
    self->gbm_fd = -1;
    G_OBJECT_CLASS(kalpa_display_parent_class)->dispose(object);
}

static void kalpa_display_init(KalpaDisplay *self) { self->gbm_fd = -1; }

static void kalpa_display_class_init(KalpaDisplayClass *klass)
{
    G_OBJECT_CLASS(klass)->dispose = kalpa_display_dispose;
    WPEDisplayClass *display_class = WPE_DISPLAY_CLASS(klass);
    display_class->connect = kalpa_display_connect;
    display_class->create_view = kalpa_display_create_view;
    display_class->create_toplevel = kalpa_display_create_toplevel;
    display_class->get_n_screens = kalpa_display_get_n_screens;
    display_class->get_screen = kalpa_display_get_screen;
    display_class->get_keymap = kalpa_display_get_keymap;
    display_class->get_clipboard = kalpa_display_get_clipboard;
    display_class->get_drm_device = kalpa_display_get_drm_device;
    display_class->get_egl_display = kalpa_display_get_egl_display;
}

/* ------------------------------------------------------------------ web views */

static uint64_t web_id(WebKitWebView *web)
{
    return (uint64_t)(uintptr_t)g_object_get_data(G_OBJECT(web), ID_KEY);
}

static void on_title(WebKitWebView *web, GParamSpec *p, gpointer data)
{
    (void)p;
    const char *t = webkit_web_view_get_title(web);
    if (callbacks.title)
        callbacks.title((uint64_t)(uintptr_t)data, t ? t : "");
}

static void on_uri(WebKitWebView *web, GParamSpec *p, gpointer data)
{
    (void)p;
    const char *u = webkit_web_view_get_uri(web);
    if (callbacks.uri)
        callbacks.uri((uint64_t)(uintptr_t)data, u ? u : "");
}

static void report_history(WebKitWebView *web, gpointer data)
{
    if (callbacks.history)
        callbacks.history((uint64_t)(uintptr_t)data, webkit_web_view_can_go_back(web), webkit_web_view_can_go_forward(web));
}

static void on_progress(WebKitWebView *web, GParamSpec *p, gpointer data)
{
    (void)p;
    if (callbacks.progress)
        callbacks.progress((uint64_t)(uintptr_t)data, webkit_web_view_get_estimated_load_progress(web), webkit_web_view_is_loading(web));
}

static void on_load_changed(WebKitWebView *web, WebKitLoadEvent event, gpointer data)
{
    on_progress(web, NULL, data);
    report_history(web, data);
    if (event == WEBKIT_LOAD_STARTED)
        g_object_set_data(G_OBJECT(web), FAILED_KEY, NULL);
    if (event == WEBKIT_LOAD_FINISHED && !g_object_get_data(G_OBJECT(web), FAILED_KEY) && callbacks.finished)
        callbacks.finished((uint64_t)(uintptr_t)data);
}

/* The browser shows its own page for a load that failed; not for one that
 * was stopped, or that turned into a download. */
static gboolean on_load_failed(WebKitWebView *web, WebKitLoadEvent event, const char *uri, GError *error, gpointer data)
{
    (void)event;
    if (g_error_matches(error, WEBKIT_NETWORK_ERROR, WEBKIT_NETWORK_ERROR_CANCELLED)
        || g_error_matches(error, WEBKIT_POLICY_ERROR, WEBKIT_POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE))
        return FALSE;
    g_object_set_data(G_OBJECT(web), FAILED_KEY, GINT_TO_POINTER(1));
    if (callbacks.failed)
        callbacks.failed((uint64_t)(uintptr_t)data, uri ? uri : "", error && error->message ? error->message : "The page could not be loaded.");
    return TRUE;
}

/* For developers (KALPA_BROWSER_CONSOLE=1): each request a page made, with
 * its status and size, next to the page's console messages. */
static gboolean developer_log(void)
{
    static int on = -1;
    if (on < 0)
        on = g_strcmp0(g_getenv("KALPA_BROWSER_CONSOLE"), "1") == 0;
    return on;
}

static void on_resource_finished(WebKitWebResource *resource, gpointer data)
{
    (void)data;
    WebKitURIResponse *r = webkit_web_resource_get_response(resource);
    g_print("REQUEST %.1f %u %" G_GUINT64_FORMAT " %.200s\n", g_get_monotonic_time() / 1e6,
        r ? webkit_uri_response_get_status_code(r) : 0,
        r ? webkit_uri_response_get_content_length(r) : 0, webkit_web_resource_get_uri(resource));
}

static void on_resource_failed(WebKitWebResource *resource, GError *error, gpointer data)
{
    (void)data;
    g_print("REQUEST %.1f failed (%s) %.200s\n", g_get_monotonic_time() / 1e6, error->message, webkit_web_resource_get_uri(resource));
}

static void on_resource(WebKitWebView *web, WebKitWebResource *resource, WebKitURIRequest *request, gpointer data)
{
    (void)web;
    (void)request;
    (void)data;
    g_signal_connect(resource, "finished", G_CALLBACK(on_resource_finished), NULL);
    g_signal_connect(resource, "failed", G_CALLBACK(on_resource_failed), NULL);
}

static void on_back_forward_changed(WebKitBackForwardList *list, WebKitBackForwardListItem *added, gpointer removed, gpointer web)
{
    (void)list;
    (void)added;
    (void)removed;
    report_history(WEBKIT_WEB_VIEW(web), g_object_get_data(G_OBJECT(web), ID_KEY));
}

/* WebKit modifier bits in a navigation action: control 1, shift 2. */
#define NAV_CONTROL 1u
#define NAV_SHIFT 2u

static gboolean on_decide_policy(WebKitWebView *web, WebKitPolicyDecision *decision, WebKitPolicyDecisionType type, gpointer data)
{
    (void)web;
    uint64_t id = (uint64_t)(uintptr_t)data;
    if (type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION || type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION) {
        /* A Ctrl- or middle-click on a link opens a tab: in the background,
         * unless Shift is down too. Other windows a page opens come
         * through "create". */
        WebKitNavigationAction *a = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
        const char *uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(a));
        guint button = webkit_navigation_action_get_mouse_button(a);
        guint mods = webkit_navigation_action_get_modifiers(a);
        gboolean link = webkit_navigation_action_get_navigation_type(a) == WEBKIT_NAVIGATION_TYPE_LINK_CLICKED;
        if (uri && link && callbacks.open_tab && (button == 2 || (mods & NAV_CONTROL))) {
            callbacks.open_tab(id, uri, !(mods & NAV_SHIFT));
            webkit_policy_decision_ignore(decision);
            return TRUE;
        }
        return FALSE;
    }
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) {
        /* What the browser can't show, or the site says to save: a download. */
        WebKitResponsePolicyDecision *r = WEBKIT_RESPONSE_POLICY_DECISION(decision);
        if (!webkit_response_policy_decision_is_main_frame_main_resource(r))
            return FALSE;
        gboolean attachment = FALSE;
        WebKitURIResponse *response = webkit_response_policy_decision_get_response(r);
        SoupMessageHeaders *headers = response ? webkit_uri_response_get_http_headers(response) : NULL;
        if (headers) {
            const char *cd = soup_message_headers_get_one(headers, "Content-Disposition");
            attachment = cd && g_ascii_strncasecmp(cd, "attachment", 10) == 0;
        }
        if (attachment || !webkit_response_policy_decision_is_mime_type_supported(r)) {
            webkit_policy_decision_download(decision);
            return TRUE;
        }
    }
    return FALSE;
}

static void on_crashed(WebKitWebView *web, WebKitWebProcessTerminationReason reason, gpointer data)
{
    (void)web;
    (void)reason;
    if (callbacks.crashed)
        callbacks.crashed((uint64_t)(uintptr_t)data);
}

static void on_close(WebKitWebView *web, gpointer data)
{
    (void)web;
    if (callbacks.close)
        callbacks.close((uint64_t)(uintptr_t)data);
}

static gboolean on_context_menu(WebKitWebView *web, WebKitContextMenu *menu, WebKitHitTestResult *hit, gpointer data)
{
    (void)web;
    (void)menu;
    if (!callbacks.context_menu)
        return FALSE;
    KalpaHit h = {
        .link = webkit_hit_test_result_context_is_link(hit),
        .image = webkit_hit_test_result_context_is_image(hit),
        .media = webkit_hit_test_result_context_is_media(hit),
        .editable = webkit_hit_test_result_context_is_editable(hit),
        .selection = webkit_hit_test_result_context_is_selection(hit),
        .link_uri = webkit_hit_test_result_get_link_uri(hit),
        .image_uri = webkit_hit_test_result_get_image_uri(hit),
        .media_uri = webkit_hit_test_result_get_media_uri(hit),
    };
    callbacks.context_menu((uint64_t)(uintptr_t)data, &h);
    return TRUE;
}

static void on_found(WebKitFindController *fc, guint count, gpointer data)
{
    (void)fc;
    if (callbacks.find_result)
        callbacks.find_result((uint64_t)(uintptr_t)data, 1, count);
}

static void on_not_found(WebKitFindController *fc, gpointer data)
{
    (void)fc;
    if (callbacks.find_result)
        callbacks.find_result((uint64_t)(uintptr_t)data, 0, 0);
}

/* ------------------------------------------------------------------ questions */

/* What a page is waiting on: a script dialog (boxed, reffed) or a request
 * object (a GObject, reffed). */
typedef struct {
    int kind;
    WebKitScriptDialog *dialog;
    GObject *request;
    gulong cancelled_handler;
} Ask;

static void ask_free(gpointer p)
{
    Ask *a = p;
    if (a->dialog)
        webkit_script_dialog_unref(a->dialog);
    if (a->request) {
        if (a->cancelled_handler)
            g_signal_handler_disconnect(a->request, a->cancelled_handler);
        g_object_unref(a->request);
    }
    g_free(a);
}

static uint64_t ask_add(Ask *a)
{
    if (!asks)
        asks = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, ask_free);
    uint64_t *key = g_new(uint64_t, 1);
    *key = next_ask++;
    g_hash_table_insert(asks, key, a);
    return *key;
}

/* The host of the page, for "example.com says" (owned). */
static char *page_host(WebKitWebView *web)
{
    const char *uri = webkit_web_view_get_uri(web);
    GUri *u = uri ? g_uri_parse(uri, G_URI_FLAGS_NONE, NULL) : NULL;
    char *host = u && g_uri_get_host(u) ? g_strdup(g_uri_get_host(u)) : g_strdup("This page");
    if (u)
        g_uri_unref(u);
    return host;
}

static void send_ask(WebKitWebView *web, Ask *a, const char *origin, const char *text, const char *value)
{
    uint64_t id = ask_add(a);
    callbacks.ask(web_id(web), id, a->kind, origin ? origin : "", text ? text : "", value ? value : "");
}

/* alert, confirm, prompt and "leave this page?": answered later, so the
 * page waits while the user reads it. */
static gboolean on_script_dialog(WebKitWebView *web, WebKitScriptDialog *dialog, gpointer data)
{
    (void)data;
    if (!callbacks.ask)
        return FALSE;
    Ask *a = g_new0(Ask, 1);
    switch (webkit_script_dialog_get_dialog_type(dialog)) {
    case WEBKIT_SCRIPT_DIALOG_ALERT: a->kind = KALPA_ASK_ALERT; break;
    case WEBKIT_SCRIPT_DIALOG_CONFIRM: a->kind = KALPA_ASK_CONFIRM; break;
    case WEBKIT_SCRIPT_DIALOG_PROMPT: a->kind = KALPA_ASK_PROMPT; break;
    default: a->kind = KALPA_ASK_LEAVE; break;
    }
    a->dialog = webkit_script_dialog_ref(dialog);
    char *host = page_host(web);
    send_ask(web, a, host, webkit_script_dialog_get_message(dialog),
        a->kind == KALPA_ASK_PROMPT ? webkit_script_dialog_prompt_get_default_text(dialog) : "");
    g_free(host);
    return TRUE;
}

/* <input type=file>: Files chooses (kalpa-files --pick). */
static gboolean on_file_chooser(WebKitWebView *web, WebKitFileChooserRequest *request, gpointer data)
{
    (void)data;
    if (!callbacks.ask)
        return FALSE;
    Ask *a = g_new0(Ask, 1);
    a->kind = KALPA_ASK_FILES;
    a->request = g_object_ref(G_OBJECT(request));
    char *host = page_host(web);
    send_ask(web, a, host, "", webkit_file_chooser_request_get_select_multiple(request) ? "1" : "0");
    g_free(host);
    return TRUE;
}

/* What a permission is for, in words ("use your camera"), or NULL for the
 * ones Kalpa turns down without asking: there is nothing behind them yet
 * (no notification centre, location service or pointer lock), or they are
 * never needed (media keys systems, XR, plug-in installs). */
static const char *permission_text(WebKitPermissionRequest *r)
{
    if (WEBKIT_IS_USER_MEDIA_PERMISSION_REQUEST(r)) {
        WebKitUserMediaPermissionRequest *m = WEBKIT_USER_MEDIA_PERMISSION_REQUEST(r);
        if (webkit_user_media_permission_is_for_display_device(m))
            return "see your screen";
        gboolean audio = webkit_user_media_permission_is_for_audio_device(m);
        gboolean video = webkit_user_media_permission_is_for_video_device(m);
        return audio && video ? "use your camera and microphone" : video ? "use your camera" : "use your microphone";
    }
    if (WEBKIT_IS_WEBSITE_DATA_ACCESS_PERMISSION_REQUEST(r))
        return "use its cookies and site data while you're on this site";
    return NULL;
}

static gboolean on_permission(WebKitWebView *web, WebKitPermissionRequest *request, gpointer data)
{
    (void)data;
    const char *text = permission_text(request);
    if (!callbacks.ask || !text) {
        webkit_permission_request_deny(request);
        return TRUE;
    }
    Ask *a = g_new0(Ask, 1);
    a->kind = KALPA_ASK_PERMISSION;
    a->request = g_object_ref(G_OBJECT(request));
    char *origin = NULL;
    if (WEBKIT_IS_WEBSITE_DATA_ACCESS_PERMISSION_REQUEST(request))
        origin = g_strdup(webkit_website_data_access_permission_request_get_requesting_domain(
            WEBKIT_WEBSITE_DATA_ACCESS_PERMISSION_REQUEST(request)));
    else
        origin = page_host(web);
    send_ask(web, a, origin, text, "");
    g_free(origin);
    return TRUE;
}

static void on_auth_cancelled(WebKitAuthenticationRequest *request, gpointer data)
{
    (void)request;
    uint64_t id = (uint64_t)(uintptr_t)data;
    if (callbacks.ask_gone)
        callbacks.ask_gone(id);
    if (asks)
        g_hash_table_remove(asks, &id);
}

/* HTTP sign-in (Basic, Digest, NTLM, Negotiate). Certificates are left to
 * WebKit, which turns them down. */
static gboolean on_authenticate(WebKitWebView *web, WebKitAuthenticationRequest *request, gpointer data)
{
    (void)data;
    switch (webkit_authentication_request_get_scheme(request)) {
    case WEBKIT_AUTHENTICATION_SCHEME_CLIENT_CERTIFICATE_REQUESTED:
    case WEBKIT_AUTHENTICATION_SCHEME_SERVER_TRUST_EVALUATION_REQUESTED:
    case WEBKIT_AUTHENTICATION_SCHEME_CLIENT_CERTIFICATE_PIN_REQUESTED:
        return FALSE;
    default:
        break;
    }
    if (!callbacks.ask)
        return FALSE;
    Ask *a = g_new0(Ask, 1);
    a->kind = webkit_authentication_request_is_retry(request) ? KALPA_ASK_SIGN_IN_AGAIN : KALPA_ASK_SIGN_IN;
    a->request = g_object_ref(G_OBJECT(request));
    uint64_t id = ask_add(a);
    a->cancelled_handler = g_signal_connect(request, "cancelled", G_CALLBACK(on_auth_cancelled), (gpointer)(uintptr_t)id);
    WebKitCredential *proposed = webkit_authentication_request_get_proposed_credential(request);
    const char *user = proposed ? webkit_credential_get_username(proposed) : NULL;
    const char *host = webkit_authentication_request_get_host(request);
    const char *realm = webkit_authentication_request_get_realm(request);
    callbacks.ask(web_id(web), id, a->kind, host ? host : "", realm ? realm : "", user ? user : "");
    if (proposed)
        webkit_credential_free(proposed);
    return TRUE;
}

void kalpa_ask_answer(uint64_t id, int ok, const char *text, const char *password)
{
    Ask *a = asks ? g_hash_table_lookup(asks, &id) : NULL;
    if (!a)
        return;
    if (a->dialog) {
        if (a->kind == KALPA_ASK_CONFIRM || a->kind == KALPA_ASK_LEAVE)
            webkit_script_dialog_confirm_set_confirmed(a->dialog, ok);
        else if (a->kind == KALPA_ASK_PROMPT && ok)
            webkit_script_dialog_prompt_set_text(a->dialog, text ? text : "");
        webkit_script_dialog_close(a->dialog);
    } else if (a->kind == KALPA_ASK_PERMISSION) {
        if (ok)
            webkit_permission_request_allow(WEBKIT_PERMISSION_REQUEST(a->request));
        else
            webkit_permission_request_deny(WEBKIT_PERMISSION_REQUEST(a->request));
    } else if (a->kind == KALPA_ASK_SIGN_IN || a->kind == KALPA_ASK_SIGN_IN_AGAIN) {
        WebKitAuthenticationRequest *r = WEBKIT_AUTHENTICATION_REQUEST(a->request);
        /* Answered: WebKit's "cancelled" no longer concerns us. */
        g_signal_handler_disconnect(a->request, a->cancelled_handler);
        a->cancelled_handler = 0;
        if (ok) {
            WebKitCredential *c = webkit_credential_new(text ? text : "", password ? password : "", WEBKIT_CREDENTIAL_PERSISTENCE_FOR_SESSION);
            webkit_authentication_request_authenticate(r, c);
            webkit_credential_free(c);
        } else {
            webkit_authentication_request_cancel(r);
        }
    } else if (a->kind == KALPA_ASK_FILES) {
        webkit_file_chooser_request_cancel(WEBKIT_FILE_CHOOSER_REQUEST(a->request));
    }
    g_hash_table_remove(asks, &id);
}

void kalpa_ask_files(uint64_t id, const char *const *paths, unsigned n)
{
    Ask *a = asks ? g_hash_table_lookup(asks, &id) : NULL;
    if (!a || a->kind != KALPA_ASK_FILES)
        return;
    WebKitFileChooserRequest *r = WEBKIT_FILE_CHOOSER_REQUEST(a->request);
    if (n == 0) {
        webkit_file_chooser_request_cancel(r);
    } else {
        const char **list = g_new0(const char *, n + 1);
        for (unsigned i = 0; i < n; i++)
            list[i] = paths[i];
        webkit_file_chooser_request_select_files(r, (const gchar *const *)list);
        g_free(list);
    }
    g_hash_table_remove(asks, &id);
}

/* A message from a page: only kalpa:// pages may send them, and the
 * Rust side checks again. */
static void on_script_message(WebKitUserContentManager *manager, JSCValue *value, gpointer data)
{
    (void)data;
    WebKitWebView *web = g_object_get_data(G_OBJECT(manager), WEB_KEY);
    if (!web || !callbacks.message)
        return;
    const char *uri = webkit_web_view_get_uri(web);
    if (!uri || strncmp(uri, "kalpa:", 6) != 0)
        return;
    char *json = jsc_value_is_string(value) ? jsc_value_to_string(value) : jsc_value_to_json(value, 0);
    if (json)
        callbacks.message(web_id(web), json);
    g_free(json);
}

typedef struct {
    uint64_t id;
    WebKitScriptMessageReply *reply;
    JSCContext *context;
} Passkey;

static void passkey_free(gpointer p)
{
    Passkey *k = p;
    webkit_script_message_reply_unref(k->reply);
    g_object_unref(k->context);
    g_free(k);
}

/* A passkey request from the bridge, in the isolated world of a top frame. */
static gboolean on_passkey_message(WebKitUserContentManager *manager, JSCValue *value, WebKitScriptMessageReply *reply, gpointer data)
{
    (void)data;
    if (!callbacks.passkey || !callbacks.next_id || !jsc_value_is_string(value)) {
        webkit_script_message_reply_return_error_message(reply, "Not allowed.");
        return TRUE;
    }
    if (!passkeys)
        passkeys = g_hash_table_new_full(g_int64_hash, g_int64_equal, NULL, passkey_free);
    Passkey *k = g_new0(Passkey, 1);
    k->id = callbacks.next_id();
    k->reply = webkit_script_message_reply_ref(reply);
    k->context = g_object_ref(jsc_value_get_context(value));
    g_hash_table_insert(passkeys, &k->id, k);

    GArray *ids = g_array_new(FALSE, FALSE, sizeof(uint64_t));
    GPtrArray *uris = g_ptr_array_new();
    for (guint i = 0; i < views->len; i++) {
        WebKitWebView *web = g_ptr_array_index(views, i);
        if (webkit_web_view_get_user_content_manager(web) != manager)
            continue;
        uint64_t id = web_id(web);
        const char *uri = webkit_web_view_get_uri(web);
        g_array_append_val(ids, id);
        g_ptr_array_add(uris, (gpointer)(uri ? uri : ""));
    }
    char *json = jsc_value_to_string(value);
    callbacks.passkey(k->id, json, (const uint64_t *)(void *)ids->data, (const char *const *)uris->pdata, ids->len);
    g_free(json);
    g_array_free(ids, TRUE);
    g_ptr_array_free(uris, TRUE);
    return TRUE;
}

void kalpa_passkey_reply(uint64_t req, const char *json)
{
    Passkey *k = passkeys ? g_hash_table_lookup(passkeys, &req) : NULL;
    if (!k)
        return;
    JSCValue *v = jsc_value_new_string(k->context, json ? json : "");
    webkit_script_message_reply_return_value(k->reply, v);
    g_object_unref(v);
    g_hash_table_remove(passkeys, &req);
}

void kalpa_set_passkey_scripts(const char *page, const char *bridge, const char *world, const char *handler)
{
    passkey_page = g_strdup(page);
    passkey_bridge = g_strdup(bridge);
    passkey_world = g_strdup(world);
    passkey_handler = g_strdup(handler);
}

static void add_passkey_scripts(WebKitUserContentManager *m)
{
    if (!passkey_page || !passkey_bridge)
        return;
    WebKitUserScript *page = webkit_user_script_new(passkey_page, WEBKIT_USER_CONTENT_INJECT_TOP_FRAME,
        WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START, NULL, NULL);
    WebKitUserScript *bridge = webkit_user_script_new_for_world(passkey_bridge, WEBKIT_USER_CONTENT_INJECT_TOP_FRAME,
        WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START, passkey_world, NULL, NULL);
    webkit_user_content_manager_add_script(m, page);
    webkit_user_content_manager_add_script(m, bridge);
    webkit_user_script_unref(page);
    webkit_user_script_unref(bridge);
    webkit_user_content_manager_register_script_message_handler_with_reply(m, passkey_handler, passkey_world);
    char *signal = g_strdup_printf("script-message-with-reply-received::%s", passkey_handler);
    g_signal_connect(m, signal, G_CALLBACK(on_passkey_message), NULL);
    g_free(signal);
}

static void apply_filter(WebKitUserContentManager *m)
{
    webkit_user_content_manager_remove_all_filters(m);
    if (filter && filter_enabled)
        webkit_user_content_manager_add_filter(m, filter);
}

static WebKitUserContentManager *new_content_manager(void)
{
    WebKitUserContentManager *m = webkit_user_content_manager_new();
    webkit_user_content_manager_register_script_message_handler(m, "kalpa", NULL);
    g_signal_connect(m, "script-message-received::kalpa", G_CALLBACK(on_script_message), NULL);
    add_passkey_scripts(m);
    apply_filter(m);
    return m;
}

static WebKitWebView *on_create(WebKitWebView *web, WebKitNavigationAction *action, gpointer data);
static void on_page_icons(WebKitWebView *web, GParamSpec *p, gpointer data);

static void setup_view(WebKitWebView *web, uint64_t id)
{
    gpointer data = (gpointer)(uintptr_t)id;
    g_object_set_data(G_OBJECT(web), ID_KEY, data);
    WPEView *view = webkit_web_view_get_wpe_view(web);
    g_object_set_data(G_OBJECT(view), ID_KEY, data);
    WPEToplevel *toplevel = wpe_view_get_toplevel(view);
    if (toplevel)
        g_object_set_data(G_OBJECT(toplevel), ID_KEY, data);
    WebKitUserContentManager *m = webkit_web_view_get_user_content_manager(web);
    if (m && !g_object_get_data(G_OBJECT(m), WEB_KEY))
        g_object_set_data(G_OBJECT(m), WEB_KEY, web);

    g_signal_connect(web, "notify::title", G_CALLBACK(on_title), data);
    g_signal_connect(web, "notify::uri", G_CALLBACK(on_uri), data);
    g_signal_connect(web, "notify::estimated-load-progress", G_CALLBACK(on_progress), data);
    g_signal_connect(web, "notify::is-loading", G_CALLBACK(on_progress), data);
    g_signal_connect(web, "notify::page-icons", G_CALLBACK(on_page_icons), data);
    g_signal_connect(web, "load-changed", G_CALLBACK(on_load_changed), data);
    g_signal_connect(web, "load-failed", G_CALLBACK(on_load_failed), data);
    g_signal_connect(web, "decide-policy", G_CALLBACK(on_decide_policy), data);
    g_signal_connect(web, "create", G_CALLBACK(on_create), data);
    g_signal_connect(web, "web-process-terminated", G_CALLBACK(on_crashed), data);
    g_signal_connect(web, "close", G_CALLBACK(on_close), data);
    g_signal_connect(web, "context-menu", G_CALLBACK(on_context_menu), data);
    g_signal_connect(web, "script-dialog", G_CALLBACK(on_script_dialog), data);
    g_signal_connect(web, "run-file-chooser", G_CALLBACK(on_file_chooser), data);
    g_signal_connect(web, "permission-request", G_CALLBACK(on_permission), data);
    g_signal_connect(web, "authenticate", G_CALLBACK(on_authenticate), data);
    g_signal_connect(webkit_web_view_get_back_forward_list(web), "changed", G_CALLBACK(on_back_forward_changed), web);
    if (developer_log())
        g_signal_connect(web, "resource-load-started", G_CALLBACK(on_resource), NULL);
    WebKitFindController *fc = webkit_web_view_get_find_controller(web);
    g_signal_connect(fc, "found-text", G_CALLBACK(on_found), data);
    g_signal_connect(fc, "failed-to-find-text", G_CALLBACK(on_not_found), data);
    g_ptr_array_add(views, web);
}

/* window.open and target=_blank: a view tied to the opener (same session,
 * window.opener works), which the Rust side puts in a tab next to it. */
static WebKitWebView *on_create(WebKitWebView *web, WebKitNavigationAction *action, gpointer data)
{
    (void)action;
    if (!callbacks.next_id || !callbacks.created)
        return NULL;
    uint64_t id = callbacks.next_id();
    WebKitWebView *child = WEBKIT_WEB_VIEW(g_object_new(WEBKIT_TYPE_WEB_VIEW,
        "related-view", web,
        "settings", settings,
        "user-content-manager", webkit_web_view_get_user_content_manager(web),
        NULL));
    setup_view(child, id);
    callbacks.created((uint64_t)(uintptr_t)data, id, child);
    return child;
}

/* ------------------------------------------------------------------ downloads */

static uint64_t download_id(WebKitDownload *d)
{
    return (uint64_t)(uintptr_t)g_object_get_data(G_OBJECT(d), DOWNLOAD_KEY);
}

static uint64_t download_size(WebKitDownload *d)
{
    WebKitURIResponse *r = webkit_download_get_response(d);
    return r ? webkit_uri_response_get_content_length(r) : 0;
}

/* `name` in `dir`, as "name (1).ext" and so on if it is taken. */
static char *unique_path(const char *dir, const char *name)
{
    char *path = g_build_filename(dir, name, NULL);
    if (!g_file_test(path, G_FILE_TEST_EXISTS))
        return path;
    g_free(path);
    const char *dot = strrchr(name, '.');
    int stem = dot && dot != name ? (int)(dot - name) : (int)strlen(name);
    for (int i = 1; i < 10000; i++) {
        char *n = g_strdup_printf("%.*s (%d)%s", stem, name, i, name + stem);
        path = g_build_filename(dir, n, NULL);
        g_free(n);
        if (!g_file_test(path, G_FILE_TEST_EXISTS))
            return path;
        g_free(path);
    }
    return g_build_filename(dir, name, NULL);
}

static gboolean on_decide_destination(WebKitDownload *d, const char *suggested, gpointer data)
{
    (void)data;
    char *base = g_path_get_basename(suggested && *suggested ? suggested : "download");
    if (!*base || strcmp(base, ".") == 0 || strcmp(base, "/") == 0 || strcmp(base, "..") == 0) {
        g_free(base);
        base = g_strdup("download");
    }
    g_mkdir_with_parents(downloads_dir, 0755);
    char *path = unique_path(downloads_dir, base);
    webkit_download_set_destination(d, path);
    g_free(path);
    g_free(base);
    return TRUE;
}

static void on_created_destination(WebKitDownload *d, const char *destination, gpointer data)
{
    (void)data;
    WebKitURIRequest *req = webkit_download_get_request(d);
    if (callbacks.download_started)
        callbacks.download_started(download_id(d), req ? webkit_uri_request_get_uri(req) : "", destination, download_size(d));
}

static void on_received_data(WebKitDownload *d, guint64 length, gpointer data)
{
    (void)length;
    (void)data;
    /* At most ten times a second. */
    gint64 now = g_get_monotonic_time();
    gint64 *last = g_object_get_data(G_OBJECT(d), "kalpa-last-progress");
    if (!last) {
        last = g_new0(gint64, 1);
        g_object_set_data_full(G_OBJECT(d), "kalpa-last-progress", last, g_free);
    }
    if (now - *last < 100000)
        return;
    *last = now;
    if (callbacks.download_progress)
        callbacks.download_progress(download_id(d), webkit_download_get_received_data_length(d), download_size(d));
}

static void on_download_failed(WebKitDownload *d, GError *error, gpointer data)
{
    (void)data;
    gboolean cancelled = g_error_matches(error, WEBKIT_DOWNLOAD_ERROR, WEBKIT_DOWNLOAD_ERROR_CANCELLED_BY_USER);
    g_object_set_data(G_OBJECT(d), FAILED_KEY, GINT_TO_POINTER(cancelled ? 2 : 1));
}

static void on_download_finished(WebKitDownload *d, gpointer data)
{
    (void)data;
    int failed = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(d), FAILED_KEY));
    uint64_t id = download_id(d);
    if (!failed && callbacks.download_progress) {
        guint64 n = webkit_download_get_received_data_length(d);
        callbacks.download_progress(id, n, n);
    }
    if (callbacks.download_finished)
        callbacks.download_finished(id, failed == 0, failed == 2);
    g_hash_table_remove(downloads, (gpointer)(uintptr_t)id);
}

static void on_download_started(WebKitNetworkSession *s, WebKitDownload *d, gpointer data)
{
    (void)s;
    (void)data;
    uint64_t id = callbacks.next_id ? callbacks.next_id() : 0;
    g_object_set_data(G_OBJECT(d), DOWNLOAD_KEY, (gpointer)(uintptr_t)id);
    g_hash_table_insert(downloads, (gpointer)(uintptr_t)id, g_object_ref(d));
    g_signal_connect(d, "decide-destination", G_CALLBACK(on_decide_destination), NULL);
    g_signal_connect(d, "created-destination", G_CALLBACK(on_created_destination), NULL);
    g_signal_connect(d, "received-data", G_CALLBACK(on_received_data), NULL);
    g_signal_connect(d, "failed", G_CALLBACK(on_download_failed), NULL);
    g_signal_connect(d, "finished", G_CALLBACK(on_download_finished), NULL);
}

void kalpa_download_cancel(uint64_t id)
{
    WebKitDownload *d = g_hash_table_lookup(downloads, (gpointer)(uintptr_t)id);
    if (d)
        webkit_download_cancel(d);
}

/* ------------------------------------------------------------------ site icons */

/* Skia's N32 pixels (B, G, R, A premultiplied on Kalpa's machines) to
 * straight RGBA. */
static void send_icon(uint64_t id, WebKitImage *img)
{
    int w = webkit_image_get_width(img), h = webkit_image_get_height(img);
    guint stride = webkit_image_get_stride(img);
    GBytes *bytes = webkit_image_as_bytes(img);
    gsize size = 0;
    const guint8 *px = bytes ? g_bytes_get_data(bytes, &size) : NULL;
    if (!px || w <= 0 || h <= 0 || w > 256 || h > 256 || size < (gsize)stride * (h - 1) + (gsize)w * 4)
        return;
    guint8 *out = g_malloc((gsize)w * h * 4);
    for (int y = 0; y < h; y++) {
        for (int x = 0; x < w; x++) {
            const guint8 *p = px + (gsize)y * stride + (gsize)x * 4;
            guint8 *o = out + ((gsize)y * w + x) * 4;
            guint a = p[3];
            if (a == 0) {
                o[0] = o[1] = o[2] = o[3] = 0;
                continue;
            }
            o[0] = (guint8)MIN(255u, p[2] * 255u / a);
            o[1] = (guint8)MIN(255u, p[1] * 255u / a);
            o[2] = (guint8)MIN(255u, p[0] * 255u / a);
            o[3] = (guint8)a;
        }
    }
    callbacks.icon(id, w, h, out);
    g_free(out);
}

static void got_icons(GObject *source, GAsyncResult *result, gpointer data)
{
    WebKitImageList *list = webkit_favicon_database_get_page_icons_finish(WEBKIT_FAVICON_DATABASE(source), result, NULL);
    if (!list)
        return;
    /* The smallest at least 32 px wide, else the largest. */
    WebKitImage *best = NULL;
    int bw = 0;
    for (gsize i = 0; i < webkit_image_list_get_length(list); i++) {
        WebKitImage *img = webkit_image_list_get(list, i);
        int w = webkit_image_get_width(img);
        if (w > 256)
            continue;
        if (!best || (bw < 32 ? w > bw : (w >= 32 && w < bw))) {
            best = img;
            bw = w;
        }
    }
    if (best && callbacks.icon) {
        uint64_t id = (uint64_t)(uintptr_t)data;
        /* Only if the tab is still there. */
        for (guint i = 0; i < views->len; i++) {
            if (web_id(g_ptr_array_index(views, i)) == id) {
                send_icon(id, best);
                break;
            }
        }
    }
    webkit_image_list_unref(list);
}

static WebKitFaviconDatabase *favicons(WebKitWebView *web)
{
    WebKitNetworkSession *s = webkit_web_view_get_network_session(web);
    WebKitWebsiteDataManager *m = s ? webkit_network_session_get_website_data_manager(s) : NULL;
    return m ? webkit_website_data_manager_get_favicon_database(m) : NULL;
}

void kalpa_web_fetch_icon(WebKitWebView *web)
{
    const char *uri = webkit_web_view_get_uri(web);
    WebKitFaviconDatabase *db = favicons(web);
    if (!uri || !db)
        return;
    g_object_set_data(G_OBJECT(web), ICON_KEY, GINT_TO_POINTER(1));
    webkit_favicon_database_get_page_icons(db, uri, NULL, got_icons, (gpointer)(uintptr_t)web_id(web));
}

/* An icon arrived after the page loaded: send it if the tab still waits. */
static void on_page_icons(WebKitWebView *web, GParamSpec *p, gpointer data)
{
    (void)p;
    const char *uri = webkit_web_view_get_uri(web);
    WebKitFaviconDatabase *db = favicons(web);
    if (!uri || !db || !g_object_get_data(G_OBJECT(web), ICON_KEY) || !webkit_web_view_get_page_icons(web))
        return;
    g_object_set_data(G_OBJECT(web), ICON_KEY, NULL);
    webkit_favicon_database_get_page_icons(db, uri, NULL, got_icons, data);
}

/* ------------------------------------------------------------------ kalpa:// */

static void on_kalpa_scheme(WebKitURISchemeRequest *request, gpointer data)
{
    (void)data;
    WebKitWebView *web = webkit_uri_scheme_request_get_web_view(request);
    if (!callbacks.scheme || !web) {
        GError *e = g_error_new_literal(G_IO_ERROR, G_IO_ERROR_NOT_FOUND, "No such page");
        webkit_uri_scheme_request_finish_error(request, e);
        g_error_free(e);
        return;
    }
    g_object_ref(request);
    callbacks.scheme(web_id(web), request, webkit_uri_scheme_request_get_uri(request));
}

void kalpa_scheme_finish(void *req, const char *data, uint64_t length, const char *content_type)
{
    WebKitURISchemeRequest *request = req;
    GBytes *bytes = g_bytes_new(data, length);
    GInputStream *stream = g_memory_input_stream_new_from_bytes(bytes);
    webkit_uri_scheme_request_finish(request, stream, (gint64)length, content_type);
    g_object_unref(stream);
    g_bytes_unref(bytes);
    g_object_unref(request);
}

/* ------------------------------------------------------------------ blocking, data */

static void filter_ready(WebKitUserContentFilter *f)
{
    if (!f)
        return;
    /* A list asked for before the one now wanted: not used. */
    if (!filter_id || g_strcmp0(webkit_user_content_filter_get_identifier(f), filter_id) != 0) {
        webkit_user_content_filter_unref(f);
        return;
    }
    if (filter)
        webkit_user_content_filter_unref(filter);
    filter = f;
    for (guint i = 0; i < views->len; i++)
        apply_filter(webkit_web_view_get_user_content_manager(g_ptr_array_index(views, i)));
}

static void filter_ids(GObject *store, GAsyncResult *result, gpointer data)
{
    (void)data;
    gchar **ids = webkit_user_content_filter_store_fetch_identifiers_finish(WEBKIT_USER_CONTENT_FILTER_STORE(store), result);
    for (gchar **i = ids; i && *i; i++)
        if (g_str_has_prefix(*i, "kalpa-blocklist-") && g_strcmp0(*i, filter_id) != 0)
            webkit_user_content_filter_store_remove(WEBKIT_USER_CONTENT_FILTER_STORE(store), *i, NULL, NULL, NULL);
    g_strfreev(ids);
}

/* `data`: the list's id. */
static void filter_saved(GObject *store, GAsyncResult *result, gpointer data)
{
    GError *err = NULL;
    WebKitUserContentFilter *f = webkit_user_content_filter_store_save_finish(WEBKIT_USER_CONTENT_FILTER_STORE(store), result, &err);
    if (!f) {
        g_warning("kalpa-browser: the blocking rules did not compile: %s", err ? err->message : "?");
        /* Not pending any more: the pages keep the rules they have. */
        if (g_strcmp0(data, filter_id) == 0)
            g_clear_pointer(&filter_id, g_free);
    }
    g_free(data);
    g_clear_error(&err);
    filter_ready(f);
    /* The lists compiled for earlier rules go. */
    if (f)
        webkit_user_content_filter_store_fetch_identifiers(WEBKIT_USER_CONTENT_FILTER_STORE(store), NULL, filter_ids, NULL);
}

typedef struct {
    char *id;
    GBytes *json;
} FilterSource;

static void filter_loaded(GObject *store, GAsyncResult *result, gpointer data)
{
    FilterSource *src = data;
    WebKitUserContentFilter *f = webkit_user_content_filter_store_load_finish(WEBKIT_USER_CONTENT_FILTER_STORE(store), result, NULL);
    if (f)
        filter_ready(f);
    else /* Not compiled yet (or a new version): compile it now. */
        webkit_user_content_filter_store_save(WEBKIT_USER_CONTENT_FILTER_STORE(store), src->id, src->json, NULL, filter_saved, g_strdup(src->id));
    g_free(src->id);
    g_bytes_unref(src->json);
    g_free(src);
}

/* The rules for trackers and ads (blocklist.rs), `version` naming them:
 * the same version is looked up, compiled once and kept by WebKit; a new
 * one replaces the old once it's ready. Not enabled: no rules. */
void kalpa_set_content_filter(const char *json, const char *version, int enabled)
{
    filter_enabled = enabled && json;
    char *id = g_strdup_printf("kalpa-blocklist-%s", version ? version : "1");
    if (!filter_enabled || (filter_id && strcmp(filter_id, id) == 0)) {
        g_free(id);
        for (guint i = 0; i < views->len; i++)
            apply_filter(webkit_web_view_get_user_content_manager(g_ptr_array_index(views, i)));
        return;
    }
    g_free(filter_id);
    filter_id = id;
    FilterSource *src = g_new0(FilterSource, 1);
    src->id = g_strdup(id);
    src->json = g_bytes_new(json, strlen(json));
    webkit_user_content_filter_store_load(filter_store, src->id, NULL, filter_loaded, src);
}

int kalpa_content_filter_pending(void)
{
    return filter_enabled && filter_id && (!filter || g_strcmp0(webkit_user_content_filter_get_identifier(filter), filter_id) != 0);
}

void kalpa_clear_data(int cookies, int cache)
{
    WebKitWebsiteDataTypes types = 0;
    if (cookies)
        types |= WEBKIT_WEBSITE_DATA_COOKIES | WEBKIT_WEBSITE_DATA_SESSION_STORAGE | WEBKIT_WEBSITE_DATA_LOCAL_STORAGE
            | WEBKIT_WEBSITE_DATA_INDEXEDDB_DATABASES | WEBKIT_WEBSITE_DATA_SERVICE_WORKER_REGISTRATIONS | WEBKIT_WEBSITE_DATA_DOM_CACHE
            | WEBKIT_WEBSITE_DATA_HSTS_CACHE | WEBKIT_WEBSITE_DATA_ITP;
    if (cache)
        types |= WEBKIT_WEBSITE_DATA_MEMORY_CACHE | WEBKIT_WEBSITE_DATA_DISK_CACHE | WEBKIT_WEBSITE_DATA_OFFLINE_APPLICATION_CACHE;
    if (types)
        webkit_website_data_manager_clear(webkit_network_session_get_website_data_manager(session), types, 0, NULL, NULL, NULL);
}

/* One site's cookies and everything else it keeps: the records are one
 * registrable domain each ("google.com"), in each session. The page is
 * reloaded once they're all gone, so it can't send the old cookies again. */
typedef struct {
    char *domain;
    WebKitWebView *reload;
    int pending;
} SiteClear;

static void site_clear_done(SiteClear *c)
{
    if (--c->pending > 0)
        return;
    if (c->reload) {
        webkit_web_view_reload(c->reload);
        g_object_unref(c->reload);
    }
    g_free(c->domain);
    g_free(c);
}

static void site_data_removed(GObject *source, GAsyncResult *res, gpointer user)
{
    webkit_website_data_manager_remove_finish(WEBKIT_WEBSITE_DATA_MANAGER(source), res, NULL);
    site_clear_done(user);
}

static void site_data_found(GObject *source, GAsyncResult *res, gpointer user)
{
    WebKitWebsiteDataManager *m = WEBKIT_WEBSITE_DATA_MANAGER(source);
    SiteClear *c = user;
    GList *all = webkit_website_data_manager_fetch_finish(m, res, NULL);
    GList *mine = NULL;
    for (GList *l = all; l; l = l->next)
        if (g_strcmp0(webkit_website_data_get_name(l->data), c->domain) == 0)
            mine = g_list_prepend(mine, l->data);
    if (mine)
        webkit_website_data_manager_remove(m, WEBKIT_WEBSITE_DATA_ALL, mine, NULL, site_data_removed, c);
    else
        site_clear_done(c);
    g_list_free(mine);
    g_list_free_full(all, (GDestroyNotify)webkit_website_data_unref);
}

void kalpa_clear_site_data(const char *domain, WebKitWebView *reload)
{
    SiteClear *c = g_new0(SiteClear, 1);
    c->domain = g_strdup(domain);
    c->reload = reload ? g_object_ref(reload) : NULL;
    c->pending = 1;
    WebKitNetworkSession *all[] = { session, private_session };
    for (guint i = 0; i < G_N_ELEMENTS(all); i++)
        if (all[i]) {
            c->pending++;
            webkit_website_data_manager_fetch(webkit_network_session_get_website_data_manager(all[i]), WEBKIT_WEBSITE_DATA_ALL, NULL,
                site_data_found, c);
        }
    site_clear_done(c);
}

void kalpa_clipboard_set_text(const char *text)
{
    WPEClipboard *c = wpe_display_get_clipboard(display);
    if (!c || !text)
        return;
    WPEClipboardContent *content = wpe_clipboard_content_new();
    wpe_clipboard_content_set_text(content, text);
    clipboard_from_outside = TRUE;
    wpe_clipboard_set_content(c, content);
    clipboard_from_outside = FALSE;
    wpe_clipboard_content_unref(content);
}

/* ------------------------------------------------------------------ set-up */

/* Third-party cookies off, tracking prevention on (CLAUDE.md: private by
 * default); downloads come to us. */
static void setup_session(WebKitNetworkSession *s)
{
    webkit_cookie_manager_set_accept_policy(webkit_network_session_get_cookie_manager(s), WEBKIT_COOKIE_POLICY_ACCEPT_NO_THIRD_PARTY);
    webkit_network_session_set_itp_enabled(s, TRUE);
    g_signal_connect(s, "download-started", G_CALLBACK(on_download_started), NULL);
}

static WebKitNetworkSession *get_private_session(void)
{
    if (!private_session) {
        private_session = webkit_network_session_new_ephemeral();
        setup_session(private_session);
    }
    return private_session;
}

int kalpa_wpe_init(const KalpaCallbacks *cb, const char *data_dir, const char *cache_dir, const char *dl_dir, const char **error)
{
    callbacks = *cb;
    views = g_ptr_array_new();
    downloads = g_hash_table_new_full(g_direct_hash, g_direct_equal, NULL, g_object_unref);
    data_path = g_strdup(data_dir);
    downloads_dir = g_strdup(dl_dir);
    GError *err = NULL;
    display = WPE_DISPLAY(g_object_new(KALPA_TYPE_DISPLAY, NULL));
    if (!wpe_display_connect(display, &err)) {
        static char msg[256];
        snprintf(msg, sizeof msg, "WebKit display: %s", err ? err->message : "unknown error");
        g_clear_error(&err);
        *error = msg;
        return -1;
    }
    /* Ours is the display WebKit uses for every view. */
    wpe_display_set_primary(display);

    session = webkit_network_session_new(data_dir, cache_dir);
    setup_session(session);
    WebKitWebsiteDataManager *data = webkit_network_session_get_website_data_manager(session);
    webkit_website_data_manager_set_favicons_enabled(data, TRUE);

    /* The browser's own pages: kalpa://newtab, history, settings, ... Only
     * the browser's pages may show them (not a site in a frame or link). */
    WebKitWebContext *ctx = webkit_web_context_get_default();
    webkit_web_context_register_uri_scheme(ctx, "kalpa", on_kalpa_scheme, NULL, NULL);
    WebKitSecurityManager *sm = webkit_web_context_get_security_manager(ctx);
    webkit_security_manager_register_uri_scheme_as_secure(sm, "kalpa");
    webkit_security_manager_register_uri_scheme_as_display_isolated(sm, "kalpa");

    char *filters = g_build_filename(data_dir, "content-filters", NULL);
    filter_store = webkit_user_content_filter_store_new(filters);
    g_free(filters);

    settings = webkit_settings_new();
    webkit_settings_set_enable_developer_extras(settings, FALSE);
    webkit_settings_set_enable_smooth_scrolling(settings, TRUE);
    webkit_settings_set_enable_fullscreen(settings, TRUE);
    // Media through GStreamer (ADR-0027): video and audio, Media Source
    // (YouTube and most streaming sites), Web Audio, and camera and
    // microphone, which each site still has to ask for (on_permission).
    webkit_settings_set_enable_media(settings, TRUE);
    webkit_settings_set_enable_mediasource(settings, TRUE);
    webkit_settings_set_enable_webaudio(settings, TRUE);
    webkit_settings_set_enable_media_capabilities(settings, TRUE);
    webkit_settings_set_enable_media_stream(settings, TRUE);
    webkit_settings_set_media_playback_requires_user_gesture(settings, FALSE);
    webkit_settings_set_javascript_can_open_windows_automatically(settings, FALSE);
    webkit_settings_set_default_font_family(settings, "Inter Variable");
    webkit_settings_set_sans_serif_font_family(settings, "Inter Variable");
    webkit_settings_set_monospace_font_family(settings, "JetBrains Mono");
    webkit_settings_set_serif_font_family(settings, "Fraunces");
    webkit_settings_set_user_agent_with_application_details(settings, "KalpaBrowser", "0.2");
    /* "Linux aarch64" is what smart TVs send: YouTube took Kalpa for a Hisense
     * TV. arm64 is the same processor's other name, and reads as a computer. */
    char **ua = g_strsplit(webkit_settings_get_user_agent(settings), "Linux aarch64", 2);
    char *desktop = g_strjoinv("Linux arm64", ua);
    webkit_settings_set_user_agent(settings, desktop);
    g_free(desktop);
    g_strfreev(ua);
    // For developers: pages' console messages on standard output.
    if (developer_log())
        webkit_settings_set_enable_write_console_messages_to_stdout(settings, TRUE);
    return 0;
}

WebKitWebView *kalpa_web_new(uint64_t id, int is_private)
{
    WebKitUserContentManager *m = new_content_manager();
    WebKitWebView *web = WEBKIT_WEB_VIEW(g_object_new(WEBKIT_TYPE_WEB_VIEW,
        "display", display,
        "network-session", is_private ? get_private_session() : session,
        "settings", settings,
        "user-content-manager", m,
        NULL));
    g_object_unref(m);
    setup_view(web, id);
    return web;
}

void kalpa_web_destroy(WebKitWebView *web)
{
    g_ptr_array_remove(views, web);
    WebKitUserContentManager *m = webkit_web_view_get_user_content_manager(web);
    if (m && g_object_get_data(G_OBJECT(m), WEB_KEY) == web) {
        /* Shared with a window it opened: hand it to that one. */
        WebKitWebView *other = NULL;
        for (guint i = 0; i < views->len && !other; i++)
            if (webkit_web_view_get_user_content_manager(g_ptr_array_index(views, i)) == m)
                other = g_ptr_array_index(views, i);
        g_object_set_data(G_OBJECT(m), WEB_KEY, other);
    }
    g_signal_handlers_disconnect_by_data(webkit_web_view_get_back_forward_list(web), web);
    gpointer data = g_object_get_data(G_OBJECT(web), ID_KEY);
    g_signal_handlers_disconnect_by_data(webkit_web_view_get_find_controller(web), data);
    g_signal_handlers_disconnect_by_data(web, data);
    g_object_unref(web);
}

void kalpa_web_load(WebKitWebView *web, const char *uri) { webkit_web_view_load_uri(web, uri); }

/* With a real address, the page stands in for it (an error page): the
 * address and history stay the site's. */
void kalpa_web_load_html(WebKitWebView *web, const char *html, const char *base)
{
    if (base && *base && strcmp(base, "about:blank") != 0)
        webkit_web_view_load_alternate_html(web, html, base, base);
    else
        webkit_web_view_load_html(web, html, base);
}

void kalpa_web_back(WebKitWebView *web) { webkit_web_view_go_back(web); }
void kalpa_web_forward(WebKitWebView *web) { webkit_web_view_go_forward(web); }

void kalpa_web_reload(WebKitWebView *web, int bypass_cache)
{
    if (bypass_cache)
        webkit_web_view_reload_bypass_cache(web);
    else
        webkit_web_view_reload(web);
}

void kalpa_web_stop(WebKitWebView *web) { webkit_web_view_stop_loading(web); }
void kalpa_web_set_zoom(WebKitWebView *web, double zoom) { webkit_web_view_set_zoom_level(web, zoom); }
double kalpa_web_get_zoom(WebKitWebView *web) { return webkit_web_view_get_zoom_level(web); }

void kalpa_web_find(WebKitWebView *web, const char *text, int backwards)
{
    WebKitFindController *fc = webkit_web_view_get_find_controller(web);
    const char *last = g_object_get_data(G_OBJECT(web), FIND_KEY);
    if (last && strcmp(last, text) == 0) {
        if (backwards)
            webkit_find_controller_search_previous(fc);
        else
            webkit_find_controller_search_next(fc);
        return;
    }
    g_object_set_data_full(G_OBJECT(web), FIND_KEY, g_strdup(text), g_free);
    guint32 options = WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE | WEBKIT_FIND_OPTIONS_WRAP_AROUND;
    if (backwards)
        options |= WEBKIT_FIND_OPTIONS_BACKWARDS;
    webkit_find_controller_search(fc, text, options, 1000);
}

void kalpa_web_find_clear(WebKitWebView *web)
{
    webkit_find_controller_search_finish(webkit_web_view_get_find_controller(web));
    g_object_set_data(G_OBJECT(web), FIND_KEY, NULL);
}

void kalpa_web_eval(WebKitWebView *web, const char *script)
{
    webkit_web_view_evaluate_javascript(web, script, -1, NULL, NULL, NULL, NULL, NULL);
}

void kalpa_web_editing(WebKitWebView *web, const char *command)
{
    webkit_web_view_execute_editing_command(web, command);
}

void kalpa_web_fullscreen_done(WebKitWebView *web, int on)
{
    WPEToplevel *toplevel = wpe_view_get_toplevel(webkit_web_view_get_wpe_view(web));
    if (!toplevel)
        return;
    WPEToplevelState state = wpe_toplevel_get_state(toplevel);
    state = on ? (state | WPE_TOPLEVEL_STATE_FULLSCREEN) : (state & ~WPE_TOPLEVEL_STATE_FULLSCREEN);
    wpe_toplevel_state_changed(toplevel, state);
}

void kalpa_web_resize(WebKitWebView *web, int width, int height, double scale)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    WPEToplevel *toplevel = wpe_view_get_toplevel(view);
    if (toplevel) {
        if (wpe_toplevel_get_scale(toplevel) != scale)
            wpe_toplevel_scale_changed(toplevel, scale);
        wpe_toplevel_resized(toplevel, width, height);
    }
    if (wpe_view_get_width(view) != width || wpe_view_get_height(view) != height)
        wpe_view_resized(view, width, height);
    if (!wpe_view_get_mapped(view))
        wpe_view_map(view);
}

static void screens_changed(void)
{
    for (guint i = 0; views && i < views->len; i++) {
        WPEToplevel *toplevel = wpe_view_get_toplevel(webkit_web_view_get_wpe_view(g_ptr_array_index(views, i)));
        if (toplevel)
            wpe_toplevel_screen_changed(toplevel);
    }
}

void kalpa_screen_set(uint32_t output, int x, int y, int width, int height, int width_mm, int height_mm, double scale, int refresh)
{
    static guint last_id;
    int i = screen_index(output);
    WPEScreen *old = i < 0 ? NULL : g_ptr_array_index(screens, i);
    if (old && wpe_screen_get_x(old) == x && wpe_screen_get_y(old) == y && wpe_screen_get_width(old) == width
        && wpe_screen_get_height(old) == height && wpe_screen_get_scale(old) == scale && wpe_screen_get_refresh_rate(old) == refresh)
        return;
    /* WebKit reads a screen once, when it is added: a changed one is a new
     * one in the old one's place. */
    WPEScreen *screen = WPE_SCREEN(g_object_new(KALPA_TYPE_SCREEN, "id", ++last_id, NULL));
    KALPA_SCREEN(screen)->output = output;
    wpe_screen_set_position(screen, x, y);
    wpe_screen_set_size(screen, width, height);
    wpe_screen_set_physical_size(screen, width_mm, height_mm);
    wpe_screen_set_scale(screen, scale);
    wpe_screen_set_refresh_rate(screen, refresh);
    if (!screens)
        screens = g_ptr_array_new();
    if (old)
        screens->pdata[i] = screen;
    else
        g_ptr_array_add(screens, screen);
    wpe_display_screen_added(display, screen);
    screens_changed();
    if (old) {
        wpe_display_screen_removed(display, old);
        g_object_unref(old);
    }
}

void kalpa_screen_removed(uint32_t output)
{
    int i = screen_index(output);
    if (i < 0)
        return;
    WPEScreen *screen = g_ptr_array_remove_index(screens, (guint)i);
    screens_changed();
    wpe_display_screen_removed(display, screen);
    g_object_unref(screen);
}

void kalpa_input_devices(int mouse, int keyboard)
{
    /* Pages ask: without this they are told there is no mouse, and hover
     * menus and the like may not work. */
    wpe_display_set_available_input_devices(display,
        (mouse ? WPE_AVAILABLE_INPUT_DEVICE_MOUSE : 0) | (keyboard ? WPE_AVAILABLE_INPUT_DEVICE_KEYBOARD : 0));
}

void kalpa_web_set_output(WebKitWebView *web, uint32_t output)
{
    WPEToplevel *toplevel = wpe_view_get_toplevel(webkit_web_view_get_wpe_view(web));
    if (!toplevel || KALPA_TOPLEVEL(toplevel)->output == output)
        return;
    KALPA_TOPLEVEL(toplevel)->output = output;
    wpe_toplevel_screen_changed(toplevel);
}

void kalpa_web_set_visible(WebKitWebView *web, int visible)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    wpe_view_set_visible(view, visible);
    if (visible && !wpe_view_get_mapped(view))
        wpe_view_map(view);
}

void kalpa_web_focus(WebKitWebView *web, int focused)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    WPEToplevel *toplevel = wpe_view_get_toplevel(view);
    if (toplevel) {
        /* Keeps full screen as it is. */
        WPEToplevelState state = wpe_toplevel_get_state(toplevel) & ~WPE_TOPLEVEL_STATE_ACTIVE;
        wpe_toplevel_state_changed(toplevel, focused ? (state | WPE_TOPLEVEL_STATE_ACTIVE) : state);
    }
    if (focused && !wpe_view_get_has_focus(view))
        wpe_view_focus_in(view);
    else if (!focused && wpe_view_get_has_focus(view))
        wpe_view_focus_out(view);
}

void kalpa_web_pointer(WebKitWebView *web, int kind, uint32_t time, double x, double y, unsigned button, unsigned modifiers)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    WPEEvent *event = NULL;
    switch (kind) {
    case KALPA_POINTER_MOVE:
        event = wpe_event_pointer_move_new(WPE_EVENT_POINTER_MOVE, view, WPE_INPUT_SOURCE_MOUSE, time, (WPEModifiers)modifiers, x, y, 0, 0);
        break;
    case KALPA_POINTER_ENTER:
        event = wpe_event_pointer_move_new(WPE_EVENT_POINTER_ENTER, view, WPE_INPUT_SOURCE_MOUSE, time, (WPEModifiers)modifiers, x, y, 0, 0);
        break;
    case KALPA_POINTER_LEAVE:
        event = wpe_event_pointer_move_new(WPE_EVENT_POINTER_LEAVE, view, WPE_INPUT_SOURCE_MOUSE, time, (WPEModifiers)modifiers, x, y, 0, 0);
        break;
    case KALPA_POINTER_DOWN:
    case KALPA_POINTER_UP: {
        WPEEventType type = kind == KALPA_POINTER_DOWN ? WPE_EVENT_POINTER_DOWN : WPE_EVENT_POINTER_UP;
        /* Double and triple clicks: WebKit counts presses close in time and place. */
        guint count = kind == KALPA_POINTER_DOWN ? wpe_view_compute_press_count(view, x, y, button, time) : 0;
        event = wpe_event_pointer_button_new(type, view, WPE_INPUT_SOURCE_MOUSE, time, (WPEModifiers)modifiers, button, x, y, count);
        break;
    }
    default:
        return;
    }
    wpe_view_event(view, event);
    wpe_event_unref(event);
}

void kalpa_web_scroll(WebKitWebView *web, uint32_t time, double dx, double dy, int precise, int stop, double x, double y, unsigned modifiers)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    WPEEvent *event = wpe_event_scroll_new(view, precise ? WPE_INPUT_SOURCE_TOUCHPAD : WPE_INPUT_SOURCE_MOUSE, time,
        (WPEModifiers)modifiers, dx, dy, precise, stop, x, y);
    wpe_view_event(view, event);
    wpe_event_unref(event);
}

void kalpa_web_key(WebKitWebView *web, int pressed, uint32_t time, unsigned keycode, unsigned keyval, unsigned modifiers)
{
    WPEView *view = webkit_web_view_get_wpe_view(web);
    WPEEvent *event = wpe_event_keyboard_new(pressed ? WPE_EVENT_KEYBOARD_KEY_DOWN : WPE_EVENT_KEYBOARD_KEY_UP, view,
        WPE_INPUT_SOURCE_KEYBOARD, time, (WPEModifiers)modifiers, keycode, keyval);
    wpe_view_event(view, event);
    wpe_event_unref(event);
}

void kalpa_keymap_update(int fd, unsigned size)
{
    if (!keymap)
        keymap = wpe_keymap_xkb_new();
    /* format 1: WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 */
    wpe_keymap_xkb_update(WPE_KEYMAP_XKB(keymap), 1, fd, size);
}

void kalpa_keymap_update_mask(uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group)
{
    if (!keymap)
        return;
    struct xkb_state *state = wpe_keymap_xkb_get_xkb_state(WPE_KEYMAP_XKB(keymap));
    if (state)
        xkb_state_update_mask(state, depressed, latched, locked, 0, 0, group);
}

void kalpa_buffer_rendered(WebKitWebView *web, WPEBuffer *buffer)
{
    wpe_view_buffer_rendered(webkit_web_view_get_wpe_view(web), buffer);
}

void kalpa_buffer_released(WebKitWebView *web, WPEBuffer *buffer)
{
    wpe_view_buffer_released(webkit_web_view_get_wpe_view(web), buffer);
}

int kalpa_buffer_info(WPEBuffer *buffer, KalpaBufferInfo *info)
{
    memset(info, 0, sizeof *info);
    info->width = wpe_buffer_get_width(buffer);
    info->height = wpe_buffer_get_height(buffer);
    if (WPE_IS_BUFFER_SHM(buffer)) {
        WPEBufferSHM *shm = WPE_BUFFER_SHM(buffer);
        GBytes *bytes = wpe_buffer_shm_get_data(shm);
        gsize size = 0;
        info->kind = KALPA_BUFFER_SHM;
        info->data = g_bytes_get_data(bytes, &size);
        info->size = size;
        info->stride = wpe_buffer_shm_get_stride(shm);
        return 0;
    }
    if (WPE_IS_BUFFER_DMA_BUF(buffer)) {
        WPEBufferDMABuf *dma = WPE_BUFFER_DMA_BUF(buffer);
        info->kind = KALPA_BUFFER_DMABUF;
        info->format = wpe_buffer_dma_buf_get_format(dma);
        info->n_planes = wpe_buffer_dma_buf_get_n_planes(dma);
        if (info->n_planes > 4)
            return -1;
        for (guint i = 0; i < info->n_planes; i++) {
            info->fds[i] = wpe_buffer_dma_buf_get_fd(dma, i);
            info->offsets[i] = wpe_buffer_dma_buf_get_offset(dma, i);
            info->strides[i] = wpe_buffer_dma_buf_get_stride(dma, i);
        }
        info->modifier = wpe_buffer_dma_buf_get_modifier(dma);
        return 0;
    }
    return -1;
}

/* ------------------------------------------------------------------ main loop */

typedef struct {
    KalpaLoopFn fn;
    void *data;
} Thunk;

static Thunk *thunk(KalpaLoopFn fn, void *data)
{
    Thunk *t = g_new(Thunk, 1);
    t->fn = fn;
    t->data = data;
    return t;
}

static gboolean run_once(gpointer p)
{
    Thunk *t = p;
    t->fn(t->data);
    return G_SOURCE_REMOVE;
}

static gboolean run_on_fd(gint fd, GIOCondition condition, gpointer p)
{
    (void)fd;
    (void)condition;
    Thunk *t = p;
    t->fn(t->data);
    return G_SOURCE_CONTINUE;
}

unsigned kalpa_loop_watch_fd(int fd, KalpaLoopFn fn, void *data)
{
    return g_unix_fd_add_full(G_PRIORITY_DEFAULT, fd, G_IO_IN | G_IO_ERR | G_IO_HUP, run_on_fd, thunk(fn, data), g_free);
}

unsigned kalpa_loop_idle(KalpaLoopFn fn, void *data)
{
    return g_idle_add_full(G_PRIORITY_DEFAULT, run_once, thunk(fn, data), g_free);
}

unsigned kalpa_loop_timeout(unsigned ms, KalpaLoopFn fn, void *data)
{
    return g_timeout_add_full(G_PRIORITY_DEFAULT, ms, run_once, thunk(fn, data), g_free);
}

void kalpa_loop_cancel(unsigned id)
{
    if (id)
        g_source_remove(id);
}

static GMainLoop *main_loop;

void kalpa_loop_run(void)
{
    if (!main_loop)
        main_loop = g_main_loop_new(NULL, FALSE);
    g_main_loop_run(main_loop);
}

void kalpa_loop_quit(void)
{
    if (main_loop)
        g_main_loop_quit(main_loop);
}
