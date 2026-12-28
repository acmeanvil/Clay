"""The design loop as MCP tools, for an agent that gets these tools and nothing else.

    python design_server.py --problem problems/l_bracket.toml --run <folder> [--program EXE]
        [--wait SECONDS]

Each tool runs one command of attempt.py, on the problem and run folder given here: no tool
takes a path, and there is none for `confirm`, which the maintainer runs with attempt.py.
A command that takes the run's lock (a mass, a try, a check, a submit) goes on by itself. Its
call waits for it at most `--wait` seconds and then answers STILL RUNNING, and the tool `wait`
waits again: a client that gives up on a long call loses nothing.
MCP is spoken on stdin and stdout. Run it with Puzzle's `dev` environment, with CalculiX on
PUZZLE_SOLVER_PATH.

What this protects: the server runs as the same user as the agent. It keeps the run folder
and its log from the agent only if the agent has no other way to reach the files (no shell,
no file tools) and the run folder is outside anything it can open.

What attempt.py writes to stderr goes to <run folder>.server.log, beside the run folder.
"""

from __future__ import annotations

import argparse
import importlib.util
import math
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Annotated, Any

import anyio
from mcp.server.mcpserver import Context, MCPServer
from mcp_types import CallToolResult, TextContent
from pydantic import Field

HERE = Path(__file__).resolve().parent
EVERY = 10.0  # seconds between progress notifications
WAIT = 100.0  # seconds a call waits for its command before it answers STILL RUNNING
POLL = 0.05  # seconds between looks at a command that goes on by itself
DESIGNS_MOST = 20  # designs in one call of mass, as attempt.py's MASSES
NOTE_MOST = 2000  # characters: a command line has a limit
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")

# Each tool's arguments, and those it can't do without.
ARGUMENTS = {
    "brief": ((), ()),
    "mass": (("values", "designs"), ()),  # one of the two
    "try_design": (("values", "note", "retry"), ("values", "note")),
    "check": (("attempt",), ("attempt",)),
    "wait": ((), ()),
    "history": ((), ()),
    "submit": (("attempt",), ("attempt",)),
}

Values = Annotated[
    dict[str, float], Field(description='parameter names and numbers, such as {"t": 7.5}')
]
Designs = Annotated[
    list[dict[str, Any]],
    Field(description=f'up to {DESIGNS_MOST} designs, such as [{{"t": 7}}, {{"t": 7.5}}]'),
]
Attempt = Annotated[int, Field(description="the number of an attempt")]


# --- arguments ----------------------------------------------------------------------------


def finite(value: Any) -> bool:
    try:
        return type(value) in (int, float) and math.isfinite(value)
    except OverflowError:  # a whole number too large for a float
        return False


def wrong_arguments(tool: str, arguments: dict[str, Any]) -> str | None:
    """Why a call is refused, or None. The library would ignore an unknown argument and
    convert a wrong type, so this looks at them as they came."""
    known, needed = ARGUMENTS[tool]
    unknown = [n for n in arguments if n not in known]
    if unknown:
        takes = ", ".join(known) or "none"
        return f"unknown argument {unknown[0]!r}; {tool} takes: {takes}"
    missing = [n for n in needed if n not in arguments]
    if missing:
        return f"{tool} needs the argument {missing[0]}"
    if tool == "mass" and ("values" in arguments) == ("designs" in arguments):
        return "mass needs values, for one design, or designs, a list of them; not both"
    if "values" in arguments and (why := wrong_values(arguments["values"])):
        return why
    if "designs" in arguments:
        designs = arguments["designs"]
        if not isinstance(designs, list) or not 0 < len(designs) <= DESIGNS_MOST:
            return f"designs must be a list of 1 to {DESIGNS_MOST} designs"
        if not all(isinstance(design, dict) for design in designs):
            return "each of designs must be an object of names and numbers"
    if "note" in arguments:
        note = arguments["note"]
        if not isinstance(note, str):
            return "note must be text"
        if len(note) > NOTE_MOST:
            return f"note is longer than {NOTE_MOST} characters"
        if "\0" in note or any("\ud800" <= c <= "\udfff" for c in note):
            return "note has a character that can't be passed on"
    if "retry" in arguments and type(arguments["retry"]) is not bool:
        return "retry must be true or false"
    if "attempt" in arguments:
        attempt = arguments["attempt"]
        if type(attempt) is not int or not 0 < attempt < 10**9:
            return "attempt must be a whole number above zero"
    return None


