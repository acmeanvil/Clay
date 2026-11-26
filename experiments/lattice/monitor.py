#!/usr/bin/env python3
"""Watch a run_m2.sh study: progress, CPU, memory and the end of its log.

    python3 experiments/lattice/monitor.py              # finds the running study itself
    python3 experiments/lattice/monitor.py --log ~/m2b-wsl.log
    python3 experiments/lattice/monitor.py --once       # print one snapshot and exit

It finds run_m2.sh in /proc, takes the stages from its command line and the log from where
its output goes, and reads the plan (which commands each stage runs) from run_m2.sh itself.
Every result is one JSON line in the log, so progress is counted from there. Standard
library only. Press q to quit.
"""

from __future__ import annotations

import argparse
import curses
import json
import locale
import os
import re
import shlex
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLK = os.sysconf("SC_CLK_TCK")
PAGE = os.sysconf("SC_PAGE_SIZE")
GB = 2**30

# run_m2.sh's shell functions, the name they use in FAILED lines, and the defaults of the
# list arguments that multiply into the number of results one command writes.
KIND = {"cells": "periodic", "slabs": "slab", "beam": "beam"}
LISTS = {
    "periodic": {"walls": ["1.5"], "mesh": ["0.5"]},
    "slab": {"walls": ["1.5"], "cells": ["1", "2"], "phases": ["0.0"], "mesh": ["0.5"]},
    "beam": {"walls": ["1.0", "1.5", "2.0"], "mesh": ["0.5"]},
}


# ---------------------------------------------------------------- the plan and progress


class Job:
    """One command in run_m2.sh, e.g. `cells --walls 1.0 1.5 2.0 --mesh 0.5`."""

    def __init__(self, stage: str, kind: str, args: list[str]):
        self.stage, self.kind, self.args = stage, kind, args
        opts, key = {}, None
        for a in args:
            if a.startswith("--"):
                key = a[2:]
                opts[key] = []
            elif key:
                opts[key].append(a)
        lists = {**LISTS[kind], **{k: v for k, v in opts.items() if k in LISTS[kind]}}
        self.total = 1
        for v in lists.values():
            self.total *= max(1, len(v))
        self.done = 0
        self.failed = False

    @property
    def finished(self) -> bool:
        return self.failed or self.done >= self.total

    def label(self) -> str:
        return f"{self.kind} {' '.join(self.args)}"


def read_plan(script: Path) -> dict[str, list[tuple[str, list[str]]]]:
    """Each stage's commands, from the `case` in run_m2.sh."""
    plan: dict[str, list[tuple[str, list[str]]]] = {}
    stage = None
    for raw in script.read_text().splitlines():
        line = raw.strip()
        if m := re.fullmatch(r"(\w+)\)", line):
            stage = m.group(1)
            plan[stage] = []
        elif line == ";;":
            stage = None
        elif stage and line:
            words = shlex.split(line, comments=True)
            if words and words[0] in KIND:
                plan[stage].append((KIND[words[0]], words[1:]))
    return plan


def progress(jobs: list[Job], lines: list[str]) -> tuple[int, bool]:
    """Count results and failures in the log against the jobs, in order. A stage header
    puts the count back in step with the plan. Returns (current job index, run done)."""
    i, done = 0, False
    for line in lines:
        if line.startswith("== "):
            name = line[3:].split(" ", 1)[0]
            if name == "done":
                done, i = True, len(jobs)
                continue
            first = next((n for n, j in enumerate(jobs) if j.stage == name), None)
            if first is not None:
                if first == 0:  # a fresh run appended to the same log
                    for j in jobs:
                        j.done, j.failed = 0, False
                    done = False
                i = first
        elif line.startswith("{") and i < len(jobs):
            jobs[i].done += 1
            if jobs[i].done >= jobs[i].total:
                i += 1
        elif line.startswith("FAILED:") and i < len(jobs):
            if line[len("FAILED:") :].strip().startswith(jobs[i].kind):
                jobs[i].failed = True
                i += 1
    return i, done


# ---------------------------------------------------------------- the machine


