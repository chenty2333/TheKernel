"""Use the direct-v1 guest driver with externally mounted ext2 volumes."""
from pathlib import Path
import os
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import guest_reviewed as driver

RUNTIME = Path(__file__).resolve().parent
checked = False


def tools(*args, **kwargs):
    global checked
    mounting = args == ('mount', '-t', 'ext4', '-o', 'ro', '/dev/vdb', str(driver.INPUT))
    if mounting:
        executable = shutil.which('mount')
        args = ('-t', 'ext2', '-o', 'ro', '/dev/vdb', str(driver.INPUT))
    elif args == ('umount', str(driver.INPUT)):
        executable = shutil.which('umount')
        args = args[1:]
    elif args[:2] == ('test', '-x') or args == ('uname', '-a'):
        executable = str(RUNTIME / 'busybox')
        if args[:2] == ('test', '-x') and not checked:
            preflight(executable)
            checked = True
    else:
        raise RuntimeError(f'unexpected outer tool operation: {args!r}')
    if not executable:
        raise RuntimeError('missing guest mount utility')
    rc, _ = driver.launch((executable, *args), **kwargs)
    if rc:
        raise RuntimeError(f'guest utility {args[0]} failed in setup or teardown: {rc}')
    if mounting:
        if not os.statvfs(driver.INPUT).f_flag & os.ST_RDONLY:
            raise RuntimeError('input filesystem did not report VFS read-only mode')
        print('LTP_REVIEWED_ASTERINAS_INPUT_VFS_RO', flush=True)


def preflight(busybox):
    if driver.launch((busybox, 'test', '-w', '/dev/shm'), nobody=True)[0]:
        raise RuntimeError('/dev/shm is not writable by the test user')
    for flag in ('-u', '-g', '-G'):
        path = driver.ROOT / ('credential' + flag)
        modes = os.O_WRONLY | os.O_CREAT | os.O_EXCL
        rc, _ = driver.launch((busybox, 'id', flag), nobody=True,
                              streams=((1, path, modes),))
        if rc or path.read_bytes().split() != [b'65534']:
            raise RuntimeError(f'test credentials not established: id {flag}')


if __name__ == '__main__':
    driver.busybox = tools
    try:
        driver.main()
    except Exception as error:
        print(f'LTP_REVIEWED_SETUP_BLOCKED {str(error)[:768]}', file=sys.stderr, flush=True)
        sys.exit(2)