def wrong_values(values: Any) -> str | None:
    """Why one design's values are refused, or None."""
    if not isinstance(values, dict):
        return "values must be an object of names and numbers"
    for name, value in values.items():
        if not isinstance(name, str) or not NAME.fullmatch(name):
            return f"{name!r} is not a parameter name"
        if not finite(value):
            return f"the value of {name} must be a finite number"
    return None


def settings(values: dict[str, float]) -> list[str]:
    return [f"--set={name}={float(value)!r}" for name, value in values.items()]


def several(designs: list[dict]) -> tuple[list[str], str]:
    """attempt.py's arguments for the designs that can be passed on, and a line for each that
    can't: one bad design doesn't lose the others' masses."""
    rest, refused = [], []
    for number, design in enumerate(designs, start=1):
        why = wrong_values(design)
        if why:
            refused.append(f"  design {number} of the list: refused, {why}")
        else:
            rest.append("--design=" + ",".join(f"{n}={float(v)!r}" for n, v in design.items()))
    return rest, "\n".join(refused)


def shown(values: dict[str, float]) -> str:
    return ", ".join(f"{name} = {value:g}" for name, value in values.items()) or "the defaults"


# --- paths --------------------------------------------------------------------------------


class Scrub:
    """Puts short names in place of local folders, however their paths are written."""

    def __init__(self, folders: Sequence[tuple[str, str | Path | None]]) -> None:
        found = {}
        for name, folder in folders:
            if not folder:
                continue
            for form in (os.path.abspath(folder), os.path.realpath(folder)):
                parts = re.split(r"[\\/]+", form.rstrip("\\/"))
                if len([p for p in parts if p]) < (2 if os.name == "nt" else 1):
                    continue  # a root: it is in every path
                # Any slashes between the parts, so also doubled backslashes.
                found.setdefault(r"[\\/]+".join(map(re.escape, parts)), name)
        flags = re.IGNORECASE if os.name == "nt" else 0
        # The longest first: a folder inside another gets its own name.
        self.rules = [
            (re.compile(pattern, flags), found[pattern])
            for pattern in sorted(found, key=len, reverse=True)
        ]

    def __call__(self, text: str) -> str:
        for pattern, name in self.rules:
            text = pattern.sub(f"<{name}>", text)
        return text


def folders(problem: Path, run: Path, program: Path | None) -> list:
    """What to replace. The first of two names for one folder is used."""
    puzzle = importlib.util.find_spec("puzzle")
    solvers = os.environ.get("PUZZLE_SOLVER_PATH", "").split(os.pathsep)
    temporary = [os.environ.get(n) for n in ("TEMP", "TMP", "TMPDIR")]
    home = [os.environ.get(n) for n in ("HOME", "USERPROFILE")]
    return [
        ("run", run),
        ("problem", problem.parent),
        ("repository", HERE.parent.parent),
        *(("temp", f) for f in (tempfile.gettempdir(), *temporary)),
        *(("home", f) for f in (os.path.expanduser("~"), *home)),
        # Not asked of attempt.py, but an error from a solve can name these.
        ("program", program and program.parent),
        ("puzzle", puzzle and puzzle.origin and Path(puzzle.origin).parent),
        ("python", sys.prefix),
        ("python", sys.base_prefix),
        *(("solver", f) for f in solvers),
    ]


# --- the child ----------------------------------------------------------------------------


def child_options() -> dict:
    """How attempt.py is started: never a shell, no stdin, UTF-8 output."""
    options = {"stdin": subprocess.DEVNULL, "env": os.environ | {"PYTHONIOENCODING": "utf-8"}}
    if os.name == "nt":
        options["creationflags"] = subprocess.CREATE_NO_WINDOW
    else:
        options["start_new_session"] = True  # a signal to the server's group misses it
    return options