def read_cpu() -> list[tuple[int, int]]:
    """(busy, total) jiffies: the whole machine first, then each core."""
    out = []
    for line in open("/proc/stat"):
        if not line.startswith("cpu"):
            break
        v = [int(x) for x in line.split()[1:]]
        total = sum(v[:8])
        out.append((total - v[3] - v[4], total))
    return out


def read_mem() -> dict[str, int]:
    m = {}
    for line in open("/proc/meminfo"):
        k, v = line.split(":", 1)
        m[k] = int(v.split()[0]) * 1024
    return m


def read_procs() -> dict[int, dict]:
    ps = {}
    for d in os.listdir("/proc"):
        if not d.isdigit():
            continue
        try:
            with open(f"/proc/{d}/stat") as f:
                stat = f.read()
            with open(f"/proc/{d}/cmdline", "rb") as f:
                cmd = [c.decode(errors="replace") for c in f.read().split(b"\0") if c]
            with open(f"/proc/{d}/statm") as f:
                rss = int(f.read().split()[1]) * PAGE
        except (OSError, IndexError, ValueError):
            continue
        rest = stat[stat.rfind(")") + 2 :].split()
        ps[int(d)] = {
            "pid": int(d),
            "comm": stat[stat.find("(") + 1 : stat.rfind(")")],
            "ppid": int(rest[1]),
            "ticks": int(rest[11]) + int(rest[12]),
            "start": int(rest[19]) / CLK,
            "rss": rss,
            "cmd": cmd,
        }
    return ps


# ---------------------------------------------------------------- one sample


class Monitor:
    def __init__(self, a: argparse.Namespace):
        self.a = a
        self.plan = read_plan(a.script)
        self.prev_cpu: list[tuple[int, int]] | None = None
        self.prev_ticks: dict[tuple[int, float], int] = {}
        self.prev_time = 0.0
        self.peak = 0

    def sample(self) -> None:
        now = time.monotonic()
        dt = now - self.prev_time if self.prev_time else 0.0
        self.prev_time = now

        cpu = read_cpu()
        use = lambda a, b: (b[0] - a[0]) / (b[1] - a[1]) if b[1] > a[1] else 0.0  # noqa: E731
        if self.prev_cpu:
            self.cpu = use(self.prev_cpu[0], cpu[0])
            self.cores = [use(a, b) for a, b in zip(self.prev_cpu[1:], cpu[1:])]
        else:
            self.cpu, self.cores = 0.0, [0.0] * (len(cpu) - 1)
        self.prev_cpu = cpu
        self.load = open("/proc/loadavg").read().split()[:3]
        self.mem = read_mem()
        self.uptime = float(open("/proc/uptime").read().split()[0])

        ps = read_procs()
        for p in ps.values():
            old = self.prev_ticks.get((p["pid"], p["start"]))
            p["cpu"] = (p["ticks"] - old) / CLK / dt * 100 if old is not None and dt else 0.0
            p["age"] = self.uptime - p["start"]
        self.prev_ticks = {(p["pid"], p["start"]): p["ticks"] for p in ps.values()}

        # The study: the newest `bash .../run_m2.sh <stages>`, and everything under it.
        runs = [
            p for p in ps.values()
            if len(p["cmd"]) > 1 and os.path.basename(p["cmd"][0]) in ("bash", "sh")
            and p["cmd"][1].endswith("run_m2.sh")
        ]  # fmt: skip
        self.run = max(runs, key=lambda p: p["start"]) if runs else None
        kids: dict[int, list[dict]] = {}
        for p in ps.values():
            kids.setdefault(p["ppid"], []).append(p)
        self.tree = []
        stack = [self.run] if self.run else []
        while stack:
            p = stack.pop()
            self.tree.append(p)
            stack += kids.get(p["pid"], [])
        self.run_rss = sum(p["rss"] for p in self.tree)
        self.peak = max(self.peak, self.run_rss)

        # Its log: --log, else where the study's output goes, else ~/m2b-wsl.log.
        self.log = self.a.log
        if not self.log and self.run:
            try:
                t = os.readlink(f"/proc/{self.run['pid']}/fd/1")
                if t.startswith("/") and os.path.isfile(t):
                    self.log = Path(t)
            except OSError:
                pass
        self.log = self.log or Path.home() / "m2b-wsl.log"
        try:
            self.lines = self.log.read_text(errors="replace").splitlines()
        except OSError:
            self.lines = []

        if self.run:
            self.stages = self.run["cmd"][2:]
        elif self.a.stages:
            self.stages = self.a.stages
        else:
            seen = [ln[3:].split(" ", 1)[0] for ln in self.lines if ln.startswith("== ")]
            self.stages = list(dict.fromkeys(s for s in seen if s != "done"))
        self.jobs = [Job(s, k, args) for s in self.stages for k, args in self.plan.get(s, [])]
        self.current, self.done = progress(self.jobs, self.lines)


