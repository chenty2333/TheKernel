#define _GNU_SOURCE
#include <unistd.h>

static ssize_t observed_pread(int fd, void *buffer, size_t count, off_t offset);
#define pread observed_pread
#define main futex_smoke_program_main
#include "../guest/portable/futex-smoke.c"
#undef main
#undef pread

static int frozen_state;

static ssize_t observed_pread(int fd, void *buffer, size_t count, off_t offset) {
    if (frozen_state != 0) {
        char record[80];
        int length = snprintf(record, sizeof(record), "1 (frozen) %c 0 0 0\n", frozen_state);
        if (offset != 0 || length <= 0 || (size_t)length > count) {
            errno = EIO;
            return -1;
        }
        memcpy(buffer, record, (size_t)length);
        return length;
    }
    return pread(fd, buffer, count, offset);
}

static int demand(int condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "host handshake failure: %s errno=%d\n", message, errno);
        return -1;
    }
    return 0;
}

int main(int argc, char **argv) {
    _Static_assert(WAIT_TIMEOUT_NS == 100000000L, "keep original futex deadline");
    _Static_assert(WAIT_TIMEOUT_MIN_MS == 90L && WAIT_TIMEOUT_MAX_MS == 5000L,
                   "keep original elapsed-time assertions");
    if (argc != 2) return 2;
    uint32_t word = 0;
    struct waiter entry;
    struct block_observation observation = {0};
    const struct timespec timeout = {.tv_sec = 0, .tv_nsec = WAIT_TIMEOUT_NS};
    if (start_waiter_with_timeout(&entry, &word, FUTEX_WAIT | FUTEX_PRIVATE_FLAG,
                                 0, 0, &timeout, 1) != 0) return 1;
    /* This intentionally exceeds the original deadline before preparation.
     * A timer started by pthread creation rather than release would expire. */
    const struct timespec preparation_delay = {.tv_sec = 0, .tv_nsec = 200000000L};
    nanosleep(&preparation_delay, NULL);
    if (demand(atomic_load_explicit(&entry.done, memory_order_acquire) == 0 &&
               atomic_load_explicit(&entry.entered, memory_order_acquire) == 0,
               "preparation must not start the timed wait") != 0) return 1;
    if (strcmp(argv[1], "snapshot-s") == 0) frozen_state = 'S';
    if (strcmp(argv[1], "snapshot-r") == 0) frozen_state = 'R';
    int fd = prepare_timed_waiter_observer(&entry, &observation);
    if (frozen_state == 'S') {
        atomic_store_explicit(&entry.start_latch, -1, memory_order_release);
        pthread_join(entry.thread, NULL);
        if (demand(fd < 0 && atomic_load_explicit(&entry.entered, memory_order_acquire) == 0,
                   "preparation S cannot certify the tested futex") != 0) return 1;
        puts("PREPARE_S_REJECTED");
        return 0;
    }
    if (fd < 0) {
        atomic_store_explicit(&entry.start_latch, -1, memory_order_release);
        pthread_join(entry.thread, NULL);
        return 1;
    }
    struct timespec released;
    if (clock_gettime(CLOCK_MONOTONIC, &released) != 0) return 1;
    atomic_store_explicit(&entry.start_latch, 1, memory_order_release);
    int blocked = observe_timed_waiter_blocked(&entry, fd, &observation);
    close(fd);
    if (frozen_state == 'R') {
        pthread_join(entry.thread, NULL);
        if (demand(blocked != 0 && entry.result == -1 && entry.saved_errno == ETIMEDOUT,
                   "frozen R must never certify queued wait") != 0) return 1;
        puts("SNAPSHOT_R_REJECTED");
        return 0;
    }
    if (blocked != 0) {
        sys_futex(&word, FUTEX_WAKE | FUTEX_PRIVATE_FLAG, 1, NULL, NULL, 0);
        pthread_join(entry.thread, NULL);
        return 1;
    }
    long woke = sys_futex(&word, FUTEX_WAKE | FUTEX_PRIVATE_FLAG, 1, NULL, NULL, 0);
    pthread_join(entry.thread, NULL);
    if (demand(woke == 1 && entry.result == 0 && entry.timing_errno == 0,
               "released waiter must be queued on target futex") != 0) return 1;
    if (demand(entry.wait_start.tv_sec > released.tv_sec ||
               (entry.wait_start.tv_sec == released.tv_sec &&
                entry.wait_start.tv_nsec >= released.tv_nsec),
               "successful wait excludes the 200ms preparation") != 0) return 1;
    puts("LIVE_STAT_R_TO_S");
    return 0;
}
