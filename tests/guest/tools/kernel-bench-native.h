/* Native lanes of kernel-bench.c. Uses its shared clock, transfer and perf
 * helpers. Keep the guest row format in sync with kernel_benchmark.py. */
#define NATIVE_WARMUP 32U
#define NATIVE_PAGE 4096U
#define NATIVE_PAGES 64U
#define NATIVE_ECHO_BYTES 64U
#define NATIVE_TCP_CHUNK 16384U
#define NATIVE_SEQ_PAGES 32U
#define NATIVE_SEQ_BYTES (NATIVE_SEQ_PAGES * NATIVE_PAGE)

static volatile sig_atomic_t native_child;

static void native_require(int condition, const char *what)
{
    if (!condition) { errno = EIO; fail(what); }
}

static void native_cleanup(void)
{
    pid_t child = native_child;
    if (child > 0) {
        kill(child, SIGKILL);
        while (waitpid(child, NULL, 0) < 0 && errno == EINTR) {}
    }
}

static void native_timeout(int signal_number)
{
    if (native_child > 0) kill(native_child, SIGKILL);
    _exit(128 + signal_number);
}

static unsigned native_wait(pid_t child)
{
    int status;
    pid_t waited;
    do { waited = waitpid(child, &status, 0); } while (waited < 0 && errno == EINTR);
    if (waited != child) fail("native waitpid");
    native_child = 0;
    native_require(WIFEXITED(status), "native child did not exit normally");
    return (unsigned)WEXITSTATUS(status);
}

typedef uint64_t (*native_operation)(void *, unsigned, unsigned, unsigned);
typedef void (*native_drain)(void *, uint64_t);
typedef void (*native_verify)(void *, unsigned);

/* Each op returns its verified one-based sequence number. A drain runs at
 * both timed/warmup phase boundaries; delayed readback is outside timing. */
static void native_case(const char *suite, const char *workload, const char *unit,
                        unsigned iterations, unsigned bytes_per_op, void *state,
                        native_operation operation, native_drain drain, native_verify verify)
{
    printf("THEKERNEL_BENCH_NATIVE_BEGIN %s %s\n", suite, workload);
    fflush(stdout);
    int rtt = !strcmp(unit, "round_trip");
    uint64_t *samples = rtt ? calloc(iterations, sizeof(*samples)) : NULL;
    if (rtt && !samples) fail("native RTT allocation");
    /* Fault sample storage in before using the measured round-trip loop. */
    if (samples) {
        volatile uint64_t *pages = samples;
        for (unsigned i = 0; i < iterations; i += NATIVE_PAGE / sizeof(*samples)) pages[i] = 0;
        pages[iterations - 1] = 0;
    }
    struct measurement measured = {0};
    uint64_t elapsed = 0, digest = 0, operations = 0;
    for (unsigned phase = 0; phase < 2; phase++) {
        unsigned count = phase ? iterations : NATIVE_WARMUP;
        unsigned base = phase ? NATIVE_WARMUP : 0;
        uint64_t start = 0;
        digest = 0;
        operations = 0;
        if (phase) {
#ifdef KERNEL_BENCH_NATIVE_SMOKE
            /* Local smoke only: perf and rootdisk checks are not portable to
             * developer hosts. The runner rejects these explicitly tagged rows. */
            if (getrusage(RUSAGE_SELF, &measured.before)) fail("native smoke getrusage");
#else
            measurement_open(&measured);
            measurement_start(&measured);
#endif
            start = now_ns();
        }
        for (unsigned i = 0; i < count; i++) {
            uint64_t send_time = phase && rtt ? now_ns() : 0;
            uint64_t observed = operation(state, i, count, base);
            if (phase && rtt) {
                uint64_t end = now_ns();
                native_require(end > send_time, "native RTT must be positive");
                samples[i] = end - send_time;
            }
            native_require(observed == (uint64_t)i + 1, "native operation digest mismatch");
            digest += observed;
            operations++;
        }
        if (drain) drain(state, digest);
        if (phase) {
            elapsed = now_ns() - start;
#ifdef KERNEL_BENCH_NATIVE_SMOKE
            if (getrusage(RUSAGE_SELF, &measured.after)) fail("native smoke getrusage");
#else
            measurement_stop(&measured);
#endif
        }
    }
    if (verify) verify(state, iterations);
    printf("{\"suite\":\"%s\",\"workload\":\"%s\",\"work_unit\":\"%s\","
           "\"iterations\":%u,\"operations\":%" PRIu64 ",\"bytes\":%" PRIu64
           ",\"digest\":%" PRIu64 ",\"elapsed_ns\":%" PRIu64,
           suite, workload, unit, iterations, operations, operations * bytes_per_op, digest, elapsed);
    if (rtt) {
        const unsigned percentiles[] = {50, 95, 99};
        qsort(samples, iterations, sizeof(*samples), compare_u64);
        printf(",\"rtt_samples\":%u", iterations);
        for (unsigned q = 0; q < 3; q++) {
            unsigned percentile = percentiles[q];
            printf(",\"rtt_p%u_ns\":%" PRIu64, percentile, samples[(iterations * percentile + 99) / 100 - 1]);
        }
    }
#ifdef KERNEL_BENCH_NATIVE_SMOKE
    printf(",\"host_smoke\":true");
#endif
    measurement_print(&measured);
    puts("}");
    fflush(stdout);
    free(samples);
}