# ---------------------------------------------------------------- drawing

BLOCKS = " ▁▂▃▄▅▆▇█"


def bar(frac: float, width: int) -> str:
    n = round(max(0.0, min(1.0, frac)) * width)
    return "█" * n + "░" * (width - n)


def dur(s: float) -> str:
    s = int(max(0, s))
    return f"{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}"


def short(cmd: list[str]) -> str:
    home = str(Path.home())
    return " ".join(os.path.basename(cmd[0]) if i == 0 else c for i, c in enumerate(cmd)).replace(
        home, "~"
    )


def compact(line: str) -> str:
    """A result line, shortened to its numbers."""
    try:
        r = json.loads(line)
    except ValueError:
        return line
    if not isinstance(r, dict):
        return line
    bits = []
    for k, v in r.items():
        if isinstance(v, float):
            bits.append(f"{k}={v:.4g}")
        elif isinstance(v, (int, str, bool)):
            bits.append(f"{k}={v}")
    return "✓ " + "  ".join(bits)


def doing(tree: list[dict]) -> str:
    """What the study's newest process is doing, and for how long."""
    for p in sorted(tree, key=lambda p: p["start"], reverse=True):
        name = " ".join([p["comm"], *p["cmd"][:2]])
        if "ccx" in name:
            return f"solving (CalculiX) {dur(p['age'])}"
        if "export" in name or "cargo" in name or "rustc" in name:
            return f"meshing (Clay) {dur(p['age'])}"
    return ""


