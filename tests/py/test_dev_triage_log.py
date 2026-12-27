# `dev.py triage-log` (scripts/devtools/triage_log.py): synthetic-log parsing, correlation, and discovery checks.
import argparse
import contextlib
import io
import json
import os
import time
import unittest
from unittest import mock

from devtools import common, triage_log
from tests.py.support import tmpdir

SAMPLE_LOG = """\
[hos host] vk: pipeline cache: play file 1 saved (128 KB): 12 pipelines, 7 from the driver's cache, 3 compiled; 2 more from the start's cache
[hos host] vk: GPU time 12.5 ms a frame (the longest submission 28.0 ms); 1.0 textures made a frame: colour targets 0.5 (4.0 MB)
[hos host] vk: status: 600 frames, the slowest 33.4 ms; VRAM 2100/4096 MB
[hos host] [warn] script runtime: alpha: its script ran 14.2 ms of CPU in one frame (more than 4 ms is warned about, more than 16 ms is a fault): calls=10
[hos host] vk: slow frame at present 610: 120.5 ms; submit 10.0, draw 5.0
[hos host] vk: memory in the slow frame at present 610: 120.5 ms; 48 total page faults (soft + hard); 3072 MB available, 4096 MB of commit left
[hos host] vi: slow for 3.2 s: 25 fps, 60 before. The PC in it (and before it): CPU 90% (40%)
[hos host] vk: status: 600 frames, the slowest 120.5 ms; VRAM 2400/4096 MB
[hos host] vk: pipeline cache: play file 2 saved (64 KB): 8 pipelines, 3 from the driver's cache, 5 compiled; 0 more from the start's cache
[hos host] [warn] script runtime: beta: sustained slowdown detected (accumulated overrun >= 50 ms)
[hos host] [warn] script runtime: gamma: its script ran 22.8 ms of CPU in one frame (more than 4 ms is warned about, more than 16 ms is a fault): calls=4
[hos host] vk: GPU time 19.0 ms a frame (the longest submission 45.2 ms); 2.0 textures made a frame: colour targets 1.0 (8.0 MB)
[hos host] vk: status: 600 frames, the slowest 88.0 ms; VRAM 2500/4096 MB
[hos host] vk: GPU time 24.1 ms a frame (the longest submission 30.0 ms); 0.5 textures made a frame: colour targets 0.2 (1.0 MB)
[hos host] vk: status: 600 frames, the slowest 19.0 ms; VRAM 2500/4096 MB
[hos host] vk: status: 600 frames, the slowest 44.0 ms; VRAM 2500/4096 MB
[hos host] vk: status: 600 frames, the slowest 55.0 ms; VRAM 2500/4096 MB
"""