static uint64_t native_getpid(void *state, unsigned i, unsigned count, unsigned base)
{
    (void)count; (void)base;
    native_require(syscall(SYS_getpid) == *(const pid_t *)state, "raw getpid returned another task");
    return (uint64_t)i + 1;
}

enum native_process_mode { NATIVE_FORK, NATIVE_EXEC, NATIVE_SPAWN };
struct native_process { const char *binary; enum native_process_mode mode; };

static uint64_t native_process_op(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    const struct native_process *state = opaque;
    unsigned sequence = base + i;
    unsigned code = sequence % 113 + 1;
    char text[4];
    char *const argv[] = {(char *)state->binary, "native-exec-child", text, NULL};
    char *const env[] = {NULL};
    pid_t child;
    if (state->mode != NATIVE_FORK) snprintf(text, sizeof(text), "%u", code);
    if (state->mode == NATIVE_SPAWN) {
        int result = posix_spawn(&child, state->binary, NULL, NULL, argv, env);
        if (result) { errno = result; fail("native posix_spawn"); }
    } else {
        child = fork();
        if (child < 0) fail("native fork");
        if (!child) {
            if (state->mode == NATIVE_FORK) _exit((int)code);
            execve(state->binary, argv, env);
            _exit(127);
        }
    }
    native_child = child;
    unsigned status = native_wait(child);
    native_require(status == code, "native child status mismatch");
    return (uint64_t)(sequence - sequence % 113) + status - base;
}

struct native_pair { int rd, wr; int datagram; };

static void native_pair_transfer(int fd, void *buffer, size_t size, int writing, int datagram,
                                 const char *side, uint64_t ticket)
{
    if (!datagram) {
        transfer(fd, buffer, size, writing);
        return;
    }
    /* Datagram receivers have one extra byte of capacity, so accepting
     * size bytes cannot accidentally accept a longer, truncated datagram. */
    ssize_t done;
    do {
        done = writing ? send(fd, buffer, size, 0) : recv(fd, buffer, size + 1, 0);
    } while (done < 0 && errno == EINTR);
    if (done < 0) {
        const int error = errno;
        fprintf(stderr, "native datagram failure: side=%s op=%s ticket=%" PRIu64
                " monotonic_ns=%" PRIu64 " errno=%d\n",
                side, writing ? "send" : "recv", ticket, now_ns(), error);
        errno = error;
        fail("native datagram transfer");
    }
    native_require((size_t)done == size, "native datagram length mismatch");
}

/* Fixed patterned body plus a per-operation ticket; the verifier compares the
 * entire byte sequence rather than mistaking a prefix or a short read for work. */