def render(m: Monitor, w: int, h: int) -> list[tuple[str, str]]:
    out: list[tuple[str, str]] = []
    add = lambda text="", style="": out.append((text, style))  # noqa: E731
    bw = max(10, min(40, w - 50))

    if m.run:
        state = f"running {dur(m.run['age'])} (pid {m.run['pid']})"
        style = "good"
    else:
        state = "finished" if m.done else "not running"
        style = "warn"
    add(f"Clay study monitor   run_m2.sh {' '.join(m.stages) or '?'}   {state}", style)
    add(f"log {str(m.log).replace(str(Path.home()), '~')}    q quits", "dim")
    add()

    total = sum(j.total for j in m.jobs)
    got = sum(j.done for j in m.jobs)
    lost = sum(j.total - j.done for j in m.jobs if j.failed)
    failed = [j for j in m.jobs if j.failed]
    frac = (got + lost) / total if total else 0.0
    add(
        f"Progress [{bar(frac, bw)}] {frac:4.0%}   {got}/{total} results"
        + (f"   {len(failed)} failed ({lost} results lost)" if failed else ""),
        "bold",
    )
    for s in m.stages:
        js = [j for j in m.jobs if j.stage == s]
        if not js:
            add(f"  {s:<9} not in run_m2.sh", "bad")
            continue
        n, t = sum(j.done for j in js), sum(j.total for j in js)
        if all(j.finished for j in js):
            mark, st = ("✗", "bad") if any(j.failed for j in js) else ("✓", "good")
        elif any(j.done or j.failed for j in js) or (m.current < len(m.jobs) and m.jobs[m.current].stage == s):
            mark, st = "▶", "head"
        else:
            mark, st = "·", ""
        add(f"  {mark} {s:<9} {n:>3}/{t:<3}", st)
    if m.run and m.current < len(m.jobs):
        j = m.jobs[m.current]
        what = doing(m.tree)
        add(f"  now  {j.label()}   result {j.done + 1}/{j.total}" + (f"   {what}" if what else ""), "head")
    for j in failed:
        add(f"  failed  {j.label()}", "bad")
    add()

    cores = "".join(BLOCKS[round(c * (len(BLOCKS) - 1))] for c in m.cores)
    add(f"CPU  [{bar(m.cpu, bw)}] {m.cpu:4.0%}   cores {cores}   load {' '.join(m.load)}")
    total_mem = m.mem["MemTotal"]
    used = total_mem - m.mem["MemAvailable"]
    swap = m.mem["SwapTotal"] - m.mem["SwapFree"]
    mem_style = "bad" if used / total_mem > 0.9 else "warn" if used / total_mem > 0.75 else ""
    add(
        f"Mem  [{bar(used / total_mem, bw)}] {used / GB:.1f}/{total_mem / GB:.1f} GB"
        f"   study {m.run_rss / GB:.1f} GB (peak {m.peak / GB:.1f})"
        f"   swap {swap / GB:.1f}/{m.mem['SwapTotal'] / GB:.1f} GB",
        mem_style,
    )
    add()

    add(f"  {'pid':>7} {'cpu':>6} {'mem GB':>7} {'time':>8}  command", "dim")
    busy = sorted(m.tree, key=lambda p: (p["rss"], p["cpu"]), reverse=True)[: m.a.procs]
    for p in busy:
        add(f"  {p['pid']:>7} {p['cpu']:>5.0f}% {p['rss'] / GB:>7.2f} {dur(p['age']):>8}  {short(p['cmd']) or p['comm']}")
    if not busy:
        add("  (no study running)", "dim")
    add()

    add("── output " + "─" * max(0, w - 12), "dim")
    room = max(1, h - len(out))
    for line in m.lines[-room:]:
        if line.startswith("{"):
            add(compact(line), "good")
        elif line.startswith("FAILED"):
            add(line, "bad")
        elif line.startswith("== "):
            add(line, "head")
        elif "Error" in line or "Traceback" in line:
            add(line, "warn")
        else:
            add(line)
    return out


def run_curses(stdscr, m: Monitor) -> None:
    curses.curs_set(0)
    curses.use_default_colors()
    styles = {"": curses.A_NORMAL, "bold": curses.A_BOLD, "dim": curses.A_DIM}
    for n, (name, colour) in enumerate(
        [("good", curses.COLOR_GREEN), ("bad", curses.COLOR_RED), ("warn", curses.COLOR_YELLOW), ("head", curses.COLOR_CYAN)],
        start=1,
    ):
        curses.init_pair(n, colour, -1)
        styles[name] = curses.color_pair(n) | (curses.A_BOLD if name in ("bad", "head") else 0)
    stdscr.timeout(int(m.a.interval * 1000))
    while True:
        m.sample()
        h, w = stdscr.getmaxyx()
        stdscr.erase()
        for y, (text, style) in enumerate(render(m, w, h)[:h]):
            try:
                stdscr.addnstr(y, 0, text, w - 1, styles.get(style, 0))
            except curses.error:
                pass
        stdscr.refresh()
        if stdscr.getch() in (ord("q"), ord("Q"), 27):
            return


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--log", type=Path, help="the study's log (default: found from the running study)")
    ap.add_argument("--stages", nargs="+", help="when no study is running: the stages it ran")
    ap.add_argument("--script", type=Path, default=HERE / "run_m2.sh")
    ap.add_argument("--interval", type=float, default=2.0, help="seconds between updates")
    ap.add_argument("--procs", type=int, default=6, help="processes to list")
    ap.add_argument("--once", action="store_true", help="print one snapshot and exit")
    a = ap.parse_args()
    if a.log:
        a.log = a.log.expanduser()
    m = Monitor(a)
    if a.once or not sys.stdout.isatty():
        m.sample()
        time.sleep(1.0)  # CPU use needs two samples
        m.sample()
        w = os.get_terminal_size().columns if sys.stdout.isatty() else 120
        for text, _ in render(m, w, 60):
            print(text[:w])
        return
    locale.setlocale(locale.LC_ALL, "")
    try:
        curses.wrapper(run_curses, m)
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
