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
struct wl_keyboard { int unused; };
struct wl_array { int unused; };

struct app {
    struct wl_display *display;
    struct wl_surface *surface;
    struct wl_buffer *buffer, *buffers[BUFFER_COUNT];
    struct wl_keyboard *keyboard;
    void *pointer;
    uint32_t *pixels, *buffer_pixels[BUFFER_COUNT];
    int buffer_busy[BUFFER_COUNT];
    unsigned int next_buffer;
    int benchmark, failed, done, input_armed, input_pending, frame_has_input;
    int keyboard_focused;
    uint32_t input_sequence, frame_input_sequence, benchmark_accent;
    uint64_t frame_input_ns, input_ns;
    const char *checkpoint;
};

static struct wl_display display;
static struct wl_surface surface, unrelated;
static struct wl_buffer buffers[BUFFER_COUNT];
static struct wl_callback callback;
static struct wl_keyboard keyboard;
static uint32_t pixels[BUFFER_COUNT][WIDTH * HEIGHT];
static struct app client;
static int attached, mapped, reader_prepared, focus_sent, focus_mode;

static uint64_t monotonic_ns(void) { return UINT64_C(1000000000); }
static void fail(const char *reason) { fprintf(stderr, "%s\n", reason); }
static void paint(struct app *a, uint32_t accent) { a->pixels[0] = accent; }
static const int frame_listener = 0;

static void wl_surface_attach(struct wl_surface *s, struct wl_buffer *buffer, int x, int y)
{ assert(s == &surface && buffer && x == 0 && y == 0); attached = 1; }
static void wl_surface_damage_buffer(struct wl_surface *s, int x, int y, int width, int height)
{ assert(s == &surface && x == 0 && y == 0 && width == WIDTH && height == HEIGHT / 10); }
static struct wl_callback *wl_surface_frame(struct wl_surface *s)
{
    assert(s == &surface && mapped && client.keyboard_focused && client.input_armed);
    puts("timed callback");
    return &callback;
}
static void wl_callback_add_listener(struct wl_callback *c, const int *listener, struct app *a)
{ assert(c == &callback && listener == &frame_listener && a == &client); }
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
static void keyboard_enter(void *, struct wl_keyboard *, uint32_t, struct wl_surface *, struct wl_array *);
static int wl_display_read_events(struct wl_display *d)
{
    assert(mapped && !focus_sent && !client.input_armed);
    wl_display_cancel_read(d);
    focus_sent = 1;
    client.pointer = &surface;
    client.keyboard = &keyboard;
    puts("focus event");
    keyboard_enter(&client, &keyboard, 1, focus_mode == 2 ? &unrelated : &surface, NULL);
    return 0;
}
static int peer_poll(struct pollfd *fd, nfds_t count, int timeout)
{
    assert(reader_prepared && count == 1 && fd->fd == 7 && timeout > 0 && fd->events == POLLIN);
    if (!mapped || !focus_mode || focus_sent)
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
    focus_mode = strcmp(argv[1], "focus") == 0 ? 1 : strcmp(argv[1], "unrelated") == 0 ? 2 : 0;
    client = (struct app){ .display = &display, .surface = &surface,
                           .benchmark = 1, .benchmark_accent = 0xffff0000 };
    for (unsigned int i = 0; i < BUFFER_COUNT; ++i) {
        client.buffers[i] = &buffers[i];
        client.buffer_pixels[i] = pixels[i];
    }
    int result = start_benchmark(&client);
    assert(!reader_prepared);
    return result == 0 ? 0 : 1;
}
