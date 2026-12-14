#!/usr/bin/env python3
"""Static contract tests for the non-logind graphics userspace session."""
from __future__ import annotations

import pathlib
import os
import re
import subprocess
import shlex
import shutil
import socket
import tempfile
from tests.support import test_tmpdir
from types import SimpleNamespace
import unittest
from unittest import mock

from tests.support import repo_root
from tools import product_boot, product_build, product_graphics, product_state, thekernel


ROOT = repo_root()
GRAPHICS = ROOT / "config" / "graphics"


class GraphicsRootfsConfigTests(unittest.TestCase):
    def test_failed_repeated_graphics_benchmark_removes_previous_metrics(self) -> None:
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            rootfs, oracle = root / "rootfs.ext2", root / "linux.log"
            rootfs.write_bytes(b"rootfs")
            oracle.write_text("oracle")
            result = root / "graphics-metrics.json"
            result.write_text('{"previous":"success"}')
            args = SimpleNamespace(accel="kvm", smp=4, memory="4G", asid_fast_switch=False,
                rootfs=str(rootfs), workdir=str(root), linux_oracle_log=str(oracle),
                no_build=True, timeout=10, graphics_profile="headless", fault=None)
            with mock.patch.object(product_boot, "run_product", return_value=4):
                self.assertEqual(product_graphics.graphics_benchmark_cmd(args), 4)
            self.assertFalse(result.exists())
            self.assertEqual(oracle.read_text(), "oracle")

    def test_graphics_metrics_alias_is_rejected_before_cleanup(self) -> None:
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            rootfs, oracle = root / "rootfs.ext2", root / "linux.log"
            rootfs.write_bytes(b"rootfs")
            oracle.write_text("oracle")
            result = root / "graphics-metrics.json"
            result.hardlink_to(oracle)
            args = SimpleNamespace(accel="kvm", smp=4, memory="4G", asid_fast_switch=False,
                rootfs=str(rootfs), workdir=str(root), linux_oracle_log=str(oracle),
                no_build=True, timeout=10, graphics_profile="headless", fault=None)
            with mock.patch.object(product_boot, "run_product") as run:
                with self.assertRaisesRegex(product_state.ProductError, "aliases"):
                    product_graphics.graphics_benchmark_cmd(args)
                run.assert_not_called()
            self.assertEqual(result.read_text(), "oracle")
            self.assertEqual(oracle.read_text(), "oracle")

    def read(self, relative: str) -> str:
        return (GRAPHICS / relative).read_text()

    def test_common_config_builds_an_ext2_image_against_linux_6_12_headers(self) -> None:
        common = self.read("common.config")
        self.assertIn('BR2_TAR_OPTIONS="--no-same-owner"', common)
        self.assertIn("BR2_TARGET_ROOTFS_EXT2=y", common)
        self.assertNotIn("BR2_ROOTFS_EXT2=y", common)
        self.assertIn("BR2_KERNEL_HEADERS_6_12=y", common)
        self.assertNotIn("SYSTEMD_LOGIND=y", common)

    def test_drm_oracle_uses_libdrm_headers(self) -> None:
        # A drm/ prefix bypasses libdrm and selects Linux 6.12's headers,
        # which lack DRM_IOCTL_SET_CLIENT_NAME.
        source = (ROOT / "tests/guest/graphics/drm-uapi-oracle.c").read_text()
        self.assertNotIn("#include <drm/", source)
        self.assertIn("#include <drm.h>", source)

    def test_flavor_manifest_matches_the_checked_in_fragments_and_overlays(self) -> None:
        manifest: dict[str, str] = {}
        for line in self.read("flavors.env").splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            key, separator, value = line.partition("=")
            self.assertEqual(separator, "=", line)
            manifest[key] = value.strip().strip('"')
        flavors = manifest["FLAVORS"].split()
        self.assertEqual(flavors, [
            "headless-abi-smoke",
            "n305-iris-smoke",
            "q35-graphics-seatd",
            "q35-software-desktop",
            "q35-graphics-benchmark",
            "q35-venus-desktop",
            "q35-graphics-logind",
        ])
        for flavor in flavors:
            self.assertTrue((GRAPHICS / f"{flavor}.fragment").is_file(), flavor)
            key = flavor.upper().replace("-", "_")
            overlay = manifest[f"FLAVOR_{key}_OVERLAY"]
            self.assertTrue((GRAPHICS / "overlay" / overlay).is_dir(), flavor)
            self.assertIn(manifest[f"FLAVOR_{key}_SESSION"], ("seatd", "logind", "headless"))
            backend = manifest[f"FLAVOR_{key}_BACKEND"]
            self.assertIn(
                backend,
                ("headless-backend.so", "drm-backend.so", "none"),
            )
            if backend != "none":
                link = GRAPHICS / "overlay" / overlay / "etc" / "weston" / "weston.ini"
                self.assertTrue(link.is_symlink(), flavor)
                expected = "weston-headless.ini" if backend == "headless-backend.so" else "weston-drm.ini"
                if flavor == "q35-software-desktop":
                    expected = "weston-desktop.ini"
                self.assertEqual(link.readlink(), pathlib.Path(expected), flavor)
        for flavor in manifest["SMOKE_FLAVORS"].split():
            self.assertIn(flavor, flavors)
        for flavor in manifest["CI_CHECK_FLAVORS"].split():
            self.assertIn(flavor, flavors)
        self.assertNotIn("n305-iris-smoke", manifest["CI_CHECK_FLAVORS"].split())

    def test_n305_iris_flavor_overlays_target_stage_and_uses_guest_loader_smoke(self) -> None:
        fragment = self.read("n305-iris-smoke.fragment")
        self.assertIn("overlay/n305-iris-smoke", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_GALLIUM_DRIVER_SOFTPIPE=y", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_GALLIUM_DRIVER_VIRGL=y", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_LLVM=y", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_VULKAN_DRIVER_INTEL=y", fragment)
        self.assertIn("BR2_PACKAGE_INTEL_MEDIADRIVER=y", fragment)
        self.assertIn("BR2_PACKAGE_LIBVA_UTILS=y", fragment)
        self.assertIn("BR2_PACKAGE_LINUX_FIRMWARE_I915=y", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_OPENGL_EGL=y", fragment)
        self.assertIn("BR2_PACKAGE_MESA3D_OPENGL_ES=y", fragment)
        self.assertIn("BR2_PACKAGE_WESTON_HEADLESS=y", fragment)
        self.assertIn("overlay/q35-graphics-seatd", fragment)

        smoke = self.read("overlay/n305-iris-smoke/etc/init.d/S90n305-iris-smoke")
        self.assertIn("loader=/lib/ld-linux-x86-64.so.2", smoke)
        self.assertIn("$loader --list", smoke)
        self.assertIn("/usr/lib64/libgallium-26.1.2.so", smoke)
        self.assertIn("readlink -f /usr/lib/libgallium-26.1.2.so", smoke)
        self.assertIn('echo "$marker"', smoke)
        self.assertIn("/usr/lib/gbm/dri_gbm.so", smoke)
        self.assertIn("LD_BIND_NOW=1 MESA_LOADER_DRIVER_OVERRIDE=iris", smoke)
        self.assertIn("LD_BIND_NOW=1 \"$client\" --loader-only", smoke)
        self.assertIn("INTEL_MESA_LOADER_ONLY dri=iris_dri\\.so extensions=", smoke)
        self.assertIn("renderer=not_tested", smoke)
        self.assertNotIn('$client --execute', smoke)
        mesa_client = (ROOT / "tests/guest/graphics/intel-mesa-smoke.c").read_text()
        loader_only = mesa_client.split("static int loader_only(void) {", 1)[1].split("int main(", 1)[0]
        self.assertIn('const char *path = "/usr/lib/dri/iris_dri.so"', loader_only)
        self.assertIn("dlopen(path, RTLD_NOW | RTLD_LOCAL)", loader_only)
        self.assertIn('dlsym(module, "__driDriverGetExtensions_iris")', loader_only)
        self.assertIn("get_extensions()", loader_only)
        self.assertIn("device=not_opened renderer=not_tested", loader_only)
        self.assertIsNone(re.search(r"\bopen\s*\(", loader_only))
        vulkan_smoke = self.read("overlay/n305-iris-smoke/etc/init.d/S91n305-vulkan-smoke")
        self.assertIn("VK_DRIVER_FILES=\"$icd\"", vulkan_smoke)
        self.assertIn("VK_LOADER_DEBUG=error", vulkan_smoke)
        self.assertIn("vulkaninfo --summary", vulkan_smoke)
        self.assertIn("libvulkan_intel.so", vulkan_smoke)
        self.assertIn("physical_devices=0", vulkan_smoke)
        self.assertIn("Failed to detect any valid GPUs in the current config", vulkan_smoke)
        self.assertIn("vkEnumeratePhysicalDevices' in ICD ", vulkan_smoke)
        self.assertIn("vkEnumeratePhysicalDevices failed with ERROR_INITIALIZATION_FAILED", vulkan_smoke)
        self.assertIn("unexpected_loader_errors", vulkan_smoke)
        self.assertIn("unexpected_vulkaninfo_loader_errors", vulkan_smoke)
        self.assertIn("unexpected_vulkaninfo_errors", vulkan_smoke)
        self.assertIn("unexpected_vulkaninfo_error_lines", vulkan_smoke)
        self.assertNotIn("ERROR_INCOMPATIBLE_DRIVER|no physical device|No GPU", vulkan_smoke)
        vulkan_client = (ROOT / "tests/guest/graphics/intel-vulkan-smoke.c").read_text()
        self.assertIn('const char *path = "/usr/lib/libvulkan_intel.so"', vulkan_client)
        self.assertIn('dlsym(module, "vk_icdGetInstanceProcAddr")', vulkan_client)
        self.assertIn('get_proc_addr(VK_NULL_HANDLE, "vkCreateInstance")', vulkan_client)
        self.assertIn('get_proc_addr(instance, "vkEnumeratePhysicalDevices")', vulkan_client)
        self.assertIn("result != VK_SUCCESS || count != 0", vulkan_client)
        self.assertIn("anv_enumerate=VK_SUCCESS anv_count=0 renderer=not_tested", vulkan_client)
        va_smoke = self.read("overlay/n305-iris-smoke/etc/init.d/S92n305-va-smoke")
        self.assertIn("LIBVA_DRIVER_NAME=iHD", va_smoke)
        self.assertIn("vainfo --display drm", va_smoke)
        self.assertIn("iHD_drv_video.so", va_smoke)
        q35_smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        self.assertIn("grep -qx n305-iris-smoke /etc/thekernel-graphics-flavor && exit 0", q35_smoke)
        session = self.read("overlay/common/usr/local/bin/graphics-session")
        self.assertIn("elif grep -qx n305-iris-smoke /etc/thekernel-graphics-flavor", session)

    def test_iris_stage_argument_is_scoped_to_n305_flavor_and_check_needs_no_stage(self) -> None:
        script = ROOT / "tools/build/build-graphics-rootfs.sh"
        subprocess.run([script, "--flavor", "n305-iris-smoke", "--check"], cwd=ROOT, check=True)
        result = subprocess.run(
            [script, "--flavor", "q35-graphics-seatd", "--mesa-iris-stage", "/not/a/stage", "--check"],
            cwd=ROOT, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("--mesa-iris-stage is only valid for n305-iris-smoke", result.stderr)

        with test_tmpdir() as directory:
            result = subprocess.run(
                [script, "--flavor", "n305-iris-smoke", "--output", str(pathlib.Path(directory) / "out")],
                cwd=ROOT, capture_output=True, text=True,
            )
        self.assertEqual(result.returncode, 2)
        self.assertIn("--mesa-iris-stage is required for n305-iris-smoke builds", result.stderr)

    def test_seatd_init_waits_for_the_socket_before_weston_starts(self) -> None:
        seatd = self.read("overlay/common/etc/init.d/S70seatd")
        self.assertIn("while [ ! -S /run/seatd.sock ]", seatd)

    def test_weston_prepares_shared_x11_socket_directory_before_dropping_privileges(self) -> None:
        weston = self.read("overlay/common/etc/init.d/S80weston")
        prepare = (
            "    mkdir -p /tmp/.X11-unix\n"
            "    chown root:root /tmp/.X11-unix\n"
            "    chmod 1777 /tmp/.X11-unix\n"
        )
        self.assertIn(prepare, weston)
        self.assertLess(weston.index(prepare), weston.index('start-stop-daemon -S'))

    def test_weston_readiness_requires_live_process_and_socket_with_bounded_wait(self) -> None:
        weston = self.read("overlay/common/etc/init.d/S80weston")
        functions = weston[weston.index("running() {"):weston.index('case "${1:-}" in')]
        with test_tmpdir() as directory, socket.socket(socket.AF_UNIX) as listener:
            root = pathlib.Path(directory)
            listener.bind(str(root / "ready"))
            for kind, alive, expected, waits in (
                ("socket", True, 0, 0),
                ("socket", False, 1, 0),
                ("file", True, 1, 20),
                ("absent", True, 1, 20),
                ("delayed", True, 0, 2),
            ):
                with self.subTest(kind=kind, alive=alive):
                    path = root / "wayland-0"
                    path.unlink(missing_ok=True)
                    if kind == "socket":
                        path.symlink_to(root / "ready")
                    elif kind == "file":
                        path.touch()
                    setup = f"RUNTIME_DIR={shlex.quote(str(root))}\n" + functions
                    setup += "pid_from_file() { echo 123; }\n"
                    setup += f"running() {{ {'true' if alive else 'false'}; }}\n"
                    setup += "sleep() { echo wait; "
                    if kind == "delayed":
                        setup += '[ "$tries" -ne 2 ] || ln -s "$RUNTIME_DIR/ready" "$RUNTIME_DIR/wayland-0"; '
                    setup += "}\nwait_for_ready\n"
                    result = subprocess.run(["sh"], input=setup, text=True, capture_output=True)
                    self.assertEqual(result.returncode, expected, result.stderr)
                    self.assertEqual(result.stdout.splitlines().count("wait"), waits)

    def test_graphics_session_reports_failure_before_weston_exec(self) -> None:
        source = self.read("overlay/common/usr/local/bin/graphics-session")
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            runtime, home = root / "runtime", root / "home"
            runtime.mkdir(mode=0o700)
            home.mkdir()
            (home / ".config").write_text("not a directory")
            flavor = root / "flavor"
            flavor.write_text("q35-software-desktop\n")
            source = source.replace("runtime_dir=/run/user/$(id -u)", f"runtime_dir={shlex.quote(str(runtime))}")
            source = source.replace("export HOME=/var/lib/weston", f"export HOME={shlex.quote(str(home))}")
            source = source.replace("/etc/thekernel-graphics-flavor", shlex.quote(str(flavor)))
            # This fixture has no 3D device; reach the intended mkdir failure
            # without depending on the guest-only capability probe binary.
            source = source.replace("/usr/local/bin/q35-virgl-render-oracle", "false")
            # Host CI can run as root; retain the runtime owner/mode validation.
            source = source.replace('[ "$(id -u)" -ne 0 ]', "true")
            result = subprocess.run(["sh"], input=source, text=True, capture_output=True,
                env={key: value for key, value in os.environ.items() if key != "XDG_CONFIG_HOME"})
            self.assertNotEqual(result.returncode, 0)
            log = (runtime / "graphics-session.log").read_text()
            self.assertIn("mkdir:", log)
            self.assertIn("graphics-session failed during desktop user configuration", log)

    def test_software_sessions_select_pixman_and_seatd_verifies_it(self) -> None:
        session = self.read("overlay/common/usr/local/bin/graphics-session")
        self.assertIn("q35-(graphics-seatd|graphics-benchmark|software-desktop|venus-desktop)", session)
        self.assertIn("/usr/local/bin/q35-virgl-render-oracle --supports-virgl", session)
        self.assertIn('0) set -- "$@" --renderer=gl ;;', session)
        self.assertIn('1) set -- "$@" --renderer=pixman ;;', session)
        self.assertIn('*) echo "Virgl capability probe failed', session)
        self.assertIn("elif grep -qx n305-iris-smoke", session)
        self.assertIn(
            'set -- --config=/etc/weston/weston.ini --socket=wayland-0 '
            '--log="$XDG_RUNTIME_DIR/weston.log"', session,
        )
        self.assertIn('exec weston "$@"', session)
        smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        renderer_check = smoke.index("grep -Fq 'Using Pixman renderer'")
        self.assertLess(renderer_check, smoke.index("export THEKERNEL_GRAPHICS_SMOKE_EXIT=1"))
        self.assertIn('state=FAIL reason=pixman_renderer', smoke)

    def test_benchmark_flavor_selects_only_a_probed_renderer(self) -> None:
        session = self.read("overlay/common/usr/local/bin/graphics-session")
        for probe_status, renderer in ((0, "gl"), (1, "pixman"), (2, None)):
            with self.subTest(probe_status=probe_status), test_tmpdir() as directory:
                root = pathlib.Path(directory)
                flavor, runtime = root / "flavor", root / "runtime"
                flavor.write_text("q35-graphics-benchmark\n")
                runtime.mkdir(mode=0o700)
                fixture = session.replace("runtime_dir=/run/user/$(id -u)",
                                          f"runtime_dir={shlex.quote(str(runtime))}")
                fixture = fixture.replace("/etc/thekernel-graphics-flavor", shlex.quote(str(flavor)))
                fixture = fixture.replace("/usr/local/bin/q35-virgl-render-oracle", "capability")
                fixture = fixture.replace('[ "$(id -u)" -ne 0 ]', "true")
                fixture = fixture.replace('exec weston "$@"', 'printf "%s\\n" "$@"')
                probe = f'capability() {{ [ "$1" = --supports-virgl ] || return 2; return {probe_status}; }}\n'
                result = subprocess.run(["sh"], input=probe + fixture, text=True, capture_output=True)
                log = (runtime / "graphics-session.log").read_text()
                if renderer is None:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("Virgl capability probe failed", log)
                    self.assertNotIn("--renderer=", log)
                else:
                    self.assertEqual(result.returncode, 0, log)
                    self.assertIn(f"--renderer={renderer}", log.splitlines())

    def test_virtgpu_renderer_routing_uses_real_capsets_not_rendernode_presence(self) -> None:
        oracle = self.read("q35-virgl-render-oracle.c")
        self.assertIn("VIRTGPU_PARAM_3D_FEATURES", oracle)
        self.assertIn("VIRTGPU_PARAM_SUPPORTED_CAPSET_IDs", oracle)
        self.assertIn("VIRTGPU_DRM_CAPSET_VIRGL2", oracle)
        self.assertIn("VIRTGPU_DRM_CAPSET_VENUS", oracle)
        # Mesa 26.1.2 uses GET_CAPS version 0 for Virgl/Virgl2 and Venus.
        self.assertIn(".cap_set_ver = 0", oracle)
        self.assertNotIn(".cap_set_ver = 1", oracle)
        self.assertEqual(oracle.count("probe_virgl_capability(fd)"), 2)
        self.assertIn("probe_capset(fd, VIRTGPU_DRM_CAPSET_VENUS)", oracle)
        self.assertIn('"--supports-virgl"', oracle)
        self.assertIn('"--supports-venus"', oracle)
        probe_dispatch = oracle[
            oracle.index("if (supports_virgl || supports_venus)"):
            oracle.index('if (fd < 0)\n        return fail("render_node")')
        ]
        self.assertNotIn("DRM_IOCTL_MODE_GETRESOURCES", probe_dispatch)
        self.assertNotIn("probe_prime", probe_dispatch)
        virgl_probe = oracle[
            oracle.index("static struct capability_result probe_virgl_capability"):
            oracle.index("/* Venus is a Vulkan capset")
        ]
        self.assertNotIn("DRM_IOCTL_MODE_GETRESOURCES", virgl_probe)
        self.assertNotIn("probe_prime", virgl_probe)
        self.assertIn("CAPABILITY_ERROR", oracle)
        self.assertIn("errno != EACCES", oracle)
        self.assertIn("probe_prime(fd) < 0", oracle)
        self.assertIn("probe_sync_file(fd) < 0", oracle)

        kmscube = self.read("overlay/q35-software-desktop/etc/init.d/S75q35-virgl-kmscube")
        self.assertIn("--supports-virgl", kmscube)
        self.assertNotIn("[ -c /dev/dri/renderD128 ] || exit 0", kmscube)
        smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        self.assertIn("--supports-venus", smoke)
        self.assertIn("--supports-virgl", smoke)
        self.assertNotIn("if [ ! -c /dev/dri/renderD128 ]; then", smoke)
        venus_smoke = self.read("overlay/q35-venus-desktop/etc/init.d/S90q35-venus-smoke")
        self.assertIn("--supports-venus", venus_smoke)
        guest_tools = self.read("build-guest-tools.sh")
        self.assertIn('"$source_dir/config/graphics/q35-virgl-render-oracle.c"', guest_tools)

    def test_xwayland_glamor_uses_virgl_capability_and_fails_on_probe_error(self) -> None:
        # Xwayland treats any defined XWAYLAND_NO_GLAMOR as disabled; exercise
        # both the accelerated and software-only outcomes through a stub query.
        for wrapper in (
            "overlay/common/usr/local/bin/thekernel-xwayland-glamor",
            "overlay/q35-software-desktop/usr/local/bin/thekernel-desktop-xwayland",
        ):
            with self.subTest(wrapper=wrapper):
                setup = self.read(wrapper).split("exec /usr/bin/Xwayland", 1)[0]
                with test_tmpdir() as directory:
                    root = pathlib.Path(directory)
                    probe = root / "q35-virgl-render-oracle"
                    probe.write_text('#!/bin/sh\nexit "$VIRGL_PROBE_STATUS"\n')
                    probe.chmod(0o755)
                    setup = setup.replace(
                        "/usr/local/bin/q35-virgl-render-oracle", shlex.quote(str(probe)),
                    )
                    for status, expected in (("0", "unset"), ("1", "1")):
                        result = subprocess.run(
                            ["sh"], input=setup + 'printf "%s" "${XWAYLAND_NO_GLAMOR-unset}"\n',
                            env={**os.environ, "VIRGL_PROBE_STATUS": status,
                                 "XWAYLAND_NO_GLAMOR": "1"},
                            text=True, capture_output=True, check=True,
                        )
                        with self.subTest(status=status):
                            self.assertEqual(result.stdout, expected)
                    failed = subprocess.run(
                        ["sh"], input=setup, env={**os.environ, "VIRGL_PROBE_STATUS": "2"},
                        text=True, capture_output=True,
                    )
                    self.assertEqual(failed.returncode, 1)
                    self.assertIn("Virgl capability probe failed", failed.stderr)

    def test_desktop_file_launches_preserve_relative_paths_and_browser_arguments(self) -> None:
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            home, documents = root / "home", root / "documents"
            home.mkdir()
            documents.mkdir()
            recorder = root / "record"
            recorder.write_text('#!/bin/sh\nprintf "%s\\n" "$PWD" "$@"\n')
            recorder.chmod(0o755)
            wrapper = self.read("overlay/q35-software-desktop/usr/local/bin/thekernel-desktop-app")
            wrapper = wrapper.replace("export HOME=/var/lib/weston", f"export HOME={shlex.quote(str(home))}")
            wrapper = wrapper.replace("/usr/bin/xedit", shlex.quote(str(recorder)))
            wrapper = wrapper.replace("/usr/bin/dbus-run-session", shlex.quote(str(recorder)))
            cookie_file = home / ".local/share/webkitgtk-4.1/MiniBrowser/cookies.sqlite"
            browser_prefix = ["--", "/usr/bin/MiniBrowser", "--enable-sandbox", f"--cookies-file={cookie_file}"]
            for app, arguments, expected in (
                ("editor", ["relative file.py"], ["relative file.py"]),
                ("browser", ["https://example.test/?a=1&b=2"],
                    [*browser_prefix, "https://example.test/?a=1&b=2"]),
                ("browser", [], [*browser_prefix, "about:blank"]),
            ):
                with self.subTest(app=app, arguments=arguments):
                    result = subprocess.run(["sh", "-s", "--", app, *arguments], input=wrapper,
                        cwd=documents, env={key: value for key, value in os.environ.items() if key != "XDG_DATA_HOME"},
                        text=True, capture_output=True, check=True)
                    self.assertEqual(result.stdout.splitlines(), [str(documents), *expected])
                    if app == "browser":
                        self.assertTrue(cookie_file.parent.is_dir())

    def test_desktop_stop_waits_for_audio_even_when_weston_has_exited(self) -> None:
        script = self.read("overlay/common/etc/init.d/S80weston")
        functions = script[script.index("running() {"):script.index('case "${1:-}" in')]
        for stuck in (False, True):
            with self.subTest(stuck=stuck):
                # `start-stop-daemon` cannot be stubbed as a shell function:
                # a hyphen is not valid in a POSIX function name, and dash
                # (Debian's /bin/sh, so the CI image's) rejects it with a
                # syntax error that bash silently accepts.  The stub is an
                # executable on PATH instead, and the countdown it shares with
                # the script under test lives in a file.
                stubs = pathlib.Path(self.enterContext(test_tmpdir()))
                (stubs / "remaining").write_text("2\n")
                stub = stubs / "start-stop-daemon"
                stub.write_text('''#!/bin/sh
case " $* " in
    *" -t "*)
        remaining=$(cat "$STUBS/remaining")
        [ "$remaining" -gt 0 ] || exit 1
        [ "$stuck" = yes ] || echo $((remaining - 1)) > "$STUBS/remaining"
        exit 0 ;;
    *) echo audio-stop ;;
esac
''')
                stub.chmod(0o755)
                harness = '''
set -eu
WESTON_HOME_MOUNT=/persistent-home
USER=weston
PIDFILE=/unused
sleep() { echo wait; }
'''
                harness += functions
                harness += "\npid_from_file() { return 1; }\nrm() { :; }\nstop\n"
                env = {**os.environ, "PATH": f"{stubs}:{os.environ['PATH']}",
                       "STUBS": str(stubs), "stuck": "yes" if stuck else "no"}
                result = subprocess.run(["sh"], input=harness, text=True, capture_output=True, env=env)
                self.assertEqual(result.returncode, 1 if stuck else 0)
                self.assertEqual(result.stdout.splitlines().count("wait"), 10 if stuck else 2)
                self.assertIn("audio-stop", result.stdout)
                if stuck:
                    self.assertIn("PulseAudio did not stop", result.stderr)

    def test_desktop_seeds_standard_user_directories_without_replacing_user_choices(self) -> None:
        session = self.read("overlay/common/usr/local/bin/graphics-session")
        start = session.index("    config_dir=")
        # End at the user-directory guard, rather than including unrelated
        # audio setup whose own conditional does not belong in this fixture.
        end = session.index("\n    fi\n", start) + len("\n    fi\n")
        setup = session[start:end]
        template = GRAPHICS / "overlay/q35-software-desktop/etc/xdg/user-dirs.dirs"
        setup = setup.replace("/etc/xdg/user-dirs.dirs", shlex.quote(str(template)))
        with test_tmpdir() as directory:
            config = pathlib.Path(directory) / "config"
            env = {**os.environ, "XDG_CONFIG_HOME": str(config)}
            subprocess.run(["sh", "-eu"], input=setup, env=env, text=True, check=True)
            user_dirs = config / "user-dirs.dirs"
            self.assertEqual(user_dirs.read_text(), template.read_text())
            user_dirs.write_text('XDG_DOWNLOAD_DIR="$HOME/My Downloads"\n')
            subprocess.run(["sh", "-eu"], input=setup, env=env, text=True, check=True)
            self.assertEqual(user_dirs.read_text(), 'XDG_DOWNLOAD_DIR="$HOME/My Downloads"\n')

    def test_weston_smoke_verifies_initialized_drm_backend_and_device(self) -> None:
        smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        self.assertNotIn('/environ', smoke)
        self.assertNotIn("grep -q 'drm-backend.so'", smoke)
        self.assertIn('report_weston_failure pixman_client_exit', smoke)
        self.assertIn("Seat opened with backend 'seatd'", smoke)
        session = self.read("overlay/common/usr/local/bin/graphics-session")
        self.assertIn("export LIBSEAT_BACKEND=seatd", session)
        backend = smoke.index("grep -Fq 'initializing drm backend'")
        self.assertLess(smoke.index("weston_log=$XDG_RUNTIME_DIR/weston.log"), backend)
        self.assertIn(
            "grep -Fq 'initializing drm backend' \"$weston_log\" &&\n"
            "    grep -Fq 'using /dev/dri/card0' \"$weston_log\" || report_weston_failure drm_backend",
            smoke,
        )

    def test_shm_pointer_listener_handles_every_event_in_bound_version_five(self) -> None:
        client = self.read("q35-wayland-shm-client.c")
        self.assertIn("version < 5 ? version : 5", client)
        listener = client.split("static const struct wl_pointer_listener pointer_listener =", 1)[1].split("};", 1)[0]
        for event in ("enter", "leave", "motion", "button", "axis", "frame", "axis_source", "axis_stop", "axis_discrete"):
            with self.subTest(event=event):
                self.assertIn(f".{event} = pointer_{event}", listener)

    def test_shm_client_creates_buffers_in_the_private_runtime_directory(self) -> None:
        client = self.read("q35-wayland-shm-client.c")
        self.assertIn('getenv("XDG_RUNTIME_DIR")', client)
        self.assertIn('!runtime_dir || !*runtime_dir', client)
        self.assertIn('"%s/thekernel-wl-shm-XXXXXX", runtime_dir', client)
        self.assertIn('(size_t)length >= sizeof(name)', client)
        self.assertNotIn('char name[] = "/thekernel-wl-shm-', client)
        self.assertIn('unlink(name)', client)

    def test_guest_uapi_oracles_fail_loudly_and_run_before_the_ready_marker(self) -> None:
        smoke = self.read("overlay/common/usr/local/bin/graphics-abi-smoke")
        self.assertLess(smoke.index("/usr/local/bin/drm-uapi-oracle"), smoke.index("echo 'THEKERNEL_GRAPHICS_ABI_SMOKE_READY'"))
        self.assertLess(smoke.index("/usr/local/bin/evdev-uapi-oracle"), smoke.index("echo 'THEKERNEL_GRAPHICS_ABI_SMOKE_READY'"))
        q35_smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        self.assertLess(q35_smoke.index("/usr/local/bin/drm-uapi-oracle"), q35_smoke.index("q35-wayland-shm-client"))
        self.assertLess(q35_smoke.index("/usr/local/bin/evdev-uapi-oracle"), q35_smoke.index("q35-wayland-shm-client"))
        drm_oracle = (ROOT / "tests/guest/graphics/drm-uapi-oracle.c").read_text()
        self.assertIn('strcmp(state, "FAIL") == 0', drm_oracle)
        self.assertIn("return failures == 0 ? 0 : 1", drm_oracle)
        evdev_oracle = (ROOT / "tests/guest/graphics/evdev-uapi-oracle.c").read_text()
        self.assertIn('result("evdev.open", "FAIL"', evdev_oracle)
        self.assertIn("bit_bytes == (int)sizeof(unsigned long)", evdev_oracle)
        self.assertIn("ioctl(fd, EVIOCGRAB, 1)", evdev_oracle)
        self.assertIn("ioctl(fd, EVIOCGRAB, 0)", evdev_oracle)
        self.assertNotIn("EVIOCGRAB, &", evdev_oracle)
        self.assertIn('result("evdev.grab_duplicate", "FAIL"', evdev_oracle)
        self.assertIn('result("evdev.grab_unowned_release", "FAIL"', evdev_oracle)
        self.assertIn("return failures == 0 ? 0 : 1", evdev_oracle)

    def test_intel_bcs_client_is_shared_by_shell_and_graphics_images(self) -> None:
        source = ROOT / "tests/guest/tools/intel-bcs-smoke.c"
        header = ROOT / "tests/guest/tools/intel-rcs-page.h"
        client = source.read_text()
        builder = (GRAPHICS / "build-guest-tools.sh").read_text()
        rootfs_wrapper = (ROOT / "tools/build/build-graphics-rootfs.sh").read_text()

        self.assertTrue(header.is_file())
        self.assertIn("#include <drm.h>", client)
        self.assertIn("#include <i915_drm.h>", client)
        self.assertIn('#include "intel-rcs-page.h"', client)
        self.assertIn('"$source_dir/tests/guest/tools/intel-bcs-smoke.c"', builder)
        self.assertIn('"$target/usr/local/bin/intel-bcs-smoke"', builder)
        self.assertIn('-I"$STAGING_DIR/usr/include/libdrm"', builder)
        shell_builder = (ROOT / "tools/build/build-rootfs.sh").read_text()
        self.assertIn('pkg-config --cflags libdrm', shell_builder)
        self.assertIn('"${tool_cflags[@]}" "$source"', shell_builder)
        self.assertIn('printf \'%s\\n\' intel-bcs-smoke', rootfs_wrapper)
        self.assertIn('"$REPO_ROOT/tests/guest/tools/intel-bcs-smoke.c"', rootfs_wrapper)
        self.assertIn('"$REPO_ROOT/tests/guest/tools/intel-rcs-page.h"', rootfs_wrapper)
        self.assertIn('[ -x "$target/usr/local/bin/intel-bcs-smoke" ]', rootfs_wrapper)
        self.assertFalse((ROOT / "tests/guest/graphics/intel-bcs-smoke.c").exists())

    def test_intel_bcs_client_compiles_against_libdrm(self) -> None:
        if not shutil.which("pkg-config") or subprocess.run(
                ["pkg-config", "--exists", "libdrm"], check=False).returncode:
            if os.environ.get("THEKERNEL_DEV_CONTAINER") == "1":
                self.fail("the development image must provide libdrm headers")
            self.skipTest("libdrm development headers are not installed")
        flags = shlex.split(subprocess.check_output(
            ["pkg-config", "--cflags", "libdrm"], text=True))
        with test_tmpdir() as directory:
            client = pathlib.Path(directory) / "intel-bcs-smoke"
            subprocess.run(["gcc", "-O2", "-static", "-std=c11", "-Wall",
                            "-Wextra", "-Werror", *flags,
                            str(ROOT / "tests/guest/tools/intel-bcs-smoke.c"),
                            "-o", str(client)], check=True, capture_output=True)
            # No DRM node or explicit execute mode: only exercise its inert usage path.
            result = subprocess.run([str(client)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn("usage: intel-bcs-smoke", result.stderr)

    def test_n305_graphics_builder_reuses_base_and_optional_iris_guest_check(self) -> None:
        builder = (ROOT / "tools/build/build-n305-graphics-rootfs.sh").read_text()
        runtime_stager = (GRAPHICS / "stage-n305-mesa-runtime.sh").read_text()
        guest_tools = (GRAPHICS / "build-guest-tools.sh").read_text()
        self.assertIn('"$SOURCE/host/bin/x86_64-buildroot-linux-gnu-gcc"', builder)
        self.assertIn('"$SOURCE/host/x86_64-buildroot-linux-gnu/sysroot"', builder)
        self.assertIn('"$REPO/config/graphics/build-guest-tools.sh" "$OUT/stage"', builder)
        self.assertIn('--mesa-iris-stage "$MESA_IRIS_STAGE"', builder)
        self.assertIn('stage-n305-mesa-runtime.sh', builder)
        self.assertIn('S90n305-iris-smoke', runtime_stager)
        self.assertIn('n305-iris-loader-smoke', runtime_stager)
        self.assertIn('usr/lib/dri/libdril_dri.so', runtime_stager)
        self.assertIn('usr/lib/dri/iris_dri.so', runtime_stager)
        self.assertIn('__driDriverGetExtensions_iris', runtime_stager)
        self.assertIn('intel_icd.x86_64.json', runtime_stager)
        self.assertIn('n305-anv-loader-smoke', runtime_stager)
        self.assertIn('"-lgbm -lEGL -lGLESv2 -ldl"', guest_tools)
        self.assertIn('libraries="-lvulkan -ldl"', guest_tools)
        self.assertIn("q35-graphics-seatd", builder)

    def test_graphics_smoke_hands_an_existing_rootfs_to_the_drive_transport_without_building(self) -> None:
        with test_tmpdir() as directory:
            rootfs = pathlib.Path(directory) / "graphics-rootfs.ext2"
            rootfs.write_bytes(b"rootfs")
            screenshot = pathlib.Path(directory) / "graphics.ppm"
            args = thekernel.build_parser().parse_args([
                "test", "--suite", "graphics", "--no-build", "--rootfs", str(rootfs),
                "--screenshot", str(screenshot),
            ])
            calls: dict[str, object] = {}
            with mock.patch.object(product_build, "build_kernel", side_effect=AssertionError("--no-build invoked build_kernel")), \
                    mock.patch.object(product_boot, "run_product", side_effect=lambda _, spec: calls.update(spec=spec) or 0):
                self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
        spec = calls["spec"]
        self.assertEqual(spec.rootfs, rootfs.resolve())
        self.assertEqual(spec.rootfs_transport, "drive")

    def test_piglit_desktop_gl_contract_keeps_complete_tests_and_uses_buildroots_cli(self) -> None:
        smoke = self.read("overlay/q35-software-desktop/etc/init.d/S90q35-weston-smoke")
        self.assertIn(
            "start-stop-daemon -S -x /usr/local/bin/q35-virgl-workloads -c weston",
            smoke.splitlines(),
        )
        piglit = self.read("overlay/q35-software-desktop/usr/local/bin/q35-piglit-quick")
        self.assertIn("runner=/usr/bin/piglit", piglit)
        self.assertIn('-p wayland -1 --log-level verbose --timeout 60 quick "$results"', piglit)
        self.assertIn("q35-piglit-result-check", piglit)
        self.assertNotIn("piglit-runner", piglit)

    def test_software_graphics_profiles_use_softpipe_without_triggering_buildroot_legacy(self) -> None:
        profiles = (
            "common.config",
            "q35-software-desktop.fragment",
            "q35-graphics-seatd.fragment",
            "q35-graphics-benchmark.fragment",
        )
        for profile in profiles:
            contents = self.read(profile)
            self.assertIn("BR2_PACKAGE_MESA3D_GALLIUM_DRIVER_SOFTPIPE=y", contents)
            self.assertNotIn("BR2_PACKAGE_MESA3D_GALLIUM_DRIVER_SWRAST", contents)
            self.assertNotIn("BR2_LEGACY=y", contents)

    def test_logind_preflight_accepts_indented_vt_handoff_commands(self) -> None:
        cycle = self.read("overlay/q35-graphics-logind/usr/local/bin/thekernel-logind-cycle")
        session = self.read("overlay/q35-graphics-logind/usr/local/bin/thekernel-sway-session")
        self.assertIn('    chvt "$tty"', cycle)
        self.assertIn('    loginctl activate "$session"', cycle)
        self.assertIn('while [ "$cycle" -lt 1 ]', cycle)
        self.assertNotIn("inactive_fd_not_revoked", cycle)
        self.assertIn('rotate_lease "$active_state"', cycle)
        self.assertIn('lease_request "$active_old_dir"', cycle)
        self.assertIn('lease_request "$fresh_lease_dir"', cycle)
        self.assertIn("start_lease()", session)
        self.assertIn('lease.current.next', session)
        subprocess.run(
            [
                ROOT / "tools/build/build-graphics-rootfs.sh",
                "--flavor",
                "q35-graphics-logind",
                "--check",
            ],
            cwd=ROOT,
            check=True,
        )

    def test_buildroot_version_accepts_exported_assignment_and_rejects_mismatch(self) -> None:
        with test_tmpdir() as directory:
            work = pathlib.Path(directory)
            source = work / "buildroot"
            source.mkdir()
            for declaration, accepted in (
                ("BR2_VERSION = 2026.05.2", True),
                ("  export BR2_VERSION := 2026.05.2", True),
                ("export BR2_VERSION := 2026.05.1", False),
                ("# BR2_VERSION is absent", False),
            ):
                with self.subTest(declaration=declaration):
                    (source / "Makefile").write_text(declaration + "\n")
                    # Stop at the next preflight check so no package build runs.
                    result = subprocess.run([
                        ROOT / "tools/build/build-graphics-rootfs.sh",
                        "--flavor", "q35-software-desktop",
                        "--buildroot-dir", str(source),
                        "--output", str(work / "output"),
                        "--download-dir", str(work / "downloads"),
                        "--host-deps-dir", str(work / "missing-host-deps"),
                    ], cwd=ROOT, capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    if accepted:
                        self.assertIn("local Buildroot Perl modules unavailable", result.stderr)
                        self.assertNotIn("Buildroot version mismatch", result.stderr)
                    else:
                        self.assertIn("Buildroot version mismatch", result.stderr)

    def test_product_cli_accepts_an_existing_graphics_rootfs(self) -> None:
        args = thekernel.build_parser().parse_args([
            "run", "--no-build", "--rootfs", "/tmp/graphics-rootfs.ext2",
        ])
        self.assertEqual(args.rootfs, "/tmp/graphics-rootfs.ext2")

    def test_graphics_smoke_configures_one_marker_for_qmp_and_stop(self) -> None:
        args = thekernel.build_parser().parse_args([
            "test", "--suite", "graphics", "--no-build", "--rootfs", "/tmp/graphics-rootfs.ext2",
            "--screenshot", "/tmp/graphics.ppm",
        ])
        calls: dict[str, object] = {}
        with mock.patch.object(pathlib.Path, "is_file", lambda _self: True), \
                mock.patch.object(product_boot, "run_product", side_effect=lambda _, spec: calls.update(spec=spec) or 0):
            self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
        spec = calls["spec"]
        self.assertEqual(spec.stop_after_marker, "THEKERNEL_GRAPHICS_ABI_SMOKE_READY")
        self.assertEqual(spec.qmp_screenshot_after_marker, "THEKERNEL_GRAPHICS_ABI_SMOKE_READY")
        self.assertEqual(spec.graphics_profile, "headless")
        self.assertEqual(spec.rootfs_transport, "drive")

    def test_n305_iris_smoke_uses_existing_graphics_runner_without_renderer_claim(self) -> None:
        args = thekernel.build_parser().parse_args([
            "test", "--suite", "graphics", "--no-build", "--rootfs", "/tmp/n305-iris.ext2",
            "--screenshot", "/tmp/n305-iris.ppm", "--flavor", "n305-iris-smoke",
        ])
        calls: dict[str, object] = {}
        with mock.patch.object(pathlib.Path, "is_file", return_value=True), \
                mock.patch.object(product_boot, "run_product", side_effect=lambda _, spec: calls.update(spec=spec) or 0):
            self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
        spec = calls["spec"]
        self.assertEqual(spec.stop_after_marker, "THEKERNEL_N305_IRIS_MESA_LOADER_READY")
        self.assertEqual(spec.graphics_profile, "headless")
        self.assertEqual(spec.rootfs_transport, "drive")
        self.assertIsNone(spec.qmp_screenshot_size)

    def test_q35_headless_graphics_smoke_keeps_the_software_marker_and_pixel_oracle(self) -> None:
        screenshot = pathlib.Path("/tmp/graphics.ppm").resolve()
        args = thekernel.build_parser().parse_args([
            "test", "--suite", "graphics", "--no-build", "--rootfs", "/tmp/graphics-rootfs.ext2",
            "--screenshot", str(screenshot), "--flavor", "q35-graphics-seatd",
            "--graphics-profile", "headless",
        ])
        calls: dict[str, object] = {}
        with mock.patch.object(pathlib.Path, "is_file", lambda _self: True), \
                mock.patch.object(product_boot, "run_product", side_effect=lambda _, spec: calls.update(spec=spec) or 0):
            self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
        spec = calls["spec"]
        self.assertIsNone(spec.stop_after_marker)
        self.assertEqual(spec.completion_after_shutdown, "THEKERNEL_Q35_SOFTWARE_SMOKE_COMPLETE")
        self.assertEqual(len(spec.qmp_checkpoints), 5)
        self.assertEqual(spec.qmp_checkpoints[0].screenshot, screenshot)
        self.assertIsNotNone(spec.qmp_checkpoints[-2].screenshot)
        self.assertEqual(spec.qmp_checkpoints[-1].input_events[0][0]["data"]["key"]["data"], "f12")
        self.assertIsNone(spec.qmp_screenshot)
        self.assertIsNone(spec.qmp_screenshot_after_marker)
        self.assertIsNone(spec.qmp_screenshot_size)
        self.assertEqual(spec.qmp_screenshot_color_blocks, ())
        self.assertEqual(spec.qmp_checkpoints[0].screenshot_after_marker, "THEKERNEL_Q35_WESTON_READY")
        self.assertEqual(spec.qmp_checkpoints[0].screenshot_size, (800, 600))
        self.assertEqual(spec.qmp_checkpoints[0].screenshot_color_blocks[0].rgb, (255, 0, 0))

    def test_checkpointed_graphics_smokes_only_plan_unique_screenshot_outputs(self) -> None:
        from tools.qemu_runner.runner import _validate_output_destinations

        for flavor, graphics_profile in (
            ("q35-graphics-seatd", "headless"),
            ("q35-graphics-logind", "headless"),
        ):
            with self.subTest(flavor=flavor), test_tmpdir() as directory:
                root = pathlib.Path(directory)
                rootfs = root / "graphics-rootfs.ext2"
                rootfs.write_bytes(b"rootfs")
                screenshot = root / "graphics.ppm"
                args = thekernel.build_parser().parse_args([
                    "test", "--suite", "graphics", "--no-build", "--rootfs", str(rootfs),
                    "--screenshot", str(screenshot), "--flavor", flavor,
                    "--graphics-profile", graphics_profile,
                ])
                calls: dict[str, object] = {}
                with mock.patch.object(product_boot, "run_product", side_effect=lambda _, spec: calls.update(spec=spec) or 0), \
                        mock.patch.object(product_build, "build_kernel", side_effect=AssertionError("--no-build invoked build_kernel")):
                    self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)

                spec = calls["spec"]
                self.assertTrue(spec.qmp_checkpoints)
                self.assertIsNone(spec.qmp_screenshot)
                self.assertTrue(any(checkpoint.screenshot == screenshot
                                    for checkpoint in spec.qmp_checkpoints))
                screenshot_outputs = tuple(
                    (f"QMP checkpoint screenshot {index}", checkpoint.screenshot)
                    for index, checkpoint in enumerate(spec.qmp_checkpoints)
                    if checkpoint.screenshot is not None
                )
                self.assertTrue(screenshot_outputs)
                self.assertEqual(
                    len(_validate_output_destinations(screenshot_outputs, protected_paths=())),
                    len(screenshot_outputs),
                )

    def test_graphics_smoke_forwards_gdb_without_losing_input_checkpoints(self) -> None:
        args = thekernel.build_parser().parse_args([
            "test", "--suite", "graphics", "--no-build", "--gdb",
            "--rootfs", "/unused/rootfs.ext2", "--screenshot", "/unused/frame.ppm",
            "--flavor", "q35-graphics-seatd", "--graphics-profile", "headless",
        ])
        with mock.patch.object(pathlib.Path, "is_file", return_value=True), \
                mock.patch.object(product_boot, "run_product", return_value=0) as run_product:
            self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
        spec = run_product.call_args.args[1]
        self.assertTrue(spec.gdb)
        self.assertEqual(len(spec.qmp_checkpoints), 5)

    def test_virgl_profiles_keep_the_same_full_marker_and_pixel_oracle(self) -> None:
        for profile in ("virgl-interactive", "virgl-headless"):
            with self.subTest(profile=profile):
                args = thekernel.build_parser().parse_args([
                    "test", "--suite", "graphics", "--no-build", "--rootfs", "/unused/rootfs.ext2",
                    "--screenshot", "/unused/graphics.ppm", "--flavor", "q35-graphics-seatd",
                    "--graphics-profile", profile, "--timeout", "7200",
                ])
                with mock.patch.object(pathlib.Path, "is_file", return_value=True), \
                        mock.patch.object(product_boot, "run_product", return_value=0) as run_product:
                    self.assertEqual(product_graphics.graphics_smoke_cmd(args), 0)
                spec = run_product.call_args.args[1]
                self.assertEqual(spec.stop_after_marker, "THEKERNEL_Q35_VIRGL_READY")
                self.assertIsNone(spec.qmp_screenshot)
                self.assertIsNone(spec.qmp_screenshot_after_marker)
                self.assertIsNone(spec.qmp_screenshot_size)
                self.assertEqual((spec.graphics_width, spec.graphics_height), (800, 600))
                self.assertEqual(spec.qmp_screenshot_color_blocks, ())
                self.assertEqual(spec.qmp_timeout_secs, 7200)
                self.assertEqual(spec.qmp_checkpoints, product_graphics._xwayland_smoke_checkpoints(pathlib.Path(args.screenshot)))

    def test_software_smoke_requires_completion_and_natural_shutdown(self) -> None:
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            artifacts = product_state.Artifacts(root / "state", product_state.Variant(memory="128M"))
            for path in (artifacts.kernel, artifacts.esp, artifacts.rootfs):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"artifact")
            spec = product_boot.RunSpec(
                accel="tcg", timeout=30, workdir=root / "run", interactive=False,
                input_after_marker=None, stop_after_marker=None,
                completion_after_shutdown="THEKERNEL_Q35_SOFTWARE_SMOKE_COMPLETE",
                commands=None, extra_block=None, run_cpus=1,
            )
            for clean, marker, code, expected in (
                (True, True, 0, 0), (True, False, 0, 1),
                (False, True, 0, 1), (False, True, -9, -9),
            ):
                with self.subTest(clean=clean, marker=marker, code=code):
                    def fake_run(config):
                        config.log_path.write_text(
                            "THEKERNEL_Q35_SOFTWARE_SMOKE_COMPLETE\n" if marker else "",
                            encoding="utf-8",
                        )
                        return type("Result", (), {
                            "returncode": code, "error_message": None,
                            "log_path": config.log_path, "guest_clean_shutdown": clean,
                            "diagnostic_log_path": config.workdir / "kernel.log",
                        })()
                    with mock.patch.object(product_boot, "run", side_effect=fake_run):
                        self.assertEqual(product_boot.run_product.__wrapped__(artifacts, spec), expected)

    def test_marker_gated_screenshot_is_forwarded_to_qemu_runner(self) -> None:
        with test_tmpdir() as directory:
            root = pathlib.Path(directory)
            artifacts = product_state.Artifacts(root / "state", product_state.Variant(memory="128M"))
            for path in (artifacts.kernel, artifacts.esp):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"artifact")
            rootfs = root / "graphics.ext2"
            rootfs.write_bytes(b"rootfs")
            screenshot = root / "graphics.ppm"
            seen: dict[str, object] = {}

            def fake_run(config):
                seen["config"] = config
                return type("Result", (), {
                    "returncode": 75, "error_message": None, "log_path": config.log_path,
                    "intentionally_stopped": True,
                    "guest_clean_shutdown": False,
                    "diagnostic_log_path": config.workdir / "kernel.log",
                })()

            with mock.patch.object(product_boot, "run", side_effect=fake_run):
                self.assertEqual(product_boot.run_product.__wrapped__(
                    artifacts,
                    product_boot.RunSpec(
                        accel="tcg", timeout=30, workdir=root / "run", interactive=False,
                        input_after_marker=None, stop_after_marker="THEKERNEL_GRAPHICS_ABI_SMOKE_READY",
                        commands=None, extra_block=None, rootfs=rootfs, qmp_screenshot=screenshot,
                        qmp_screenshot_after_marker="THEKERNEL_GRAPHICS_ABI_SMOKE_READY",
                        run_cpus=1,
                    ),
                ), 0)
        config = seen["config"]
        self.assertEqual(config.qmp.screenshot, screenshot.resolve())
        self.assertEqual(config.qmp.screenshot_after_marker, "THEKERNEL_GRAPHICS_ABI_SMOKE_READY")
        self.assertEqual(config.qmp.socket.name, "graphics-smoke.qmp")


if __name__ == "__main__":
    unittest.main()
