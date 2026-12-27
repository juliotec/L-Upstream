"""Automated local stutter analyser for `longshot_log.txt`. Python's standard library only; Linux and Windows.

    dev.py triage-log [PATH] [--top N] [--json]
"""
import argparse
import json
import os
import re

from . import common

WHO = "dev.py triage-log"

RE_STATUS = re.compile(r"vk: status:\s+(\d+)\s+frames,\s+the slowest\s+([0-9]+(?:\.[0-9]+)?)\s+ms;\s*(.*)")
RE_PLAY_FILE = re.compile(
    r"vk: pipeline cache: play file\s+\d+\s+saved\s+\(\d+\s+KB\):\s+(\d+)\s+pipelines,\s+"
    r"(\d+)\s+from the driver's cache,\s+(\d+)\s+compiled;\s+(\d+)\s+more from the start's cache"
)
RE_VI_SLOW = re.compile(r"vi: slow for\s+.*")
RE_SCRIPT_WARN = re.compile(r"(?:\[warn\]|WARN)\s+script runtime:\s*(.*)", re.IGNORECASE)
RE_SCRIPT_MS = re.compile(r"\bran\s+([0-9]+(?:\.[0-9]+)?)\s+ms\b")
RE_GPU_TIME = re.compile(
    r"vk: GPU time\s+([0-9]+(?:\.[0-9]+)?)\s+ms a frame\s+\(the longest submission\s+([0-9]+(?:\.[0-9]+)?)\s+ms\)"
)
RE_CORRELATED = re.compile(
    r"vk: slow frame at present|vk: memory in the slow frame at present|vi: slow for|"
    r"vk: pipeline cache: play file|(?:\[warn\]|WARN)\s+script runtime:|vk: GPU time",
    re.IGNORECASE,
)


def default_log_roots():
    """Directories searched when no log path is given: launcher versions/ and dev.py runs/."""
    roots = []
    if common.WINDOWS:
        local = os.environ.get("LOCALAPPDATA") or os.path.join(os.path.expanduser("~"), "AppData", "Local")
        roots.append(os.path.join(local, "Longshot", "data", "versions"))
        roots.append(os.path.join(local, "LongshotLauncher", "versions"))
    else:
        xdg = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share")
        roots.append(os.path.join(xdg, "longshot", "versions"))
        roots.append(os.path.join(xdg, "LongshotLauncher", "versions"))
        roots.append(os.path.join(xdg, "longshot-launcher", "versions"))
    roots.append(common.dev_path("runs"))
    return roots


def find_latest_log(roots=None):
    """Return the newest `longshot_log.txt` under `roots`, or None if none exists."""
    if roots is None:
        roots = default_log_roots()
    best_path = None
    best_mtime = -1.0
    for root in roots:
        if not root or not os.path.isdir(root):
            continue
        for dirpath, _dirnames, filenames in os.walk(root):
            if "longshot_log.txt" in filenames:
                p = os.path.join(dirpath, "longshot_log.txt")
                try:
                    mt = os.path.getmtime(p)
                except OSError:
                    continue
                if mt > best_mtime:
                    best_mtime = mt
                    best_path = p
    return best_path


def _strip_line(line):
    return line.rstrip("\r\n")


def analyze_log(lines, top=5):
    """Parse `lines` of a `longshot_log.txt` in one streaming pass and return a structured stutter summary."""
    total_lines = 0
    windows = []
    pending_events = []
    play_files = {"count": 0, "pipelines": 0, "from_driver": 0, "compiled": 0, "from_start": 0}
    vi_slow = []
    script_warnings = []
    peak_gpu_avg = None
    peak_gpu_max = None

    for raw in lines:
        total_lines += 1
        line = _strip_line(raw)
        if not line:
            continue

        m_status = RE_STATUS.search(line)
        if m_status:
            windows.append({
                "index": len(windows) + 1,
                "line_no": total_lines,
                "frames": int(m_status.group(1)),
                "slowest_ms": float(m_status.group(2)),
                "detail": m_status.group(3).strip(),
                "events": pending_events,
            })
            pending_events = []
            continue

        if RE_CORRELATED.search(line):
            pending_events.append(line)

        m_pf = RE_PLAY_FILE.search(line)
        if m_pf:
            play_files["count"] += 1
            play_files["pipelines"] += int(m_pf.group(1))
            play_files["from_driver"] += int(m_pf.group(2))
            play_files["compiled"] += int(m_pf.group(3))
            play_files["from_start"] += int(m_pf.group(4))

        if RE_VI_SLOW.search(line):
            vi_slow.append({"line_no": total_lines, "line": line})

        m_sw = RE_SCRIPT_WARN.search(line)
        if m_sw:
            m_ms = RE_SCRIPT_MS.search(m_sw.group(1))
            script_warnings.append({
                "line_no": total_lines,
                "cpu_ms": float(m_ms.group(1)) if m_ms else None,
                "line": line,
            })

        m_gpu = RE_GPU_TIME.search(line)
        if m_gpu:
            avg_ms = float(m_gpu.group(1))
            max_ms = float(m_gpu.group(2))
            entry = {"line_no": total_lines, "avg_ms": avg_ms, "max_ms": max_ms, "line": line}
            if peak_gpu_avg is None or avg_ms > peak_gpu_avg["avg_ms"]:
                peak_gpu_avg = entry
            if peak_gpu_max is None or max_ms > peak_gpu_max["max_ms"]:
                peak_gpu_max = entry

    if top < 0:
        raise ValueError("top must be >= 0")
    top_n = top
    top_windows = sorted(windows, key=lambda w: w["slowest_ms"], reverse=True)[:top_n]
    top_script = sorted(
        script_warnings,
        key=lambda w: (w["cpu_ms"] is not None, w["cpu_ms"] if w["cpu_ms"] is not None else -1.0),
        reverse=True,
    )[:top_n]

    return {
        "total_lines": total_lines,
        "window_count": len(windows),
        "top_windows": top_windows,
        "play_files": play_files,
        "vi_slow": vi_slow,
        "script_warning_count": len(script_warnings),
        "top_script_warnings": top_script,
        "peak_gpu_avg": peak_gpu_avg,
        "peak_gpu_max": peak_gpu_max,
    }


