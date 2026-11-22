};
int main(void) {
    if (setvbuf(stdout, NULL, _IONBF, 0)) return 2;
    int incomplete = 0;
    for (size_t n = 0; n < sizeof(inputs)/sizeof(inputs[0]); n++) {
        pid_t child = fork();
        if (!child) _exit(inputs[n].run() ? 2 : 0);
        if (child < 0) { perror("fixture fork"); return 2; }
        int status;
        pid_t waited;
        do { waited = waitpid(child, &status, 0); } while (waited < 0 && errno == EINTR);
        if (waited != child || !WIFEXITED(status)) {
            fprintf(stderr, "fixture child did not exit normally\n"); return 2;
        }
        if (WEXITSTATUS(status)) {
            fprintf(stderr, "FIXTURE_UNAVAILABLE %s\n", inputs[n].label);
            incomplete = 1;
        }
    }
    return puts("ERRNO_COMPLETE") == EOF || fflush(stdout) == EOF || incomplete;
}