static void native_payload_init(unsigned char *buffer, unsigned size)
{
    for (unsigned j = sizeof(uint64_t); j < size; j++) buffer[j] = (unsigned char)(j * 29U + 1U);
}

static void native_payload_ticket(void *buffer, uint64_t ticket)
{
    memcpy(buffer, &ticket, sizeof(ticket));
}

static uint64_t native_payload_result(const void *data, const void *expected, size_t size)
{
    native_require(!memcmp(data, expected, size), "native payload mismatch");
    uint64_t ticket;
    memcpy(&ticket, data, sizeof(ticket));
    return ticket;
}

struct native_echo {
    struct native_pair endpoint;
    unsigned size;
    unsigned char send[NATIVE_ECHO_BYTES], recv[NATIVE_ECHO_BYTES + 1];
};

static uint64_t native_echo_op(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    struct native_echo *echo = opaque;
    struct native_pair pair = echo->endpoint;
    uint64_t ticket = (uint64_t)base + i + 1;
    native_payload_ticket(echo->send, ticket);
    native_pair_transfer(pair.wr, echo->send, echo->size, 1, pair.datagram, "requester", ticket);
    native_pair_transfer(pair.rd, echo->recv, echo->size, 0, pair.datagram, "requester", ticket);
    return native_payload_result(echo->recv, echo->send, echo->size) - base;
}

static void native_pair_close(struct native_pair pair)
{
    if (close(pair.rd) || (pair.rd != pair.wr && close(pair.wr))) fail("native endpoint close");
}

static void native_echo_case(const char *suite, const char *name, unsigned iterations,
                             struct native_pair parent, struct native_pair peer, unsigned size)
{
    pid_t child = fork();
    if (child < 0) fail("native echo fork");
    if (!child) {
        native_pair_close(parent);
        unsigned char buffer[NATIVE_ECHO_BYTES + 1];
        for (unsigned i = 0; i < iterations + NATIVE_WARMUP; i++) {
            uint64_t ticket = (uint64_t)i + 1;
            native_pair_transfer(peer.rd, buffer, size, 0, peer.datagram, "echoer", ticket);
            native_pair_transfer(peer.wr, buffer, size, 1, peer.datagram, "echoer", ticket);
        }
        native_pair_close(peer);
        _exit(0);
    }
    native_child = child;
    native_pair_close(peer);
    struct native_echo echo = {.endpoint = parent, .size = size};
    native_payload_init(echo.send, size);
    native_case(suite, name, "round_trip", iterations, 2 * size, &echo, native_echo_op, NULL, NULL);
    native_pair_close(parent);
    native_require(!native_wait(child), "native echo child failed");
}

struct native_futex_words { _Atomic uint32_t request, reply; };

static uint32_t native_futex_wait(_Atomic uint32_t *word, uint32_t wanted)
{
    for (;;) {
        uint32_t value = atomic_load_explicit(word, memory_order_acquire);
        if (value == wanted) return value;
        const struct timespec timeout = {5, 0};
        long result = syscall(SYS_futex, word, FUTEX_WAIT, value, &timeout, NULL, 0);
        if (result && errno != EAGAIN && errno != EINTR) fail("native shared futex wait");
    }
}

static void native_futex_wake(_Atomic uint32_t *word, uint32_t value)
{
    atomic_store_explicit(word, value, memory_order_release);
    long woken = syscall(SYS_futex, word, FUTEX_WAKE, 1, NULL, NULL, 0);
    if (woken < 0) fail("native shared futex wake");
    native_require(woken <= 1, "native futex wake count mismatch");
}

static uint64_t native_futex_op(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    struct native_futex_words *words = opaque;
    uint32_t wanted = base + i + 1;
    native_futex_wake(&words->request, wanted);
    return native_futex_wait(&words->reply, wanted) - base;
}

