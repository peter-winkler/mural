/*
 * mural-runtime WebKit web extension.
 *
 * Runs inside the WebKit *web* process. Its only job is to receive the runtime's
 * audio/media data as a WebKitUserMessage (sent from the UI process via
 * webkit_web_view_send_message_to_page) and evaluate it in the page's own
 * JavaScriptCore context.
 *
 * Why this exists: driving the page from the UI process with
 * webkit_web_view_run_javascript marshals a JSCValue on the UI process's JSC
 * heap on every call. At the tens-of-calls-per-second rate the audio/media
 * injectors need, that intermittently deadlocks the GTK main thread in
 * JSC::Heap::acquireAccessSlow and freezes the wallpaper (proven by gdb). Sending
 * a user message is pure IPC (a GVariant) — it never touches the UI process's
 * JSC heap — and evaluating here happens on the web process's own VM, which is
 * exactly where normal page script runs. So there is no cross-heap marshalling
 * and no deadlock.
 */

#include <webkit2/webkit-web-extension.h>
#include <jsc/jsc.h>

#define MURAL_EVAL_MESSAGE "mural-eval"

static gboolean
on_user_message(WebKitWebPage *page, WebKitUserMessage *message, gpointer user_data)
{
    (void) user_data;
    const char *name = webkit_user_message_get_name(message);
    if (g_strcmp0(name, MURAL_EVAL_MESSAGE) != 0)
        return FALSE; /* not ours — let other handlers see it */

    GVariant *params = webkit_user_message_get_parameters(message);
    if (!params)
        return TRUE;

    const char *js = g_variant_get_string(params, NULL);
    WebKitFrame *frame = webkit_web_page_get_main_frame(page);
    if (frame && js && *js) {
        JSCContext *ctx = webkit_frame_get_js_context(frame); /* transfer full */
        if (ctx) {
            JSCValue *result = jsc_context_evaluate(ctx, js, -1); /* transfer full */
            /* Log the first eval (confirms the message path is live) and any
             * script exception; stay silent otherwise to avoid journal spam. */
            static gboolean first = TRUE;
            JSCException *exc = jsc_context_get_exception(ctx);
            if (first || exc) {
                g_printerr("[muralext] eval (%zu chars)%s%s\n",
                           strlen(js),
                           exc ? ": " : "",
                           exc ? jsc_exception_get_message(exc) : "");
                first = FALSE;
            }
            if (result)
                g_object_unref(result);
            g_object_unref(ctx);
        }
    }
    return TRUE;
}

static void
on_page_created(WebKitWebExtension *extension, WebKitWebPage *page, gpointer user_data)
{
    (void) extension;
    (void) user_data;
    g_signal_connect(page, "user-message-received", G_CALLBACK(on_user_message), NULL);
}

G_MODULE_EXPORT void
webkit_web_extension_initialize(WebKitWebExtension *extension)
{
    g_signal_connect(extension, "page-created", G_CALLBACK(on_page_created), NULL);
}
