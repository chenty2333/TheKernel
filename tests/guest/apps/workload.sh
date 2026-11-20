#!/bin/sh
set -eu

name=$1
helpers=/opt/thekernel-tests/bin
assets=/opt/thekernel-app-assets

fail() {
    printf 'THEKERNEL_APP_ERROR %s %s\n' "$name" "$*" >&2
    exit 1
}

need_exec() {
    for path; do
        [ -f "$path" ] && [ -x "$path" ] || fail "missing_or_not_executable=$path"
    done
}

need_file() {
    for path; do
        [ -f "$path" ] && [ -s "$path" ] || fail "missing_or_empty=$path"
    done
}

record() {
    printf 'THEKERNEL_APP_CHECK %s %s\n' "$name" "$1"
}

# /tmp and /var/tmp are tmpfs on TheKernel. Application files must live on
# the shared ext4 provider, not silently exercise different filesystems.
mkdir -p /var/lib/thekernel-apps
scratch=$(mktemp -d /var/lib/thekernel-apps/run.XXXXXX)
cd "$scratch"
cleanup() { rm -rf -- "$scratch"; }
trap cleanup EXIT
export HOME="$scratch" TMPDIR="$scratch"

case "$name" in
tcc)
    need_exec /usr/bin/tcc "$helpers/thekernel-compiler-smoke"
    [ -d /usr/lib/tcc ] || fail 'missing=/usr/lib/tcc'
    # Existing probe checks static ELF, expected computation/exit, and rejects
    # a negative control with invalid C source.
    "$helpers/thekernel-compiler-smoke"
    record compiled=verified
    ;;
glibc)
    need_exec "$helpers/thekernel-glibc-smoke" /opt/thekernel-tools/bin/glibc-smoke \
        /lib64/ld-linux-x86-64.so.2
    need_file /lib64/libc.so.6
    # Existing probe checks PT_INTERP, DT_NEEDED, nonzero AT_BASE, child
    # completion, and actual libc calls. Do not invoke ld.so directly.
    "$helpers/thekernel-glibc-smoke"
    record interpreter=verified
    ;;
gcc-make)
    need_exec /usr/bin/gcc /usr/bin/make
    cat > main.c <<'SRC'
#include <stdio.h>
int sum_squares(int);
int main(void) {
    printf("%d\n", sum_squares(7));
    return 0;
}
SRC
    cat > sum.c <<'SRC'
int sum_squares(int end) {
    int total = 0;
    for (int i = 1; i <= end; ++i) total += i * i;
    return total;
}
SRC
    cat > Makefile <<'MAKE'
CC = /usr/bin/gcc
CFLAGS = -O2 -Wall -Wextra -Werror
probe: main.o sum.o
	$(CC) -o $@ $^
MAKE
    /usr/bin/make -j2 -f Makefile probe
    result=$(./probe)
    [ "$result" = 140 ] || fail 'wrong_compiled_result'
    record sum=140
    ;;
python)
    need_exec /usr/bin/python3
    /bin/busybox ifconfig lo up
    /usr/bin/python3 -IB /opt/thekernel-tests/apps/python-smoke.py
    ;;
sqlite)
    need_exec /usr/bin/speedtest1 /usr/bin/sqlite3
    status=0
    /usr/bin/speedtest1 --size 5 --testset main --verify "$scratch/test.db" > speedtest.log 2>&1 || status=$?
    cat speedtest.log
    [ "$status" = 0 ] || fail "speedtest1_exit=$status"
    [ -s test.db ] || fail 'speedtest1_database_missing'
    grep -Eq '^ *TOTAL[.]+' speedtest.log || fail 'speedtest1_completion_missing'
    report=$(sed -n 's/^Verification Hash: \([1-9][0-9]*\) \([0-9a-f]\{48\}\)$/\1:\2/p' speedtest.log)
    [ "$(printf '%s\n' "$report" | wc -l)" -eq 1 ] && [ -n "$report" ] ||
        fail 'speedtest1_verification_digest_missing_or_duplicated'
    integrity=$(/usr/bin/sqlite3 -batch -bail -init /dev/null test.db 'PRAGMA integrity_check;')
    [ "$integrity" = ok ] || fail 'database_integrity'
    record "verify=$report"
    ;;
