static const struct { const char *name; const char *(*check)(void); } controls[] = {
/* TABLE */
};
int main(void) {
    int failed = 0;
    if (setvbuf(stdout, NULL, _IONBF, 0)) return 2;
    for (int fd = 0; fd <= 2; fd++) if (fcntl(fd, F_GETFD) < 0) return 2;
    for (size_t i = 0; i < sizeof(controls)/sizeof(controls[0]); i++) {
        pid_t pid = fork();
        if (pid == 0) {
            const char *why = controls[i].check();
            if (why) fprintf(stderr, "errno-controls %s: %s\n", controls[i].name, why);
            _exit(why ? EXIT_FAILURE : EXIT_SUCCESS);
        }
        if (pid < 0) return 2;
        int status;
        pid_t waited;
        do { waited = waitpid(pid, &status, 0); } while (waited < 0 && errno == EINTR);
        if (waited != pid || !WIFEXITED(status)) return 2;
        int ok = WEXITSTATUS(status) == 0;
        if (printf("ERRNO_CONTROL %s %s\n", controls[i].name, ok ? "pass" : "fail") < 0) return 2;
        failed |= !ok;
    }
    return puts("ERRNO_CONTROLS_COMPLETE") == EOF || fflush(stdout) == EOF || failed;
}