def format_report(path, r):
    """Render a compact text triage digest for `path`."""
    out = [
        "log: %s (%d lines, %d status windows)" % (path, r["total_lines"], r["window_count"]),
        "",
        "1. Slowest status windows:",
    ]
    if not r["top_windows"]:
        out.append("  (none)")
    for w in r["top_windows"]:
        out.append("  #%d line %d: slowest %.1f ms (%d frames): %s" % (
            w["index"], w["line_no"], w["slowest_ms"], w["frames"], w["detail"]))
        for ev in w["events"][:5]:
            out.append("    - %s" % ev)
        if len(w["events"]) > 5:
            out.append("    - (%d more correlated events)" % (len(w["events"]) - 5))

    pf = r["play_files"]
    out.extend([
        "",
        "2. Play-file pipelines: %d compiled (%d pipelines, %d driver cache, %d start cache across %d play files)" % (
            pf["compiled"], pf["pipelines"], pf["from_driver"], pf["from_start"], pf["count"]),
        "",
        "3. vi: slow for stretches (%d):" % len(r["vi_slow"]),
    ])
    if not r["vi_slow"]:
        out.append("  (none)")
    for item in r["vi_slow"]:
        out.append("  line %d: %s" % (item["line_no"], item["line"]))

    out.extend([
        "",
        "4. Script runtime warnings (%d total):" % r["script_warning_count"],
    ])
    if not r["top_script_warnings"]:
        out.append("  (none)")
    for item in r["top_script_warnings"]:
        out.append("  line %d: %s" % (item["line_no"], item["line"]))

    out.append("")
    out.append("5. Peak GPU time:")
    if r["peak_gpu_avg"] is None and r["peak_gpu_max"] is None:
        out.append("  (none)")
    else:
        if r["peak_gpu_avg"] is not None:
            out.append("  highest avg (line %d): %s" % (r["peak_gpu_avg"]["line_no"], r["peak_gpu_avg"]["line"]))
        if r["peak_gpu_max"] is not None and (
            r["peak_gpu_avg"] is None or r["peak_gpu_max"]["line_no"] != r["peak_gpu_avg"]["line_no"]
        ):
            out.append("  longest submit (line %d): %s" % (r["peak_gpu_max"]["line_no"], r["peak_gpu_max"]["line"]))
    return "\n".join(out)


def cmd_triage_log(a):
    path = a.path or find_latest_log()
    if not path:
        common.die(WHO, "no longshot_log.txt found (pass a path explicitly)")
    if not os.path.isfile(path):
        common.die(WHO, "file not found: %s" % path)
    with open(path, encoding="utf-8", errors="replace") as f:
        result = analyze_log(f, top=a.top)
    if a.json:
        print(json.dumps({"path": path, **result}, indent=2))
    else:
        print(format_report(path, result))
    return 0


def _non_negative_int(value):
    n = int(value)
    if n < 0:
        raise argparse.ArgumentTypeError("must be >= 0")
    return n


def add_commands(sub):
    p = sub.add_parser("triage-log", help="summarise stutters, compiled pipelines, RAM/paging stretches, and peaks in a log")
    p.add_argument("path", nargs="?", help="path to longshot_log.txt (default: newest under launcher versions/ or dev runs/)")
    p.add_argument("--top", type=_non_negative_int, default=5, help="number of slowest windows and script warnings to show (default: 5)")
    p.add_argument("--json", action="store_true", help="emit JSON instead of text")
    p.set_defaults(func=cmd_triage_log)