static void native_ipc(unsigned iterations)
{
    int request[2], reply[2];
    if (pipe(request) || pipe(reply)) fail("native IPC pipes");
    native_echo_case("ipc", "pipe_round_trip", iterations,
                     (struct native_pair){reply[0], request[1], 0},
                     (struct native_pair){request[0], reply[1], 0}, sizeof(uint64_t));

    struct native_futex_words *words = mmap(NULL, sizeof(*words), PROT_READ | PROT_WRITE,
                                           MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    if (words == MAP_FAILED) fail("native shared futex map");
    atomic_init(&words->request, 0);
    atomic_init(&words->reply, 0);
    pid_t child = fork();
    if (child < 0) fail("native futex fork");
    if (!child) {
        for (uint32_t i = 1; i <= iterations + NATIVE_WARMUP; i++)
            native_futex_wake(&words->reply, native_futex_wait(&words->request, i));
        _exit(0);
    }
    native_child = child;
    native_case("ipc", "futex_shared_round_trip", "round_trip", iterations, 2 * sizeof(uint32_t),
                words, native_futex_op, NULL, NULL);
    native_require(!native_wait(child), "native futex child failed");
    if (munmap(words, sizeof(*words))) fail("native shared futex unmap");
}

struct native_disk {
    int fd;
    const char *path;
    struct stat original;
    unsigned char expected[NATIVE_PAGE], received[NATIVE_PAGE];
};

static void native_disk_write(struct native_disk *disk, unsigned block, uint64_t ticket)
{
    native_payload_ticket(disk->expected, ticket);
    ssize_t result = pwrite(disk->fd, disk->expected, NATIVE_PAGE, (off_t)block * NATIVE_PAGE);
    if (result < 0) fail("native pwrite");
    native_require(result == NATIVE_PAGE, "native short pwrite");
}

static uint64_t native_disk_read(struct native_disk *disk, unsigned block, uint64_t ticket)
{
    native_payload_ticket(disk->expected, ticket);
    ssize_t result = pread(disk->fd, disk->received, NATIVE_PAGE, (off_t)block * NATIVE_PAGE);
    if (result < 0) fail("native pread");
    native_require(result == NATIVE_PAGE, "native short pread");
    return native_payload_result(disk->received, disk->expected, NATIVE_PAGE);
}

static void native_disk_open(struct native_disk *disk, const char *path)
{
    disk->path = path;
    disk->fd = open(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (disk->fd < 0) fail("native exclusive file");
#ifndef KERNEL_BENCH_NATIVE_SMOKE
    require_ext4(disk->fd);
#endif
    native_payload_init(disk->expected, NATIVE_PAGE);
    for (unsigned block = 0; block < NATIVE_PAGES; block++) native_disk_write(disk, block, block + 1);
    if (fsync(disk->fd) || fstat(disk->fd, &disk->original)) fail("native file initialization");
    native_require(S_ISREG(disk->original.st_mode) && disk->original.st_size == NATIVE_PAGE * NATIVE_PAGES,
                   "native file attributes differ");
    for (unsigned block = 0; block < NATIVE_PAGES; block++) native_disk_read(disk, block, block + 1);
}

static uint64_t native_stat(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count; (void)base;
    const struct native_disk *disk = opaque;
    struct stat current;
    if (stat(disk->path, &current)) fail("native stat");
    native_require(current.st_dev == disk->original.st_dev && current.st_ino == disk->original.st_ino &&
                   current.st_mode == disk->original.st_mode && current.st_size == disk->original.st_size,
                   "native stat metadata mismatch");
    return (uint64_t)i + 1;
}

static uint64_t native_open_close(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count; (void)base;
    const struct native_disk *disk = opaque;
    int fd = open(disk->path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) fail("native hot open");
    if (close(fd)) fail("native hot close");
    return (uint64_t)i + 1;
}

static uint64_t native_pread(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count; (void)base;
    unsigned block = i % NATIVE_PAGES;
    return native_disk_read(opaque, block, block + 1) + (i - block);
}

static uint64_t native_pwrite(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    native_disk_write(opaque, i % NATIVE_PAGES, (uint64_t)NATIVE_PAGES + base + i + 1);
    return (uint64_t)i + 1;
}

static void native_pwrite_verify(void *opaque, unsigned iterations)
{
    /* Verify the entire final ring outside timing. Every measured write must
     * complete exactly; only the latest version of a reused block is read back. */
    for (unsigned block = 0; block < NATIVE_PAGES; block++) {
        uint64_t ticket = block + 1;
        if (block < iterations)
            ticket += NATIVE_PAGES + NATIVE_WARMUP +
                      (iterations - 1 - block) / NATIVE_PAGES * NATIVE_PAGES;
        else if (block < NATIVE_WARMUP)
            ticket += NATIVE_PAGES;
        native_disk_read(opaque, block, ticket);
    }
}

struct native_sequential {
    struct native_disk *disk;
    unsigned char expected[NATIVE_SEQ_BYTES], received[NATIVE_SEQ_BYTES];
};

static void native_sequential_payload(struct native_sequential *state, uint64_t first_ticket)
{
    for (unsigned page = 0; page < NATIVE_SEQ_PAGES; page++)
        native_payload_ticket(state->expected + page * NATIVE_PAGE, first_ticket + page);
}

static uint64_t native_sequential_read(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count; (void)base;
    struct native_sequential *state = opaque;
    unsigned block = (i % (NATIVE_PAGES / NATIVE_SEQ_PAGES)) * NATIVE_SEQ_PAGES;
    native_sequential_payload(state, block + 1);
    ssize_t result = pread(state->disk->fd, state->received, sizeof(state->received), (off_t)block * NATIVE_PAGE);
    if (result < 0) fail("native sequential pread");
    native_require(result == NATIVE_SEQ_BYTES, "native short sequential pread");
    native_payload_result(state->received, state->expected, sizeof(state->expected));
    return (uint64_t)i + 1;
}

static uint64_t native_sequential_write(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    struct native_sequential *state = opaque;
    unsigned block = (i % (NATIVE_PAGES / NATIVE_SEQ_PAGES)) * NATIVE_SEQ_PAGES;
    native_sequential_payload(state, NATIVE_PAGES + (uint64_t)(base + i) * NATIVE_SEQ_PAGES + 1);
    ssize_t result = pwrite(state->disk->fd, state->expected, sizeof(state->expected), (off_t)block * NATIVE_PAGE);
    if (result < 0) fail("native sequential pwrite");
    native_require(result == NATIVE_SEQ_BYTES, "native short sequential pwrite");
    return (uint64_t)i + 1;
}

static void native_sequential_write_verify(void *opaque, unsigned iterations)
{
    struct native_sequential *state = opaque;
    const unsigned groups = NATIVE_PAGES / NATIVE_SEQ_PAGES;
    for (unsigned group = 0; group < groups; group++) {
        /* The CLI admits at least 32 operations, so both groups were written
         * in the measured phase. Verify every page's last ticket and body. */
        native_require(iterations >= groups, "native sequential iteration count");
        unsigned last = group + (iterations - 1 - group) / groups * groups;
        uint64_t ticket = NATIVE_PAGES + (uint64_t)(NATIVE_WARMUP + last) * NATIVE_SEQ_PAGES + 1;
        native_sequential_payload(state, ticket);
        ssize_t result = pread(state->disk->fd, state->received, sizeof(state->received),
                               (off_t)group * NATIVE_SEQ_BYTES);
        if (result < 0) fail("native sequential write readback");
        native_require(result == NATIVE_SEQ_BYTES, "native short sequential write readback");
        native_payload_result(state->received, state->expected, sizeof(state->expected));
    }
}

static void native_disk_close(const struct native_disk *disk)
{
    if (close(disk->fd) || unlink(disk->path)) fail("native file cleanup");
}

static uint64_t native_map_unmap(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)opaque; (void)count; (void)base;
    void *mapping = mmap(NULL, NATIVE_PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mapping == MAP_FAILED) fail("native anonymous mmap");
    if (munmap(mapping, NATIVE_PAGE)) fail("native anonymous munmap");
    return (uint64_t)i + 1;
}

struct native_touch { volatile uint64_t *mapping; unsigned pages; int fd; };

static uint64_t native_first_touch(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)base;
    struct native_touch *state = opaque;
    unsigned page = i % NATIVE_PAGES;
    if (!page) {
        state->pages = count - i < NATIVE_PAGES ? count - i : NATIVE_PAGES;
        state->mapping = mmap(NULL, state->pages * NATIVE_PAGE,
                              state->fd >= 0 ? PROT_READ : PROT_READ | PROT_WRITE,
                              state->fd >= 0 ? MAP_PRIVATE : MAP_PRIVATE | MAP_ANONYMOUS,
                              state->fd, 0);
        if (state->mapping == MAP_FAILED) fail("native first touch mmap");
    }
    volatile uint64_t *value = state->mapping + page * NATIVE_PAGE / sizeof(*value);
    if (state->fd < 0) *value = (uint64_t)i + 1;
    uint64_t ticket = *value;
    if (page + 1 == state->pages && munmap((void *)state->mapping, state->pages * NATIVE_PAGE))
        fail("native first touch munmap");
    return state->fd >= 0 ? ticket + (i - page) : ticket;
}