class Job:
    """A command of attempt.py that takes the run's lock, running or ended. Its thread is not
    a daemon and belongs to no call: a call that is cancelled or a client that goes away
    doesn't stop it, and Python waits for it before the server's process ends. So attempt.py
    always gets to log its result."""

    def __init__(self, loop: Loop, what: str, same: tuple, rest: Sequence[str], more: str) -> None:
        self.what, self.same = what, same
        self.answer: CallToolResult | None = None  # set once, when it has ended
        self.started = time.monotonic()
        self.thread = threading.Thread(target=self.run, args=(loop, same[0], rest, more))
        self.thread.start()

    def run(self, loop: Loop, command: str, rest: Sequence[str], more: str) -> None:
        try:
            self.answer = loop.answer(*loop.child(command, rest), more)
        except Exception as exc:  # the server's own trouble, such as a log it can't write
            why = f"{type(exc).__name__}: {exc}"
            self.answer = result(loop.scrub(f"The server could not run this: {why}"), True)

    def seconds(self) -> float:
        return time.monotonic() - self.started


class Loop:
    """attempt.py on one problem and run folder: one command that takes the run's lock at a
    time, which goes on by itself (a `Job`), and one that only reads beside it."""

    def __init__(
        self,
        script: Path,
        problem: Path,
        run: Path,
        program: Path | None = None,
        every: float | None = None,
        wait: float | None = None,
    ) -> None:
        self.command = [sys.executable, str(script.resolve())]
        self.fixed = ["--problem", str(problem.resolve()), "--run", str(run.resolve())]
        if program:
            self.fixed += ["--program", str(program.resolve())]
        # Beside the run folder: attempt.py starts a run only in an empty one.
        self.log = run.resolve().with_name(f"{run.resolve().name}.server.log")
        self.scrub = Scrub(folders(problem.resolve(), run.resolve(), program))
        self.every = every or EVERY
        self.patience = wait or WAIT
        self.turn = anyio.Lock()
        self.job: Job | None = None  # the last command that took the lock, running or ended

    def child(self, command: str, rest: Sequence[str]) -> tuple[int, str]:
        """Run one command to its end: its exit code and what it printed."""
        with self.log.open("ab") as log:
            when = datetime.now(UTC).isoformat(timespec="seconds")
            log.write(f"--- {when} {command}\n".encode())
            log.flush()
            done = subprocess.run(
                [*self.command, command, *self.fixed, *rest],
                stdout=subprocess.PIPE,
                stderr=log,
                **child_options(),
            )
        text = done.stdout.decode("utf-8", errors="replace").replace("\r\n", "\n").strip()
        expected = done.returncode in (0, 2) or (done.returncode == 1 and text)
        with self.log.open("ab") as log:
            if not expected and text:
                log.write(f"stdout:\n{text}\n".encode())
            log.write(f"--- exit code {done.returncode}\n".encode())
        return done.returncode, text

    def answer(self, code: int, text: str, more: str = "") -> CallToolResult:
        """A child's end as a tool's result, with the server's own lines after it."""
        error = code not in (0, 1)
        if code == 1 and text:  # an attempt that ended in an error is a result
            text = f"ERROR, this did not succeed:\n{text}"
        elif code == 2:
            text = text or "Refused. The server's log says why; tell the maintainer."
        elif code != 0:  # also a crash, which Python ends with 1 and nothing printed
            error = True
            text = (
                f"attempt.py stopped unexpectedly (exit code {code}). See history for what "
                "was logged, and tell the maintainer: the server's log says why."
            )
        return result("\n".join(filter(None, (self.scrub(text), more))), error)

    async def start(
        self, context: Context, what: str, same: tuple, rest: Sequence[str], more: str = ""
    ) -> CallToolResult:
        """Start a command that takes the run's lock and wait for it a while. `same` is the
        command's name and what makes two calls the same: a call that is the same as the one
        running waits for that one, and never starts another. Any other is refused while
        one runs."""
        running = self.job
        if running is None or running.answer is not None:
            running = self.job = Job(self, what, same, rest, more)
        elif running.same != same:
            return result(
                f"Refused, no attempt used: {running.what} is still running, for "
                f"{running.seconds():.0f} s now, and only one such call runs at a time. Call "
                "wait for its result, then ask this again. history and brief answer meanwhile.",
                error=True,
            )
        return await self.wait_for(context, running)

    async def wait_for(self, context: Context, job: Job) -> CallToolResult:
        """A job's result if it ends within the server's patience; otherwise STILL RUNNING,
        which is a result and not an error."""
        start = reported = anyio.current_time()
        while job.answer is None:
            now = anyio.current_time()
            if now - start >= self.patience:
                return result(
                    f"STILL RUNNING: {job.what} has run for {job.seconds():.0f} s and is not "
                    "done. This is not an error, and nothing is lost. Call wait for its "
                    f"result: it waits up to {self.patience:g} s more, and you can call it "
                    "again. history and brief answer meanwhile; anything else is refused "
                    "until this is done."
                )
            if now - reported >= self.every:
                reported, seconds = now, round(job.seconds(), 2)
                await context.report_progress(seconds, message=f"working, {seconds:.0f} s")
            await anyio.sleep(min(POLL, self.every / 4))
        return job.answer

    async def wait(self, context: Context) -> CallToolResult:
        """The tool `wait`: the running job's result, or the last one's again."""
        job = self.job
        if job is None:
            return result(
                "Nothing is running, and nothing has finished since the server started. "
                "history lists every attempt so far."
            )
        if job.answer is None:
            return await self.wait_for(context, job)
        text = f"Nothing is running. The last result, of {job.what}, again:\n"
        return result(text + job.answer.content[0].text, bool(job.answer.is_error))

    async def call(self, context: Context, command: str, *rest: str) -> CallToolResult:
        """Wait for a turn and run a command that only reads, so beside a job. A call that is
        cancelled while its command runs still waits for it to end."""

        async def report() -> None:
            start = anyio.current_time()
            while True:
                await anyio.sleep(self.every)
                seconds = round(anyio.current_time() - start, 2)
                await context.report_progress(seconds, message=f"working, {seconds:.0f} s")

        async with anyio.create_task_group() as tasks:
            tasks.start_soon(report)
            async with self.turn:
                code, text = await anyio.to_thread.run_sync(self.child, command, rest)
            tasks.cancel_scope.cancel()
        return self.answer(code, text)


