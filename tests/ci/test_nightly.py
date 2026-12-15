"""Offline tests of nightly lane decisions against the Actions history API."""
from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from tests.support import test_tmpdir
from tools.ci import plan_nightly


class NightlyTests(unittest.TestCase):
    def run_planner(self, runs, jobs):
        def gh(command, **kwargs):
            endpoint = command[-1]
            if endpoint == "repos/owner/repo/actions/workflows/ci.yml/runs?head_sha=current&per_page=100":
                pages = runs
            else:
                pages = jobs[endpoint]
            if pages is None:
                raise subprocess.CalledProcessError(1, command)
            key = "workflow_runs" if "/workflows/" in endpoint else "jobs"
            total = sum(len(page[key]) for page in pages)
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps([
                {"total_count": total, **page} for page in pages
            ]))

        with test_tmpdir() as directory:
            output = Path(directory) / "output"
            with patch.dict(os.environ, {"GITHUB_REPOSITORY": "owner/repo",
                                         "GITHUB_RUN_ID": "3", "GITHUB_SHA": "current",
                                         "GITHUB_OUTPUT": str(output)}), \
                    patch.object(plan_nightly.subprocess, "run", side_effect=gh), redirect_stdout(StringIO()):
                plan_nightly.main()
            return dict(line.split("=") for line in output.read_text().splitlines())

    @staticmethod
    def run_record(identifier, sha="current", event="schedule"):
        return {"id": identifier, "run_number": identifier, "head_sha": sha, "event": event}

    @staticmethod
    def job_pages(full, hardware, completed_at="2026-01-01T04:00:00Z"):
        return [{"jobs": [
            {"name": name, "status": "completed", "conclusion": conclusion,
             "completed_at": completed_at,
             "steps": [{"name": "Run repository hardware verification", "conclusion": hardware}]}
            for name, conclusion in [("Full verification", full),
                                     ("CPU and Linux ABI (KVM)", hardware)]
        ]}]

    def test_same_sha_successful_full_does_not_mask_unavailable_hardware(self):
        history = [{"workflow_runs": [self.run_record(3), self.run_record(2)]},
                   {"workflow_runs": [self.run_record(1)]}]
        result = self.run_planner(history, {
            "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                self.job_pages("skipped", "skipped"),
            "repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100":
                self.job_pages("success", "skipped"),
        })
        self.assertEqual(result, {"full": "false", "hardware": "true"})

    def test_a_failed_lane_retries_without_repeating_the_successful_lane(self):
        history = [{"workflow_runs": [self.run_record(2), self.run_record(1)]}]
        for full, hardware in (("failure", "success"), ("success", "timed_out"),
                               ("cancelled", "success")):
            with self.subTest(full=full, hardware=hardware):
                result = self.run_planner(history, {
                    "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                        self.job_pages(full, hardware, completed_at="2026-01-02T04:00:00Z"),
                    "repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100":
                        self.job_pages("success", "success"),
                })
                self.assertEqual(result, {"full": "false" if full == "success" else "true",
                                          "hardware": "false" if hardware == "success" else "true"})

    def test_two_successful_lanes_remain_covered_after_an_idle_night(self):
        history = [{"workflow_runs": [self.run_record(2), self.run_record(1)]}]
        result = self.run_planner(history, {
            "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                self.job_pages("skipped", "skipped"),
            "repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100":
                self.job_pages("success", "success"),
        })
        self.assertEqual(result, {"full": "false", "hardware": "false"})

    def test_partial_rerun_replaces_only_the_lane_that_reran(self):
        history = [{"workflow_runs": [self.run_record(2)]}]
        first_attempt = self.job_pages("failure", "success")
        rerun = {"name": "Full verification", "status": "completed", "conclusion": "success",
                 "completed_at": "2026-01-01T06:00:00Z"}
        result = self.run_planner(history, {
            "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                [*first_attempt, {"jobs": [rerun]}],
        })
        self.assertEqual(result, {"full": "false", "hardware": "false"})

    def test_later_rerun_of_older_workflow_overrides_newer_workflows_pass(self):
        older = {**self.run_record(1), "updated_at": "2026-01-03T07:00:01Z"}
        newer = {**self.run_record(2), "updated_at": "2026-01-02T04:00:01Z"}
        history = [{"workflow_runs": [newer, older]}]
        older_attempts = self.job_pages("success", "failure")
        older_attempts[0]["jobs"].append({
            "name": "Full verification", "status": "completed", "conclusion": "failure",
            "completed_at": "2026-01-03T07:00:00Z",
        })
        result = self.run_planner(history, {
            "repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100": older_attempts,
            "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                self.job_pages("success", "success", completed_at="2026-01-02T04:00:00Z"),
        })
        self.assertEqual(result, {"full": "true", "hardware": "false"})

    def test_incomplete_history_does_not_prove_a_lane_passed_latest(self):
        history = [{"workflow_runs": [self.run_record(2)], "total_count": 3}]
        result = self.run_planner(history, {
            "repos/owner/repo/actions/runs/2/jobs?filter=all&per_page=100":
                self.job_pages("success", "success"),
        })
        self.assertEqual(result, {"full": "true", "hardware": "true"})

    def test_current_run_and_nonmatching_history_do_not_count(self):
        history = [{"workflow_runs": [self.run_record(3), self.run_record(2, sha="old"),
                                      self.run_record(1, event="push")]}]
        self.assertEqual(self.run_planner(history, {}), {"full": "true", "hardware": "true"})

    def test_explicit_full_is_reused_but_daily_does_not_cover_full(self):
        history = [{"workflow_runs": [self.run_record(1, event="workflow_dispatch")]}]
        pages = self.job_pages("success", "skipped")
        jobs = {"repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100": pages}
        self.assertEqual(self.run_planner(history, jobs), {"full": "false", "hardware": "true"})
        pages[0]["jobs"][0]["name"] = "Repository verification"
        self.assertEqual(self.run_planner(history, jobs), {"full": "true", "hardware": "true"})

    def test_green_device_probe_is_not_a_guest_result(self):
        history = [{"workflow_runs": [self.run_record(1)]}]
        pages = self.job_pages("success", "success")
        jobs = {"repos/owner/repo/actions/runs/1/jobs?filter=all&per_page=100": pages}
        guest = pages[0]["jobs"][1]
        guest["steps"][0]["conclusion"] = "skipped"
        self.assertEqual(self.run_planner(history, jobs), {"full": "false", "hardware": "true"})
        guest["steps"] = []
        self.assertEqual(self.run_planner(history, jobs), {"full": "false", "hardware": "true"})

    def test_unreadable_history_defaults_to_running_both_lanes(self):
        self.assertEqual(self.run_planner(None, {}), {"full": "true", "hardware": "true"})