static void native_socket_deadlines(int fd)
{
    /* A silent peer must fail this lane, not consume the whole 600-second
     * suite watchdog. Apply to both endpoints, including forked receivers. */
    const struct timeval timeout = {.tv_sec = 5};
    if (setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) ||
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout)))
        fail("native socket deadlines");
}

static int native_loopback_socket(int type, struct sockaddr_in *address)
{
    int fd = socket(AF_INET, type | SOCK_CLOEXEC, 0);
    if (fd < 0) fail("native loopback socket");
    native_socket_deadlines(fd);
    *address = (struct sockaddr_in){.sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    socklen_t length = sizeof(*address);
    if (bind(fd, (struct sockaddr *)address, length) || getsockname(fd, (struct sockaddr *)address, &length))
        fail("native loopback bind/getsockname");
    native_require(length == sizeof(*address) && address->sin_family == AF_INET &&
                   address->sin_addr.s_addr == htonl(INADDR_LOOPBACK) && address->sin_port,
                   "native loopback socket address differs");
    return fd;
}

static void native_connect(int fd, const struct sockaddr_in *address)
{
    if (connect(fd, (const struct sockaddr *)address, sizeof(*address))) fail("native loopback connect");
}

static struct native_pair native_duplex(int fd, int datagram)
{
    return (struct native_pair){fd, fd, datagram};
}

static void native_tcp_pair(int endpoints[2], int nodelay)
{
    struct sockaddr_in address;
    int listener = native_loopback_socket(SOCK_STREAM, &address);
    if (listen(listener, 4)) fail("native TCP listen");
    endpoints[0] = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (endpoints[0] < 0) fail("native TCP client");
    native_socket_deadlines(endpoints[0]);
    native_connect(endpoints[0], &address);
    endpoints[1] = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
    if (endpoints[1] < 0 || close(listener)) fail("native TCP accept");
    native_socket_deadlines(endpoints[1]);
    if (nodelay) {
        for (unsigned i = 0; i < 2; i++)
            if (setsockopt(endpoints[i], IPPROTO_TCP, TCP_NODELAY, &nodelay, sizeof(nodelay)))
                fail("native TCP_NODELAY");
    }
}

struct native_tcp_stream { int fd; unsigned char buffer[NATIVE_TCP_CHUNK]; };

static uint64_t native_tcp_send(void *opaque, unsigned i, unsigned count, unsigned base)
{
    (void)count;
    struct native_tcp_stream *stream = opaque;
    native_payload_ticket(stream->buffer, (uint64_t)base + i + 1);
    transfer(stream->fd, stream->buffer, sizeof(stream->buffer), 1);
    return (uint64_t)i + 1;
}

static void native_tcp_drain(void *opaque, uint64_t digest)
{
    const struct native_tcp_stream *stream = opaque;
    uint64_t received;
    transfer(stream->fd, &received, sizeof(received), 0);
    native_require(received == digest, "native TCP receiver digest mismatch");
}

static void native_tcp_throughput(unsigned iterations, int sender, int receiver)
{
    pid_t child = fork();
    if (child < 0) fail("native TCP throughput fork");
    if (!child) {
        native_pair_close(native_duplex(sender, 0));
        unsigned char received[NATIVE_TCP_CHUNK], expected[NATIVE_TCP_CHUNK];
        native_payload_init(expected, sizeof(expected));
        for (unsigned phase = 0; phase < 2; phase++) {
            uint64_t digest = 0;
            unsigned base = phase ? NATIVE_WARMUP : 0;
            unsigned count = phase ? iterations : NATIVE_WARMUP;
            for (unsigned i = 0; i < count; i++) {
                native_payload_ticket(expected, (uint64_t)base + i + 1);
                transfer(receiver, received, sizeof(received), 0);
                digest += native_payload_result(received, expected, sizeof(received)) - base;
            }
            transfer(receiver, &digest, sizeof(digest), 1);
        }
        native_pair_close(native_duplex(receiver, 0));
        _exit(0);
    }
    native_child = child;
    native_pair_close(native_duplex(receiver, 0));
    struct native_tcp_stream stream = {.fd = sender};
    native_payload_init(stream.buffer, sizeof(stream.buffer));
    native_case("net", "tcp_throughput", "chunk", iterations, NATIVE_TCP_CHUNK,
                &stream, native_tcp_send, native_tcp_drain, NULL);
    native_pair_close(native_duplex(sender, 0));
    native_require(!native_wait(child), "native TCP throughput child failed");
}

static void native_net(const char *suite, unsigned iterations)
{
    int endpoints[2];
    int all = !strcmp(suite, "net");
    int tcp = all || !strcmp(suite, "net-tcp");
    if (tcp || !strcmp(suite, "net-tcp-rtt")) {
        puts("THEKERNEL_BENCH_NATIVE_SETUP net tcp_round_trip"); fflush(stdout);
        native_tcp_pair(endpoints, 1);
        native_echo_case("net", "tcp_round_trip", iterations,
                         native_duplex(endpoints[0], 0), native_duplex(endpoints[1], 0), NATIVE_ECHO_BYTES);
    }
    if (tcp || !strcmp(suite, "net-tcp-stream")) {
        puts("THEKERNEL_BENCH_NATIVE_SETUP net tcp_throughput"); fflush(stdout);
        native_tcp_pair(endpoints, 0);
        native_tcp_throughput(iterations, endpoints[0], endpoints[1]);
    }
    if (all || !strcmp(suite, "net-udp")) {
        puts("THEKERNEL_BENCH_NATIVE_SETUP net udp_round_trip"); fflush(stdout);
        struct sockaddr_in client, server;
        endpoints[0] = native_loopback_socket(SOCK_DGRAM, &client);
        endpoints[1] = native_loopback_socket(SOCK_DGRAM, &server);
        native_connect(endpoints[0], &server);
        native_connect(endpoints[1], &client);
        native_echo_case("net", "udp_round_trip", iterations,
                         native_duplex(endpoints[0], 1), native_duplex(endpoints[1], 1), NATIVE_ECHO_BYTES);
    }
    if (all || !strcmp(suite, "net-unix")) {
        puts("THEKERNEL_BENCH_NATIVE_SETUP net unix_stream_round_trip"); fflush(stdout);
        if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, endpoints)) fail("native Unix socketpair");
        native_socket_deadlines(endpoints[0]);
        native_socket_deadlines(endpoints[1]);
        native_echo_case("net", "unix_stream_round_trip", iterations,
                         native_duplex(endpoints[0], 0), native_duplex(endpoints[1], 0), NATIVE_ECHO_BYTES);
    }
}