def result(text: str, error: bool = False) -> CallToolResult:
    return CallToolResult(content=[TextContent(type="text", text=text)], is_error=error)


# --- the server ---------------------------------------------------------------------------


class Server(MCPServer):
    """Refuses wrong and unknown arguments, which MCPServer itself would let through."""

    async def call_tool(self, name, arguments, context=None):
        if name in ARGUMENTS and (why := wrong_arguments(name, arguments)):
            return result(f"Refused, no attempt used: {why}", error=True)
        return await super().call_tool(name, arguments, context)

    async def list_tools(self):
        tools = await super().list_tools()
        for tool in tools:
            tool.input_schema = tool.input_schema | {"additionalProperties": False}
        return tools


def make_server(loop: Loop) -> Server:
    server = Server(
        "clay-design-loop",
        instructions="A design loop: change a part's values to make it light within its "
        "limits. Start with `brief`.",
        log_level="WARNING",
    )

    async def brief(context: Context) -> CallToolResult:
        return await loop.call(context, "brief", "--as-tools")

    async def mass(
        context: Context, values: Values | None = None, designs: Designs | None = None
    ) -> CallToolResult:
        if designs is None:
            rest, more, what = settings(values), "", f"mass of {shown(values)}"
        else:
            (rest, more), what = several(designs), f"mass of {len(designs)} designs"
            if not rest:
                return result(f"Refused, no attempt used:\n{more}", error=True)
        return await loop.start(context, what, ("mass", *rest), rest, more)

    async def try_design(
        values: Values,
        note: Annotated[str, Field(description="why you try this, for the log")],
        context: Context,
        retry: Annotated[bool, Field(description="try again a design that ended in an error")] = (
            False
        ),
    ) -> CallToolResult:
        again = ["--retry"] if retry else []
        same = ("try", *sorted(settings(values)), *again)  # the note may differ
        what = f"try_design of {shown(values)}"
        return await loop.start(context, what, same, [*settings(values), f"--note={note}", *again])

    async def check(attempt: Attempt, context: Context) -> CallToolResult:
        what, rest = f"check of attempt {attempt}", [str(attempt)]
        return await loop.start(context, what, ("check", *rest), rest)

    async def wait(context: Context) -> CallToolResult:
        return await loop.wait(context)

    async def history(context: Context) -> CallToolResult:
        return await loop.call(context, "history")

    async def submit(attempt: Attempt, context: Context) -> CallToolResult:
        what, rest = f"submit of attempt {attempt}", [str(attempt)]
        return await loop.start(context, what, ("submit", *rest), rest)

    for tool, description in (
        (
            brief,
            "Start here. The problem, what you may change, the limits and the attempts "
            "left. Uses no attempt.",
        ),
        (
            mass,
            "The mass of a design (values), or of several at once (designs), without "
            "solving. Uses no attempt.",
        ),
        (
            try_design,
            "Build, solve and judge one design; values left out keep their defaults. Uses "
            "one attempt, but values that already have a result give it again, free. Takes "
            "from half a minute to a few minutes. If it answers STILL RUNNING, call wait.",
        ),
        (
            check,
            "Solve a passing attempt again on a finer mesh. Uses one attempt. Takes longer "
            "than a try. If it answers STILL RUNNING, call wait.",
        ),
        (
            wait,
            "Wait for the try_design or check that is still running, and give its result; "
            "STILL RUNNING again if it needs longer. With nothing running, the last result "
            "again. Uses no attempt.",
        ),
        (history, "Every attempt so far, and the lightest pass. Uses no attempt."),
        (
            submit,
            "Your final answer: the number of a passing attempt. Only once, and it closes "
            "the run. Uses no attempt.",
        ),
    ):
        server.add_tool(tool, description=description, structured_output=False)
    return server


