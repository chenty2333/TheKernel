"""The `NOTICE` layer promises that every verbatim-Linux number in it is output of
`tools/ci/scan_linux_excerpts.py`, and that no `NOTICE` or table row cites a
range that `tools/ci/audit_linux_range_cites.py` has not resolved.  A promise
about the last time someone ran a tool is worth no more than that run, so this
file re-runs both instruments over the repository and pins what they print.

A failure here means the prose and the tree disagree: Linux text was added or
removed without carrying `docs/upstream-provenance.md` and the affected `NOTICE`
files along with it, or a citation range drifted.  Reconcile the prose and this
baseline in the same commit, and say which numbers moved.

These are the only tests in `tests/ci` that read the whole Linux source tree --
one pass covers ~15M lines for every scope and threshold -- so they skip when no tree is
materialized, the same discovery rule and the same advisory standing the ABI
gate's citation check uses (`find_linux_tree`).
"""
from __future__ import annotations

import contextlib
import io
import unittest
from pathlib import Path

from tests.support import load_script_module, repo_root

scanner = load_script_module("scan_linux_excerpts", "tools/ci/scan_linux_excerpts.py")
auditor = load_script_module("audit_linux_range_cites", "tools/ci/audit_linux_range_cites.py")
gate = load_script_module("linux_abi_gate", "tools/ci/linux_abi_gate.py")

SCOPES = ("crates/linux", "kernel/src", "crates/ax")
WINDOW = 14