postgresql)
    pgbin="$assets/postgresql/bin"
    for command in initdb postgres pg_ctl pgbench psql; do
        need_exec "$pgbin/$command"
    done
    mkdir -p /dev/shm
    if ! /bin/busybox mountpoint -q /dev/shm; then
        /bin/busybox mount -t tmpfs -o mode=1777 tmpfs /dev/shm
    fi
    # The server may not run as root. Use a dedicated account on the private
    # guest disk; the Podman workload separately requires actual uid 1000.
    if ! id tkpostgres >/dev/null 2>&1; then
        /bin/busybox addgroup -g 1001 tkpostgres
        /bin/busybox adduser -D -H -u 1001 -G tkpostgres -s /bin/sh tkpostgres
    fi
    [ "$(id -u tkpostgres):$(id -g tkpostgres)" = 1001:1001 ] ||
        fail 'postgresql_guest_identity'
    mkdir socket
    chown -R 1001:1001 "$scratch"
    export PGHOST="$scratch/socket" PGPORT=55432 PGUSER=tkpostgres
    pg() { /bin/busybox setuidgid tkpostgres "$@"; }
    pg "$pgbin/initdb" -D "$scratch/data" --locale=C --encoding=UTF8 \
        --username=tkpostgres --auth-local=peer --auth-host=reject
    cleanup() {
        if [ -f data/postmaster.pid ]; then
            pg "$pgbin/pg_ctl" -D "$scratch/data" -m fast -t 20 -w stop || return 1
        fi
        if [ -s postgres.log ]; then tail -n 50 postgres.log; fi
        rm -rf -- "$scratch"
    }
    pg "$pgbin/pg_ctl" -D "$scratch/data" -l "$scratch/postgres.log" -p "$pgbin/postgres" \
        -o "-k $PGHOST -p $PGPORT -c listen_addresses=''" -t 30 -w start
    pg "$pgbin/pgbench" -i -s 1 postgres
    status=0
    pg "$pgbin/pgbench" -n -c 2 -j 2 -t 10 --random-seed=42 postgres > pgbench.log 2>&1 || status=$?
    cat pgbench.log
    [ "$status" = 0 ] || fail "pgbench_exit=$status"
    grep -qx 'number of transactions actually processed: 20/20' pgbench.log ||
        fail 'pgbench_transaction_count'
    grep -Eq '^number of failed transactions: 0( |$)' pgbench.log ||
        fail 'pgbench_failed_transactions'
    result=$(pg "$pgbin/psql" -XAtq -v ON_ERROR_STOP=1 -d postgres -c '
        SELECT (SELECT count(*) FROM pgbench_accounts),
               (SELECT count(*) FROM pgbench_history);')
    [ "$result" = '100000|20' ] || fail 'database_row_counts'
    pg "$pgbin/pg_ctl" -D "$scratch/data" -m fast -t 20 -w stop
    record transactions=20
    ;;
nginx)
    need_exec /usr/sbin/nginx /usr/bin/curl
    /bin/busybox ifconfig lo up
    if ! id tknginx >/dev/null 2>&1; then
        /bin/busybox addgroup -g 1002 tknginx
        /bin/busybox adduser -D -H -u 1002 -G tknginx -s /bin/sh tknginx
    fi
    [ "$(id -u tknginx):$(id -g tknginx)" = 1002:1002 ] || fail 'nginx_guest_identity'
    mkdir www
    chmod 0755 "$scratch" www
    printf '%s\n' 'deterministic nginx body' > www/smoke.txt
    cat > nginx.conf <<'CONF'
daemon off;
user tknginx tknginx;
worker_processes 1;
error_log stderr notice;
pid nginx.pid;
events { worker_connections 32; }
http {
    client_body_temp_path client_body_temp;
    proxy_temp_path proxy_temp;
    fastcgi_temp_path fastcgi_temp;
    uwsgi_temp_path uwsgi_temp;
    scgi_temp_path scgi_temp;
    access_log off;
    server {
        listen 127.0.0.1:18080;
        location / { root www; }
    }
}
CONF
    /usr/sbin/nginx -e stderr -p "$scratch/" -c "$scratch/nginx.conf" > nginx.log 2>&1 &
    server=$!
    cleanup() {
        if [ -n "$server" ]; then
            kill "$server" 2>/dev/null || :
            wait "$server" 2>/dev/null || :
        fi
        cat nginx.log
        rm -rf -- "$scratch"
    }
    tries=0
    until /usr/bin/curl -q --noproxy '*' --silent --show-error --max-time 2 \
              --dump-header response-headers --output response http://127.0.0.1:18080/smoke.txt; do
        kill -0 "$server" 2>/dev/null || fail 'nginx_exited_before_response'
        tries=$((tries + 1))
        [ "$tries" -lt 10 ] || fail 'nginx_no_http_response'
        sleep 1
    done
    cat response-headers
    [ "$(sed -n 's/^ *HTTP\/[0-9][.][0-9] \([0-9][0-9][0-9]\) .*$/\1/p' response-headers)" = 200 ] ||
        fail 'nginx_http_status'
    cmp www/smoke.txt response || fail 'nginx_http_body'
    kill -QUIT "$server"
    wait "$server"
    server=
    record http=200-body-verified
    ;;
