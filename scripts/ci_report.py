"""CI's job summaries: what failed, shown above the job's log (docs/dev/reference/ci.md, Job summaries).

    ci_report.py run --title T [--kind K] [--fix CMD] -- COMMAND...   runs COMMAND, its output and exit code as they
                                                                       are; when it fails, its errors go in the summary
    ci_report.py log --title T [--kind K] [--fix CMD] FILE            a failed command's kept log, the same way
    ci_report.py junit FILE...                                         the failed tests of JUnit reports
    ci_report.py text --title T FILE                                   a file, folded away

Kinds: precommit, rustfmt, cargo (nextest too), unittest, testpy (tests/test.py), generic. With no
$GITHUB_STEP_SUMMARY (a run on your PC) nothing is written. Standard library only."""
import argparse
import collections
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07")
MAX_LINES = 200
MAX_CHARS = 40000
MAX_TESTS = 20


def cargo(lines):
    """Compiler errors and warnings (a block each, to its blank line), then nextest's failed tests and their panics"""
    out, block, panic = [], False, 0
    for line in lines:
        if re.match(r"(error|warning)(\[\w+\])?:", line) and "generated" not in line:
            block = True
        if "panicked at" in line:
            panic = 6
        if block or panic or re.match(r"\s*(FAIL|TIMEOUT|SIGSEGV|SIGABRT|ABORT) \[", line):
            out.append(line)
        panic = max(0, panic - 1)
        if not line.strip():
            block = False
    return list(dict.fromkeys(out)) if all(" [" in x for x in out) else out


def unittest_blocks(lines):
    """unittest's FAIL and ERROR blocks: from the heading to the next rule line of '=' or the run's count"""
    out, block = [], False
    for line in lines:
        if re.match(r"(ERROR|FAIL): ", line):
            block = True
        elif re.match(r"={20,}$|Ran \d+ test", line):
            block = False
        if block:
            out.append(line)
    return out


def testpy(lines):
    """tests/test.py: the compilers' errors, the failed checks of ctest, unittest and nextest, and its table"""
    out = [x for x in lines if re.search(r"(:\d+:\d+: (fatal )?error:|\*\*\*(Failed|Timeout|Exception)|^FAILED: )", x)]
    out += unittest_blocks(lines) + cargo(lines)
    table = next((i for i in range(len(lines) - 1, -1, -1) if re.match(r"part\s+seconds", lines[i])), None)
    if table is not None:
        out += [""] + lines[table:]
    return out


def precommit(lines):
    """pre-commit's output without the hooks that passed or were skipped"""
    return [x for x in lines if not re.search(r"\.{3,}.*(Passed|Skipped)$", x)]


KINDS = {"precommit": precommit, "rustfmt": list, "cargo": cargo, "unittest": unittest_blocks, "testpy": testpy,
         "generic": list}


def excerpt(text, kind):
    """The lines of a failed command's output worth reading, cut to size: (text, whether lines were left out)"""
    lines = [ANSI.sub("", x).rstrip() for x in text.splitlines()]
    picked = KINDS[kind](lines)
    tail = kind == "generic" or not any(x.strip() for x in picked)
    if tail:   # (no errors picked out: the end of the output says why it stopped)
        picked = lines
    cut = len(picked) > MAX_LINES
    body = "\n".join(picked[-MAX_LINES:] if tail else picked[:MAX_LINES]).strip("\n")
    if len(body) > MAX_CHARS:
        body, cut = body[-MAX_CHARS:] if tail else body[:MAX_CHARS], True
    return body, cut


def fenced(body, lang="text"):
    """A code block no line of the body can close"""
    ticks = "`" * max([3] + [len(m) + 1 for m in re.findall(r"`{3,}", body)])
    return "%s%s\n%s\n%s\n" % (ticks, lang, body, ticks)


def publish(markdown):
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if path:
        with open(path, "a", encoding="utf-8", errors="replace") as f:
            f.write(markdown + "\n")


def failure(title, text, kind, fix=None, code=None):
    body, cut = excerpt(text, kind)
    md = "### ❌ %s%s\n\n" % (title, "" if code is None else " (exit %d)" % code)
    if fix:
        md += "On your PC: `%s`\n\n" % fix
    md += fenced(body or "(no output)", "diff" if kind == "rustfmt" else "text")
    if cut:
        md += "\nCut short: the step's log has the rest.\n"
    publish(md)


def run(title, command, kind, fix):
    kept, size = collections.deque(), 0
    try:
        proc = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    except OSError as e:
        print("%s: %s" % (command[0], e), file=sys.stderr)
        failure(title, "%s: %s" % (command[0], e), "generic", fix, 127)
        return 127
    for raw in proc.stdout:
        sys.stdout.buffer.write(raw)
        sys.stdout.buffer.flush()
        kept.append(raw)
        size += len(raw)
        while size > 8_000_000:   # (a runaway log: its end is what is kept)
            size -= len(kept.popleft())
    code = proc.wait()
    code = 128 - code if code < 0 else code
    if code:
        failure(title, b"".join(kept).decode("utf-8", "replace"), kind, fix, code)
    return code


def junit(paths):
    failed, total, seen = [], 0, set()
    for path in paths:
        try:
            root = ET.parse(path).getroot()
        except (OSError, ET.ParseError):
            continue
        for case in root.iter("testcase"):
            name = " ".join(x for x in (case.get("classname"), case.get("name")) if x)
            if name in seen:   # (the same report kept twice)
                continue
            seen.add(name)
            total += 1
            bad = next((x for x in case if x.tag in ("failure", "error")), None)
            if bad is not None:
                said = [bad.get("message"), bad.text] + [x.text for x in case if x.tag in ("system-out", "system-err")]
                failed.append((name, "\n".join(x.strip() for x in said if x and x.strip())))
    if not failed:
        return 0
    md = "### ❌ %d of %d tests failed\n\n" % (len(failed), total)
    for name, said in failed[:MAX_TESTS]:
        lines = [ANSI.sub("", x) for x in said.splitlines()]
        md += "<details><summary><code>%s</code></summary>\n\n%s\n</details>\n\n" % (
            name.replace("&", "&amp;").replace("<", "&lt;"), fenced("\n".join(lines[-60:])[-4000:] or "(no output)"))
    for name, _ in failed[MAX_TESTS:]:
        md += "- `%s`\n" % name
    publish(md)
    return 0


def main(argv=None):
    argv = sys.argv[1:] if argv is None else list(argv)
    command = []
    if "--" in argv:
        argv, command = argv[:argv.index("--")], argv[argv.index("--") + 1:]
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("what", choices=["run", "log", "junit", "text"])
    p.add_argument("files", nargs="*")
    p.add_argument("--title", default="Failed")
    p.add_argument("--kind", choices=sorted(KINDS), default="generic")
    p.add_argument("--fix", help="the command that shows or fixes it on your PC")
    a = p.parse_intermixed_args(argv)   # (the file comes after --title and --kind)
    if a.what == "run":
        if not command:
            p.error("run needs -- COMMAND")
        return run(a.title, command, a.kind, a.fix)
    if a.what == "junit":
        return junit(a.files)
    for path in a.files:   # (log and text: a file that is not there is nothing to report)
        try:
            with open(path, encoding="utf-8", errors="replace") as f:
                text = f.read()
        except OSError:
            continue
        if a.what == "log":
            failure(a.title, text, a.kind, a.fix)
        else:
            publish("<details><summary>%s</summary>\n\n%s\n</details>\n" % (a.title, fenced(text[:MAX_CHARS].rstrip())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