# --- starting -----------------------------------------------------------------------------


def arguments(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="The design loop as an MCP server (stdio).")
    add = parser.add_argument
    add("--problem", type=Path, required=True, help="the problem file (TOML)")
    add("--run", type=Path, required=True, help="this run's folder, out of the agent's reach")
    add("--program", type=Path, help="Clay's package program, instead of building it")
    waits = "seconds a call waits for a solve before it answers STILL RUNNING"
    add("--wait", type=float, default=WAIT, help=f"{waits} (default {WAIT:g})")
    args = parser.parse_args(argv)
    if not (math.isfinite(args.wait) and args.wait > 0):
        parser.error("--wait must be above zero")
    if not args.problem.is_file():
        parser.error(f"no problem file {args.problem}")
    if args.program and not args.program.is_file():
        parser.error(f"no program {args.program}")
    return args


def cannot_start(script: Path) -> str | None:
    """Why attempt.py can't be started (None if it can)."""
    try:
        done = subprocess.run(
            [sys.executable, str(script), "--help"],
            capture_output=True,
            timeout=300,
            **child_options(),
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return str(exc)
    if done.returncode:
        return done.stderr.decode("utf-8", errors="replace").strip() or (
            f"exit code {done.returncode}"
        )
    return None


def main(argv: Sequence[str] | None = None, script: Path = HERE / "attempt.py") -> int:
    args = arguments(argv)
    why = cannot_start(script)
    if why:
        print(f"design_server: {script.name} can't start:\n{why}", file=sys.stderr)
        return 2
    loop = Loop(script, args.problem, args.run, args.program, wait=args.wait)
    try:
        loop.log.parent.mkdir(parents=True, exist_ok=True)
        loop.log.open("ab").close()
    except OSError as exc:
        print(f"design_server: can't write the log: {exc}", file=sys.stderr)
        return 2
    make_server(loop).run("stdio")
    return 0


if __name__ == "__main__":
    sys.exit(main())
