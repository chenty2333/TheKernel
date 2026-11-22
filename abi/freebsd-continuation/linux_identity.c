/* Linux reference only. Drop credentials before entering either frozen ELF. */
#define _GNU_SOURCE
#include <grp.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    uid_t r, e, s;
    gid_t gr, ge, gs;
    if (setgroups(0, NULL) || setresgid(65534, 65534, 65534) ||
        setresuid(65534, 65534, 65534) || getresuid(&r, &e, &s) ||
        getresgid(&gr, &ge, &gs) || r != 65534 || e != r || s != r ||
        gr != 65534 || ge != gr || gs != gr || getgroups(0, NULL) != 0)
        return 125;
    if (argc == 1)
        return printf("%u\n", (unsigned)e) > 0 ? 0 : 125;
    if (argc != 3 || (strcmp(argv[1], "/diagnostic-controls") &&
                      strcmp(argv[1], "/diagnostic-cases")))
        return 125;
    execv(argv[1], argv + 1);
    perror("reference exec");
    return 125;
}