# (fenced lines, fenced blocks, files holding one, lines outside fences, of those
# `code`, marked blocks, marker lines) -- the seven a scan's header line prints,
# Merged main re-scan includes BSD/ISC driver matches as well as i915;
# these totals measure line identity, not licensing/source attribution.
# for the scope and threshold named. Re-scan 2026-10-09: `tk-intel-display` adds
# 184 / 250 outside-fence matches at >=40 / >=25 (39 / 105 code lines); these
# matched lines occur in the display crate's Linux 7.2.3 i915 translations,
# whose MIT license, per-module source mapping, and grant are recorded in its
# `NOTICE` and `LICENSE-MIT`. The `kernel/src` increase is separately measured;
# it includes DRM-core and non-i915 Linux-derived matches and is not attributed
# to i915 here. See the dated reconciliation in docs/upstream-provenance.md.
SCAN_BASELINE: dict[tuple[str, int], tuple[int, ...]] = {
    ("crates/linux", 40): (110, 49, 20, 25, 0, 18, 21),
    ("kernel/src", 40): (85, 41, 19, 130, 8, 0, 0),
    # DRM/VirtGPU follow-ups already on main after the V2 reconciliation
    # changed outside-fence/code matches by +7 at 40 and +15 at 25.
    # Identity counts are not source attribution.
    ("crates/ax", 40): (0, 0, 0, 1220, 1186, 0, 0),
    # Three additional BPF object-admission test matches are UAPI names, not
    # copied implementation text; see the outside-fence inventory.
    ("crates/linux", 25): (211, 59, 22, 44, 6, 20, 21),
    # Futex waiter extraction retired three unfenced comment matches.
    ("kernel/src", 25): (157, 50, 24, 298, 16, 0, 0),
# 2026-10-16 (V2: legacy kernel DRM core deleted in bc5bc89a; DRM moved onto
# tk-drm-upstream with efidrm/sysfb, drm_format_helper, cfb/fb_io, sync_file,
# dma-fence/dma-resv in tk-linux-kapi, and the i915 display parent-interface
# and native-display-link translations in tk-intel-gt): kernel/src moves from
# 142/9 to 130/8 at >= 40 and from 321/25 to 301/16 at >= 25 (legacy core
# removed); crates/ax moves from 1014/984 to 1213/1179 at >= 40 and from
# 2632/2594 to 3192/3149 at >= 25 (new MIT/GPL translations, recorded in
# docs/upstream-provenance.md).
# 2026-10-13 merge of B3a + DRM review fixes + B2b on main: baseline before
# B3b was 938/908 at >= 40 and 2452/2414 at >= 25.
# Merging B3b into that tree moves crates/ax to 1014/984 at >= 40 (76 code
# lines) and 2632/2594 at >= 25 (180 code lines), re-scanned after the merge.
# 2026-10-13 (B3a i915 display foundation in tk-intel-gt): crates/ax moves
# from 872/842 to 893/863 at >= 40 (21 code lines) and from 2335/2297 to
# 2373/2335 at >= 25 (38 code lines).
# 2026-10-13 (DRM core review fixes in tk-drm-upstream and tk-linux-kapi):
# crates/ax moves from 2335/2297 to 2343/2305 at >= 25 (8 code lines).
# 2026-10-13 (B2b DRM atomic helpers & GEM fb helpers in tk-drm-upstream:
# drm_atomic_helper, drm_gem_framebuffer_helper, drm_gem_atomic_helper):
# crates/ax moves from 872/842 to 917/887 at >= 40 (45 code lines) and from
# 2335/2297 to 2406/2368 at >= 25 (71 code lines).
# 2026-10-13 (B2e HDMI helpers in tk-drm-upstream: drivers/video/hdmi.c,
# drm_scdc_helper, drm_hdmi_helper, drm_hdmi_state_helper): crates/ax moves
# from 868/838 to 872/842 at >= 40 and from 2325/2287 to 2335/2297 at >= 25.
# 2026-10-13 (BI DRM infrastructure core in tk-drm-upstream: drm_drv, drm_file,
# drm_gem, drm_prime, drm_ioctl, drm_auth, drm_vma_manager, drm_lease):
# crates/ax moves from 855/825 to 868/838 at >= 40 (13 code lines) and from
# 2275/2237 to 2325/2287 at >= 25 (50 code lines).
# 2026-10-12 (B2a DRM atomic core: drm_atomic, drm_atomic_uapi,
# drm_atomic_state_helper): crates/ax moves from 837/807 to 855/825 at >= 40
# and from 2238/2200 to 2275/2237 at >= 25.
# 2026-10-12 (B2d DisplayPort core helpers in tk-drm-upstream: drm_dp_helper,
# drm_dp_dual_mode_helper): crates/ax moves from 807/777 to 837/807 at >= 40
# (30 code lines) and from 2178/2140 to 2238/2200 at >= 25 (60 code lines).
# 2026-10-12 (B1 DRM core ports in tk-drm-upstream, B2.5 i915 display
# *_regs/*_types ports in tk-intel-gt): crates/ax moves from 707/678 to 807/777
# at >= 40 (tk-drm-upstream 93 code lines, tk-intel-gt display tables) and from
# 1897/1861 to 2178/2140 at >= 25. These are MIT translations of MIT Linux
# sources (see crates/ax/tk-drm-upstream/NOTICE and tk-intel-gt/NOTICE); the one
# GPL-2.0 source (drm_managed.c) is flagged in docs/upstream-provenance.md.
# 2026-10-13 (B2e HDMI helpers: hdmi, drm_scdc_helper, drm_hdmi_helper,
# drm_hdmi_state_helper in tk-drm-upstream): crates/ax moves from 807/777 to
# 811/781 at >= 40 and from 2178/2140 to 2188/2150 at >= 25 (MIT sources).
# 2026-10-12 (B0, tk-linux-kapi extraction): the generic shims moved from
# tk-intel-gt into crates/ax/tk-linux-kapi with their Linux code lines unchanged;
# the scan moves by the new i2c.rs flag line (identical Linux text) at >= 40
# (706/677 -> 707/678) and by three lines at >= 25 (1894/1858 -> 1897/1861).
# 2026-10-12 (i915 unification phase 1): the `tk-intel-display` crate and the
# native display/GT modules were deleted. Re-scan moves: crates/ax at 40 895/721
# -> 706/677, at 25 2155/1974 -> 1894/1858; kernel/src at 40 86/42/20 -> 85/41/19
# and at 25 159/52/26/319/23 -> 157/50/24/321/25 (the kernel/src moves also
# include other in-tree edits landing in the same tree).
# GP GT/GEM/power source-order translations are included in the 2026-10-10 re-scan.
# The 2026-10-10 GT wiring re-scan adds the MIT i915 probe/uncore/workaround
# translations and the MIT sides of drm_mm.c and ttm_device.c (crates/ax at 40:
# 895/721, at 25: 2155/1974), plus two generic BAR-flag statements in
# kernel/src/drm/intel/upstream_gt.rs (`flags |= IORESOURCE_PREFETCH;` and
# `flags |= IORESOURCE_MEM_64;`).
# `crates/ax` at 25 also includes 4 `nullfs.rs` lines, 14 smoltcp RFC bit-ruler
# rows reprinted by Linux headers, and 25 common Intel/SDHCI register/control
# lines in the newly translated FreeBSD drivers and the OpenBSD iwx/net80211
# translations, plus one FreeBSD ig4 register line. Those have BSD-source
# provenance, not Linux provenance; see `docs/upstream-provenance.md`.
    ("crates/ax", 25): (18, 15, 4, 3207, 3164, 0, 0),
}