static int native_selected(const char *suite)
{
    const char *const suites[] = {"syscall", "process", "ipc", "memory", "fs", "net",
                                 "net-tcp", "net-tcp-rtt", "net-tcp-stream", "net-udp", "net-unix", "native"};
    for (unsigned i = 0; i < sizeof(suites) / sizeof(*suites); i++)
        if (!strcmp(suite, suites[i])) return 1;
    return 0;
}

static void native_suite(const char *suite, unsigned iterations, const char *binary, const char *path)
{
    struct sigaction action = {.sa_handler = native_timeout};
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGALRM, &action, NULL) || sigaction(SIGTERM, &action, NULL) ||
        sigaction(SIGINT, &action, NULL) || signal(SIGPIPE, SIG_IGN) == SIG_ERR || atexit(native_cleanup))
        fail("native benchmark timeout/cleanup");
    alarm(600);
    int all = !strcmp(suite, "all") || !strcmp(suite, "native");
    if (all || !strcmp(suite, "syscall")) {
        pid_t pid = getpid();
        native_require(pid > 0, "native caller PID");
        native_case("syscall", "getpid_raw", "call", iterations, 0, &pid, native_getpid, NULL, NULL);
    }
    if (all || !strcmp(suite, "process")) {
        const char *const workloads[] = {"fork_wait", "fork_exec_wait", "posix_spawn_wait"};
        for (unsigned mode = 0; mode < sizeof(workloads) / sizeof(*workloads); mode++) {
            struct native_process context = {binary, mode};
            native_case("process", workloads[mode], "child", iterations, 0,
                        &context, native_process_op, NULL, NULL);
        }
    }
    if (all || !strcmp(suite, "ipc")) native_ipc(iterations);
    if (all || !strcmp(suite, "memory")) {
        native_require(sysconf(_SC_PAGESIZE) == NATIVE_PAGE, "native benchmark requires a 4 KiB page");
        native_case("memory", "anon_mmap_munmap_4k", "mapping", iterations, 0,
                    NULL, native_map_unmap, NULL, NULL);
        struct native_touch touch = {.fd = -1};
        native_case("memory", "anon_first_touch_4k", "page", iterations, 2 * sizeof(uint64_t),
                    &touch, native_first_touch, NULL, NULL);
        struct native_disk disk;
        native_disk_open(&disk, path);
        touch.fd = disk.fd;
        native_case("memory", "file_first_touch_4k_hot", "page", iterations, sizeof(uint64_t),
                    &touch, native_first_touch, NULL, NULL);
        native_disk_close(&disk);
    }
    if (all || !strcmp(suite, "fs")) {
        struct native_disk disk;
        native_disk_open(&disk, path);
        native_case("fs", "stat_path_hot", "lookup", iterations, 0, &disk, native_stat, NULL, NULL);
        native_case("fs", "open_close_path_hot", "open_close", iterations, 0, &disk, native_open_close, NULL, NULL);
        native_case("fs", "pread_4k_hot", "block", iterations, NATIVE_PAGE, &disk, native_pread, NULL, NULL);
        struct native_sequential *sequential = calloc(1, sizeof(*sequential));
        if (!sequential) fail("native sequential buffers");
        sequential->disk = &disk;
        for (unsigned page = 0; page < NATIVE_SEQ_PAGES; page++)
            native_payload_init(sequential->expected + page * NATIVE_PAGE, NATIVE_PAGE);
        native_case("fs", "pread_128k_sequential_hot", "block", iterations, NATIVE_SEQ_BYTES,
                    sequential, native_sequential_read, NULL, NULL);
        native_case("fs", "pwrite_4k_buffered", "block", iterations, NATIVE_PAGE,
                    &disk, native_pwrite, NULL, native_pwrite_verify);
        native_case("fs", "pwrite_128k_sequential_buffered", "block", iterations, NATIVE_SEQ_BYTES,
                    sequential, native_sequential_write, NULL, native_sequential_write_verify);
        free(sequential);
        native_disk_close(&disk);
    }
    if (all || !strcmp(suite, "net") || !strncmp(suite, "net-", 4))
        native_net(all ? "net" : suite, iterations);
    alarm(0);
}