class TriageLogTest(unittest.TestCase):
    def test_analyze_log_ranks_windows_and_correlates_events(self):
        r = triage_log.analyze_log(SAMPLE_LOG.splitlines(True), top=5)
        self.assertEqual(r["window_count"], 6)
        self.assertEqual([w["slowest_ms"] for w in r["top_windows"]], [120.5, 88.0, 55.0, 44.0, 33.4])
        worst = r["top_windows"][0]
        joined = "\n".join(worst["events"])
        self.assertIn("vk: slow frame at present 610", joined)
        self.assertIn("48 total page faults (soft + hard)", joined)
        self.assertIn("vi: slow for 3.2 s", joined)
        self.assertNotIn("gamma:", joined)  # belongs to window #3, not #2

    def test_play_files_vi_slow_script_warnings_and_gpu_peaks(self):
        r = triage_log.analyze_log(SAMPLE_LOG.splitlines(True), top=5)
        self.assertEqual(r["play_files"], {
            "count": 2,
            "pipelines": 20,
            "from_driver": 10,
            "compiled": 8,
            "from_start": 2,
        })
        self.assertEqual(len(r["vi_slow"]), 1)
        self.assertIn("vi: slow for 3.2 s", r["vi_slow"][0]["line"])
        self.assertEqual(r["script_warning_count"], 3)
        self.assertEqual(r["top_script_warnings"][0]["cpu_ms"], 22.8)
        self.assertEqual(r["top_script_warnings"][1]["cpu_ms"], 14.2)
        self.assertIsNone(r["top_script_warnings"][2]["cpu_ms"])
        self.assertEqual(r["peak_gpu_avg"]["avg_ms"], 24.1)
        self.assertEqual(r["peak_gpu_max"]["max_ms"], 45.2)

    def test_empty_log_and_format_report(self):
        r = triage_log.analyze_log([], top=5)
        self.assertEqual(r["total_lines"], 0)
        self.assertEqual(r["window_count"], 0)
        self.assertEqual(r["play_files"]["compiled"], 0)
        text = triage_log.format_report("empty.txt", r)
        self.assertIn("0 lines, 0 status windows", text)
        self.assertIn("(none)", text)

    def test_find_latest_log_and_cli_json(self):
        tmp = str(tmpdir(self))
        old_p = os.path.join(tmp, "v1", "diagnostics", "logs", "longshot_log.txt")
        new_p = os.path.join(tmp, "v2", "diagnostics", "logs", "longshot_log.txt")
        os.makedirs(os.path.dirname(old_p))
        os.makedirs(os.path.dirname(new_p))
        with open(old_p, "w", encoding="utf-8") as f:
            f.write("old\n")
        with open(new_p, "w", encoding="utf-8") as f:
            f.write(SAMPLE_LOG)
        now = time.time()
        os.utime(old_p, (now - 100, now - 100))
        os.utime(new_p, (now, now))
        self.assertEqual(triage_log.find_latest_log([tmp]), new_p)

        class Args:
            path = new_p
            top = 3
            json = True

        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(triage_log.cmd_triage_log(Args()), 0)
        data = json.loads(buf.getvalue())
        self.assertEqual(data["play_files"]["compiled"], 8)
        self.assertEqual(len(data["top_windows"]), 3)

    def test_default_discovery_prefers_newer_launcher_log_windows_and_linux(self):
        cases = (
            (True, "LOCALAPPDATA", os.path.join("Longshot", "data", "versions")),
            (False, "XDG_DATA_HOME", os.path.join("longshot", "versions")),
        )
        now = time.time()
        for is_windows, env_key, rel_versions in cases:
            with self.subTest(windows=is_windows):
                tmp = str(tmpdir(self))
                data_root = os.path.join(tmp, "data_root")
                dev_home = os.path.join(tmp, "dev_home")
                dev_log = os.path.join(dev_home, "runs", "run1", "longshot_log.txt")
                launcher_log = os.path.join(
                    data_root, rel_versions, "4.0", "builds", "default", "diagnostics", "logs", "longshot_log.txt"
                )
                os.makedirs(os.path.dirname(dev_log))
                os.makedirs(os.path.dirname(launcher_log))
                with open(dev_log, "w", encoding="utf-8") as f:
                    f.write("older dev run\n")
                with open(launcher_log, "w", encoding="utf-8") as f:
                    f.write(SAMPLE_LOG)
                os.utime(dev_log, (now - 100, now - 100))
                os.utime(launcher_log, (now, now))

                env = {env_key: data_root, "LONGSHOT_DEV_HOME": dev_home}
                with mock.patch.object(common, "WINDOWS", is_windows), mock.patch.dict(os.environ, env, clear=False):
                    self.assertEqual(triage_log.find_latest_log(), launcher_log)

                    class Args:
                        path = None
                        top = 2
                        json = True

                    buf = io.StringIO()
                    with contextlib.redirect_stdout(buf):
                        self.assertEqual(triage_log.cmd_triage_log(Args()), 0)
                data = json.loads(buf.getvalue())
                self.assertEqual(data["path"], launcher_log)

    def test_top_zero_and_negative_validation(self):
        r = triage_log.analyze_log(SAMPLE_LOG.splitlines(True), top=0)
        self.assertEqual(r["window_count"], 6)
        self.assertEqual(r["script_warning_count"], 3)
        self.assertEqual(r["top_windows"], [])
        self.assertEqual(r["top_script_warnings"], [])

        tmp = str(tmpdir(self))
        log_p = os.path.join(tmp, "longshot_log.txt")
        with open(log_p, "w", encoding="utf-8") as f:
            f.write(SAMPLE_LOG)

        parser = argparse.ArgumentParser()
        sub = parser.add_subparsers(dest="cmd", required=True)
        triage_log.add_commands(sub)

        args = parser.parse_args(["triage-log", log_p, "--top", "0", "--json"])
        self.assertEqual(args.top, 0)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(triage_log.cmd_triage_log(args), 0)
        data = json.loads(buf.getvalue())
        self.assertEqual(data["top_windows"], [])
        self.assertEqual(data["top_script_warnings"], [])

        with self.assertRaises(ValueError):
            triage_log.analyze_log(SAMPLE_LOG.splitlines(True), top=-1)

        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as cm:
                parser.parse_args(["triage-log", log_p, "--top", "-1"])
        self.assertEqual(cm.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