# Cites the auditor reaches per scope, which is how many ranges sit next to their
# own quotation.
AUDIT_CHECKED = {"crates/linux": 55, "kernel/src": 17, "crates/ax": 0}

# Rows the auditor prints that were read against the reference tree and found
# innocent, for the two reasons `docs/upstream-provenance.md` states: a prose cite
# whose walk ran past a fence into the neighbouring cite's quotation, and a cite
# naming a callee body beside a call-site quote.
AUDIT_ALLOWLIST = {
    "crates/linux/mm/src/userfaultfd.rs:35",
    "crates/linux/net/src/lib.rs:364",
    "kernel/src/syscall/fs/io_uring.rs:606",
}


def totals(inventory: scanner.Inventory) -> tuple[int, ...]:
    """The header line of a `scanner.scan()` run, as a tuple."""
    results, marks = inventory.files, inventory.marks
    fenced = sum(counter["fenced"] for counter in results.values())
    blocks = sum(counter["blocks"] for counter in results.values())
    files = sum(1 for counter in results.values() if counter["blocks"])
    outside = sum(counter[key] for counter in results.values()
                  for key in ("unfenced-doc", "line-comment", "code"))
    code = sum(counter["code"] for counter in results.values())
    return (fenced, blocks, files, outside, code, marks["marked_blocks"], marks["markers"])


class LinuxExcerptBaselineTests(unittest.TestCase):
    """The counts the `NOTICE` files quote, re-derived from the tree itself."""

    inventories: dict[tuple[Path, int], scanner.Inventory] | None = None
    tree: Path | None = None

    @classmethod
    def setUpClass(cls) -> None:
        cls.tree = gate.find_linux_tree()

    def setUp(self) -> None:
        if self.tree is None:
            self.skipTest("no materialized Linux reference tree")

    def inventory(self, scope: str, threshold: int) -> scanner.Inventory:
        cls = type(self)
        root = repo_root()
        if cls.inventories is None:
            cls.inventories, _ = scanner.scan(self.tree, (root / name for name in SCOPES),
                                             {value for _, value in SCAN_BASELINE}, quiet=True)
        return cls.inventories[root / scope, threshold]

    def test_scanner_categories_are_the_ones_the_baseline_adds_up(self) -> None:
        """So a renamed counter key fails loudly instead of summing to a smaller number.

        `crates/linux` at 25 is the one run where every category has a member: at
        40 no match in that scope is Rust `code`, so an absent key would pass for
        the wrong reason.
        """
        inventory = self.inventory("crates/linux", 25)
        results, marks = inventory.files, inventory.marks
        keys = set().union(*(set(counter) for counter in results.values()))
        self.assertEqual(keys, {"fenced", "unfenced-doc", "line-comment", "code",
                                "blocks", "marked_blocks"})
        self.assertEqual(set(marks), {"markers", "marked_blocks"})

    def test_scan_totals_match_the_documented_inventory(self) -> None:
        for (scope, threshold), expected in SCAN_BASELINE.items():
            with self.subTest(scope=scope, threshold=threshold):
                got = totals(self.inventory(scope, threshold))
                self.assertEqual(
                    got, expected,
                    f"{scope} at >={threshold} no longer prints {expected}: "
                    "docs/upstream-provenance.md, the NOTICE files, and this baseline "
                    "have to be reconciled with the tree",
                )

    def test_range_cites_print_no_row_outside_the_allowlist(self) -> None:
        root = repo_root()
        rows: set[str] = set()
        for scope in SCOPES:
            captured = io.StringIO()
            with contextlib.redirect_stdout(captured):
                checked, misses = auditor.audit(self.tree, root / scope, WINDOW, False)
            self.assertEqual(checked, AUDIT_CHECKED[scope],
                             f"{scope}: the number of cites reachable from a quotation moved")
            printed = [line[len("MISS "):].split(" cites ")[0].removeprefix(f"{root}/")
                       for line in captured.getvalue().splitlines() if line.startswith("MISS ")]
            self.assertEqual(len(printed), misses, f"{scope}: a printed row went uncounted")
            rows.update(printed)
        self.assertEqual(
            rows, AUDIT_ALLOWLIST,
            "a citation range drifted: fix the source, or add the row to "
            "AUDIT_ALLOWLIST with its reason written up in docs/upstream-provenance.md",
        )


if __name__ == "__main__":
    unittest.main()
