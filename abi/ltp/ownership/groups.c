/* Query the launcher's actual supplementary group list without relying on
 * how a guest presents /proc/self/status. No credential changes.
 */
#include <stdio.h>
#include <string.h>
#include <sys/types.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    gid_t groups[2], expected;
    if (argc != 2)
        return 126;
    if (!strcmp(argv[1], "0"))
        expected = 0;
    else if (!strcmp(argv[1], "65534"))
        expected = 65534;
    else
        return 126;
    int count = getgroups(2, groups);
    if (count != 1 || groups[0] != expected) {
        fprintf(stderr, "OWNERSHIP_SETUP_BLOCKED getgroups expected [%lu], got count %d\n",
                (unsigned long)expected, count);
        return 126;
    }
    return 0;
}
