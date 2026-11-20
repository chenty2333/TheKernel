/* A single-display peer for the actual SHM submission, focus and startup code.
 * This compositor will not send keyboard.enter to an uncommitted surface. */
#include <assert.h>
#include <errno.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

enum { WIDTH = 10, HEIGHT = 10, BUFFER_COUNT = 3 };
struct wl_display { int unused; };
struct wl_surface { int unused; };
struct wl_buffer { int unused; };
struct wl_callback { int unused; };
struct wl_callback_listener { void (*done)(void *, struct wl_callback *, uint32_t); };
struct wl_keyboard { int unused; };
struct wl_pointer { int unused; };
struct wl_array { int unused; };
typedef int32_t wl_fixed_t;

struct app {
    struct wl_display *display;
    struct wl_surface *surface;
    struct wl_buffer *buffer, *buffers[BUFFER_COUNT];
    struct wl_keyboard *keyboard;
    struct wl_pointer *pointer;
    uint32_t *pixels, *buffer_pixels[BUFFER_COUNT];
    int buffer_busy[BUFFER_COUNT];
    unsigned int next_buffer;
    int benchmark, failed, done, input_armed, input_pending, frame_has_input;
    int keyboard_focused;
    int pointer_priming, pointer_prime_sent, pointer_focused, pointer_prime_seen;
    int pointer_prime_flushed;
    struct wl_callback *pointer_prime_sync;
    uint32_t input_sequence, frame_input_sequence, benchmark_accent;
    uint64_t frame_input_ns, input_ns;
    const char *checkpoint;
};

static struct wl_display display;
static struct wl_surface surface, unrelated;
static struct wl_buffer buffers[BUFFER_COUNT];
static struct wl_callback callback, sync_callback;
static struct wl_keyboard keyboard;
static struct wl_pointer pointer;
static uint32_t pixels[BUFFER_COUNT][WIDTH * HEIGHT];
static struct app client;
static int attached, mapped, reader_prepared, focus_sent, focus_mode;
static int motion_sent, motion_mode, sync_sent, sync_done, lose_focus, stall_sync;
static const struct wl_callback_listener *sync_listener;

static uint64_t monotonic_ns(void) { return UINT64_C(1000000000); }
static void fail(const char *reason) { fprintf(stderr, "%s\n", reason); }
static void paint(struct app *a, uint32_t accent) { a->pixels[0] = accent; }
static const struct wl_callback_listener frame_listener = {0};