apk)
    apk="$assets/apk/apk.static"
    package="$assets/apk/alpine-baselayout-data-3.7.2-r1.apk"
    need_exec "$apk"
    need_file "$package"
    [ -d "$assets/apk/keys" ] && [ -n "$(ls -A "$assets/apk/keys")" ] ||
        fail "missing_or_empty=$assets/apk/keys"
    mkdir -p root/etc/apk
    cp -r "$assets/apk/keys" root/etc/apk/keys
    : > repositories
    export APK_CONFIG=/dev/null
    apk_local() {
        "$apk" --root "$scratch/root" --keys-dir etc/apk/keys --repositories-file "$scratch/repositories" \
            --no-network --no-progress "$@"
    }
    apk_local verify "$package"
    apk_local add --initdb "$package"
    apk_local info -e alpine-baselayout-data
    grep -Eqx '127\.0\.0\.1[[:space:]]+localhost[[:space:]]+localhost\.localdomain' root/etc/hosts ||
        fail 'apk_installed_content'
    record signed=alpine-baselayout-data-3.7.2-r1
    ;;
git)
    need_exec /usr/bin/git
    export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
    export GIT_AUTHOR_NAME=TheKernel GIT_AUTHOR_EMAIL=guest@example.invalid
    export GIT_COMMITTER_NAME=TheKernel GIT_COMMITTER_EMAIL=guest@example.invalid
    export GIT_AUTHOR_DATE='2000-01-01T00:00:00Z' GIT_COMMITTER_DATE='2000-01-01T00:00:00Z'
    /usr/bin/git init -q --initial-branch=main source
    printf '%s\n' 'thekernel-git-payload' > source/payload
    /usr/bin/git -C source add -- payload
    /usr/bin/git -C source -c commit.gpgsign=false commit -qm fixture
    # --no-local prevents a hard-link-only clone; the git upload/pack path
    # operates on a local filesystem without contacting the network.
    /usr/bin/git clone -q --no-local "$scratch/source" "$scratch/clone"
    source_commit=$(/usr/bin/git -C source rev-parse HEAD)
    cloned_commit=$(/usr/bin/git -C clone rev-parse HEAD)
    summary=$(/usr/bin/git -C clone log -1 --format=%s)
    [ -n "$source_commit" ] && [ "$source_commit" = "$cloned_commit" ] && [ "$summary" = fixture ] ||
        fail 'git_clone_history'
    cmp source/payload clone/payload
    record clone=verified
    ;;
podman)
    need_exec /opt/thekernel-tools/bin/podman /opt/thekernel-tools/bin/crun \
        /opt/thekernel-tools/bin/conmon /opt/thekernel-tools/bin/newuidmap \
        /opt/thekernel-tools/bin/newgidmap "$helpers/thekernel-container-rootless-run"
    need_file /opt/thekernel-containers-podman.sh /etc/containers/containers.conf \
        /opt/thekernel-containers/images/alpine-3.24.1.tar
    # The existing container probe asserts actual UID 1000, delegated cgroup
    # v2, offline OCI runtime hello on overlay, and an empty container store.
    status=0
    /bin/sh /opt/thekernel-containers-podman.sh > podman.log 2>&1 || status=$?
    cat podman.log
    if [ "$status" != 0 ]; then
        # That probe retains its detailed nested stderr on failure before it
        # reaches cat. Only the disposable guest's PID-specific path is read.
        for log in /var/tmp/thekernel-podman.*/podman.log; do
            [ ! -f "$log" ] || tail -n 80 "$log"
        done
        fail "podman_exit=$status"
    fi
    grep -qx 'THEKERNEL_ROOTLESS_UID=1000' podman.log
    grep -qx hello podman.log
    grep -qx THEKERNEL_PODMAN_REMOVE_OK podman.log
    grep -qx THEKERNEL_CONTAINER_PODMAN_OK podman.log
    record hello=uid1000-offline
    ;;
*)
    fail 'unknown_program'
    ;;
esac