static void wl_surface_attach(struct wl_surface *s, struct wl_buffer *buffer, int x, int y)
{ assert(s == &surface && buffer && x == 0 && y == 0); attached = 1; }
static void wl_surface_damage_buffer(struct wl_surface *s, int x, int y, int width, int height)
{ assert(s == &surface && x == 0 && y == 0 && width == WIDTH && height == HEIGHT / 10); }
static struct wl_callback *wl_surface_frame(struct wl_surface *s)
{
    assert(s == &surface && mapped && client.keyboard_focused && client.input_armed);
    assert(!client.input_pending && !client.frame_has_input);
    assert(!client.pointer_priming || (client.pointer_focused && sync_done));
    puts("timed callback");
    return &callback;
}
static int wl_callback_add_listener(struct wl_callback *c, const struct wl_callback_listener *listener, void *data)
{
    assert(data == &client);
    if (c == &callback) assert(listener == &frame_listener);
    else { assert(c == &sync_callback && listener->done); sync_listener = listener; }
    return 0;
}
static struct wl_callback *wl_display_sync(struct wl_display *d)
{
    assert(d == &display && motion_sent && !sync_sent && !client.input_armed);
    sync_sent = 1;
    return &sync_callback;
}
static void wl_callback_destroy(struct wl_callback *c) { assert(c == &sync_callback); }
static void wl_surface_commit(struct wl_surface *s)
{
    assert(s == &surface && attached);
    if (!mapped) { assert(!client.input_armed); puts("map commit"); }
    mapped = 1;
    attached = 0;
}
static int wl_display_dispatch_pending(struct wl_display *d) { assert(d == &display); return 0; }
static int wl_display_prepare_read(struct wl_display *d)
{ assert(d == &display && !reader_prepared); reader_prepared = 1; return 0; }
static void wl_display_cancel_read(struct wl_display *d)
{ assert(d == &display && reader_prepared); reader_prepared = 0; }
static int wl_display_flush(struct wl_display *d) { assert(d == &display); return 0; }
static int wl_display_get_fd(struct wl_display *d) { assert(d == &display); return 7; }
static int wl_display_get_error(struct wl_display *d) { assert(d == &display); return 0; }
static void keyboard_enter(void *, struct wl_keyboard *, uint32_t, struct wl_surface *, struct wl_array *);
static void keyboard_leave(void *, struct wl_keyboard *, uint32_t, struct wl_surface *);
static void pointer_enter(void *, struct wl_pointer *, uint32_t, struct wl_surface *, wl_fixed_t, wl_fixed_t);
static void pointer_leave(void *, struct wl_pointer *, uint32_t, struct wl_surface *);
static void pointer_motion(void *, struct wl_pointer *, uint32_t, wl_fixed_t, wl_fixed_t);
static int wl_display_read_events(struct wl_display *d)
{
    assert(mapped && !client.input_armed);
    wl_display_cancel_read(d);
    if (!focus_sent) {
        focus_sent = 1;
        if (!client.pointer_priming) client.pointer = &pointer;
        client.keyboard = &keyboard;
        puts("focus event");
        keyboard_enter(&client, &keyboard, 1, focus_mode == 2 ? &unrelated : &surface, NULL);
    } else if (!motion_sent) {
        assert(client.pointer_prime_sent && !client.pointer);
        motion_sent = 1;
        /* Weston binds pointer to the seat only after QMP actually moves it. */
        client.pointer = &pointer;
        puts("pointer event");
        pointer_enter(&client, &pointer, 1, motion_mode == 2 ? &unrelated : &surface, 5, 5);
        pointer_motion(&client, &pointer, 1, 5, 5);
    } else {
        assert(sync_sent && !sync_done && sync_listener);
        if (lose_focus) {
            pointer_leave(&client, &pointer, 2, &surface);
            keyboard_leave(&client, &keyboard, 2, &surface);
        } else {
            pointer_motion(&client, &pointer, 2, 6, 5);
        }
        sync_done = 1;
        sync_listener->done(&client, &sync_callback, 1);
        puts("pointer sync done");
    }
    return 0;
}
static int peer_poll(struct pollfd *fd, nfds_t count, int timeout)
{
    assert(reader_prepared && count == 1 && fd->fd == 7 && timeout > 0 && fd->events == POLLIN);
    if (!mapped || (!focus_sent && !focus_mode) ||
        (focus_sent && !(client.pointer_prime_sent && !motion_sent && motion_mode) &&
                       !(sync_sent && !sync_done && !stall_sync)))
        return 0;
    fd->revents = POLLIN;
    return 1;
}

#define poll peer_poll
#include "benchmark-startup-under-test.inc"
#undef poll

int main(int argc, char **argv)
{
    assert(argc == 2);
    int prime = strncmp(argv[1], "prime", 5) == 0;
    focus_mode = strcmp(argv[1], "focus") == 0 || (prime && strcmp(argv[1], "prime-no-focus") != 0)
        ? 1 : strcmp(argv[1], "unrelated") == 0 ? 2 : 0;
    motion_mode = strcmp(argv[1], "prime-no-motion") == 0 ? 0
        : strcmp(argv[1], "prime-wrong-surface") == 0 ? 2 : 1;
    lose_focus = strcmp(argv[1], "prime-lost-focus") == 0;
    stall_sync = strcmp(argv[1], "prime-sync-stalled") == 0;
    client = (struct app){ .display = &display, .surface = &surface,
                           .benchmark = 1, .pointer_priming = prime, .benchmark_accent = 0xffff0000 };
    for (unsigned int i = 0; i < BUFFER_COUNT; ++i) {
        client.buffers[i] = &buffers[i];
        client.buffer_pixels[i] = pixels[i];
    }
    int result = start_benchmark(&client);
    assert(!reader_prepared);
    return result == 0 ? 0 : 1;
}
