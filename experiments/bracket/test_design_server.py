"""The design loop's MCP server, with a small script in attempt.py's place: what it passes
on, refuses, returns and hides. No solves. Run with Puzzle's environment, from the
repository's root:

    python -m pytest experiments/bracket/test_design_server.py
"""

from __future__ import annotations

import json
import math
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import anyio
import design_server
import pytest
from mcp import Client, StdioServerParameters

TOOLS = ["brief", "mass", "try_design", "check", "wait", "history", "submit"]
QUICK = ["brief", "history"]  # what the stand-in doesn't sleep in, when told so
TRY = {"values": {"t": 7}, "note": "why"}

# It does what its problem file says, and writes down how it was called.
STAND_IN = r"""
import json, os, sys, time
from pathlib import Path

if sys.argv[1:] == ["--help"]:
    sys.exit(0)
problem = Path(sys.argv[sys.argv.index("--problem") + 1])
do = json.loads(problem.read_text(encoding="utf-8"))

def note(**what):
    with (problem.parent / "calls.jsonl").open("a", encoding="utf-8") as file:
        file.write(json.dumps(what) + "\n")

note(event="start", argv=sys.argv[1:], time=time.time(), stdin=sys.stdin.read(),
     encoding=os.environ.get("PYTHONIOENCODING"))
if sys.argv[1] not in do.get("quick", []):
    time.sleep(do.get("sleep", 0))
sys.stderr.write(do.get("stderr", ""))
sys.stderr.flush()
os.write(2, do.get("raw_stderr", "").encode())
sys.stdout.buffer.write(do.get("bytes", "").encode("latin-1"))
sys.stdout.buffer.flush()
print(do.get("stdout", "done") * do.get("times", 1), end="", flush=True)
note(event="end", time=time.time(), command=sys.argv[1])
sys.exit(do.get("code", 0))
"""


class Bench:
    def __init__(self, folder: Path) -> None:
        self.script = folder / "stand_in.py"
        self.script.write_text(STAND_IN, encoding="utf-8")
        self.problem = folder / "problem" / "p.toml"
        self.problem.parent.mkdir()
        self.run = folder / "run"
        self.does()

    def does(self, **what) -> None:
        self.problem.write_text(json.dumps(what), encoding="utf-8")

    def loop(self, **options) -> design_server.Loop:
        return design_server.Loop(self.script, self.problem, self.run, **options)

    def calls(self, tool: str, *arguments: dict, **options) -> list:
        """Call a tool once for each set of arguments, one after another."""

        async def go():
            async with Client(design_server.make_server(self.loop(**options))) as client:
                return [await client.call_tool(tool, a) for a in arguments or [{}]]

        return anyio.run(go)

    def talk(self, steps, wait: float = 0.3) -> list[tuple[bool, str]]:
        """Each step's answer: a tool and its arguments, or a function to call between."""
        loop = self.loop(wait=wait)

        async def go():
            said = []
            async with Client(design_server.make_server(loop)) as client:
                for step in steps:
                    if callable(step):
                        step(loop)
                    else:
                        answer = await client.call_tool(*step)
                        said.append((answer.is_error, answer.content[0].text))
            return said

        try:
            return anyio.run(go)
        finally:
            if loop.job:
                loop.job.thread.join()

    def call(self, tool: str, arguments: dict | None = None) -> tuple[bool, str]:
        (answer,) = self.calls(tool, arguments or {})
        return answer.is_error, answer.content[0].text

    def events(self, event: str = "start") -> list[dict]:
        path = self.problem.parent / "calls.jsonl"
        lines = path.read_text(encoding="utf-8").splitlines() if path.exists() else []
        return [e for e in map(json.loads, lines) if e["event"] == event]

    def stdio(self, *more: str) -> list[str]:
        """The arguments that start the server as a process of its own."""
        code = (
            "import sys, pathlib, design_server\n"
            "design_server.EVERY = 0.2\n"
            "sys.exit(design_server.main(sys.argv[2:], pathlib.Path(sys.argv[1])))"
        )
        where = ["--problem", str(self.problem), "--run", str(self.run)]
        return ["-c", code, str(self.script), *where, *more]


@pytest.fixture
def bench(tmp_path):
    return Bench(tmp_path)


# --- what is passed on --------------------------------------------------------------------


def test_the_tools_are_the_seven(bench):
    async def go():
        async with Client(design_server.make_server(bench.loop())) as client:
            return (await client.list_tools()).tools

    tools = {t.name: t for t in anyio.run(go)}
    assert list(tools) == TOOLS
    for name, tool in tools.items():
        known, needed = design_server.ARGUMENTS[name]
        schema = tool.input_schema
        assert set(schema.get("properties", {})) == set(known)
        assert set(schema.get("required", [])) == set(needed)
        assert schema["additionalProperties"] is False and tool.description
    assert tools["brief"].description.startswith("Start here")


NOTE = "--retry \"quoted\" 'single' %PATH% & | ^ \\\n second line\r\n\tæøå Ω 中文 \\"


@pytest.mark.parametrize(
    ("tool", "arguments", "command", "rest"),
    [
        ("brief", {}, "brief", ["--as-tools"]),
        ("mass", {"values": {}}, "mass", []),
        ("mass", {"values": {"t": 7}}, "mass", ["--set=t=7.0"]),
        (
            "mass",
            {"designs": [{"t": 7, "r": 2.5}, {}, {"r": 1}]},
            "mass",
            ["--design=t=7.0,r=2.5", "--design=", "--design=r=1.0"],
        ),
        (
            "try_design",
            {"values": {"t": 7.25, "r_2": -1e-7}, "note": NOTE},
            "try",
            ["--set=t=7.25", "--set=r_2=-1e-07", f"--note={NOTE}"],
        ),
        ("try_design", {"values": {}, "note": "", "retry": True}, "try", ["--note=", "--retry"]),
        ("try_design", {"values": {}, "note": "--json", "retry": False}, "try", ["--note=--json"]),
        ("check", {"attempt": 3}, "check", ["3"]),
        ("history", {}, "history", []),
        ("submit", {"attempt": 12}, "submit", ["12"]),
    ],
)
def test_arguments_arrive_as_given(bench, tool, arguments, command, rest):
    assert bench.call(tool, arguments) == (False, "done")
    (called,) = bench.events()
    where = ["--problem", str(bench.problem.resolve()), "--run", str(bench.run.resolve())]
    assert called["argv"] == [command, *where, *rest]
    assert called["stdin"] == "" and called["encoding"] == "utf-8"


def test_the_program_is_passed_on(bench):
    program = bench.script.parent / "package.exe"
    bench.calls("history", program=program)
    assert bench.events()[0]["argv"][-2:] == ["--program", str(program.resolve())]


@pytest.mark.parametrize(
    ("tool", "arguments", "why"),
    [
        ("try_design", {"values": {"t=1": 1}, "note": ""}, "not a parameter name"),
        ("mass", {"values": {"--json": 1}}, "not a parameter name"),
        ("mass", {"values": {"t ": 1}}, "not a parameter name"),
        ("mass", {"values": {"t\n": 1}}, "not a parameter name"),
        ("mass", {"values": {"": 1}}, "not a parameter name"),
        ("mass", {"values": {"t": math.nan}}, "finite number"),
        ("mass", {"values": {"t": math.inf}}, "finite number"),
        ("mass", {"values": {"t": -math.inf}}, "finite number"),
        ("mass", {"values": {"t": 10**400}}, "finite number"),
        ("mass", {"values": {"t": "7"}}, "finite number"),
        ("mass", {"values": {"t": True}}, "finite number"),
        ("mass", {"values": {"t": None}}, "finite number"),
        ("mass", {"values": '{"t": 7}'}, "must be an object"),
        ("mass", {"values": [7]}, "must be an object"),
        ("mass", {}, "mass needs values, for one design, or designs"),
        ("mass", {"values": {"t": 7}, "designs": [{"t": 7}]}, "not both"),
        ("mass", {"designs": []}, "a list of 1 to 20 designs"),
        ("mass", {"designs": [{"t": 7}] * 21}, "a list of 1 to 20 designs"),
        ("mass", {"designs": {"t": 7}}, "a list of 1 to 20 designs"),
        ("mass", {"designs": [{"t": 7}, 7]}, "each of designs must be an object"),
        ("mass", {"designs": [{"t": "7"}, {"--json": 1}]}, "design 2 of the list: refused"),
        ("wait", {"seconds": 5}, "unknown argument 'seconds'"),
        ("try_design", {"values": {}}, "needs the argument note"),
        ("try_design", {"values": {}, "note": 3}, "note must be text"),
        ("try_design", {"values": {}, "note": "a\0b"}, "can't be passed on"),
        ("try_design", {"values": {}, "note": "x" * 2001}, "longer than 2000"),
        ("try_design", {"values": {}, "note": "", "retry": "yes"}, "true or false"),
        ("try_design", {"values": {}, "note": "", "retry": 1}, "true or false"),
        ("try_design", {"values": {}, "note": "", "run": "elsewhere"}, "unknown argument 'run'"),
        ("check", {"attempt": "1"}, "whole number"),
        ("check", {"attempt": 1.0}, "whole number"),
        ("check", {"attempt": True}, "whole number"),
        ("submit", {"attempt": -1}, "whole number"),
        ("submit", {"attempt": 1, "json": True}, "unknown argument 'json'"),
        ("brief", {"problem": "other.toml"}, "unknown argument 'problem'"),
        ("history", {"json": True}, "unknown argument 'json'"),
    ],
)
def test_bad_arguments_are_refused_before_a_child_starts(bench, tool, arguments, why):
    error, text = bench.call(tool, arguments)
    assert error and why in text and "no attempt used" in text
    assert bench.events() == []


def test_there_is_no_confirm(bench):
    error, text = bench.call("confirm")
    assert error and "Unknown tool" in text and bench.events() == []


# --- what comes back ----------------------------------------------------------------------


@pytest.mark.parametrize(
    ("does", "error", "text"),
    [
        ({"code": 0, "stdout": "PASS\nMass: 1 g"}, False, "PASS\nMass: 1 g"),
        ({"code": 1, "stdout": "no mesh"}, False, "ERROR, this did not succeed:\nno mesh"),
        ({"code": 2, "stdout": "Refused: no"}, True, "Refused: no"),
        ({"code": 2, "stdout": "", "stderr": "usage"}, True, "Refused. The server's log"),
        ({"code": 3, "stdout": "secret"}, True, "exit code 3"),
        ({"code": 1, "stdout": "", "stderr": "Traceback"}, True, "exit code 1"),
    ],
)
def test_exit_codes(bench, does, error, text):
    bench.does(**does)
    got = bench.call("history")
    assert got[0] == error and text in got[1]
    assert "secret" not in got[1] and "usage" not in got[1] and "Traceback" not in got[1]


def test_stderr_goes_to_the_log_and_output_does_not_break_anything(bench):
    bench.does(stderr="from python\n", raw_stderr="from C\n", bytes="\xff ", times=200_000)
    error, text = bench.call("history")
    assert not error and text.startswith("\ufffd done") and len(text) > 800_000
    assert "from" not in text
    log = bench.run.with_name("run.server.log").read_text(encoding="utf-8")
    assert "from python" in log and "from C" in log and "history" in log
    assert not bench.run.exists()  # nothing of the server's goes in the run folder


def test_an_unexpected_end_is_logged_in_full(bench):
    bench.does(code=7, stdout="half a result")
    bench.call("history")
    log = bench.run.with_name("run.server.log").read_text(encoding="utf-8")
    assert "half a result" in log and "exit code 7" in log


def written(path) -> list[str]:
    """A path in the ways it may turn up in a message."""
    text = os.path.realpath(path)
    forms = [text, text.replace("\\", "/"), text.replace("\\", "\\\\"), repr(text)]
    forms.append(text.replace("\\", "\\\\\\\\"))
    if os.name == "nt":
        forms += [text.upper(), text.lower().replace("\\", "/")]
    return forms


@pytest.mark.parametrize(
    ("folder", "name"),
    [
        (lambda b: b.run, "<run>"),
        (lambda b: b.problem.parent, "<problem>"),
        (lambda b: design_server.HERE.parent.parent, "<repository>"),
        (lambda b: Path.home(), "<home>"),
        (lambda b: tempfile.gettempdir(), "<temp>"),
    ],
)
@pytest.mark.parametrize("code", [0, 1, 2])
def test_no_path_reaches_the_agent(bench, folder, name, code):
    path = folder(bench)
    lines = [f"delete {form}/lock." for form in written(path)]
    bench.does(code=code, stdout="\n".join(lines))
    text = bench.call("history")[1]
    last = os.path.basename(os.path.realpath(path)).lower()
    assert text.count(name) == len(lines)
    for line in text.splitlines()[-len(lines) :]:
        assert line.lstrip("'").startswith("delete ")
        assert line.replace("'", "").startswith(f"delete {name}"), line
        assert last not in line.lower().replace(name, "")


# --- one at a time, and long calls --------------------------------------------------------


def test_two_calls_do_not_overlap_and_the_server_stays_awake(bench):
    bench.does(sleep=0.5)

    async def go():
        async with Client(design_server.make_server(bench.loop())) as client:
            async with anyio.create_task_group() as tasks:
                for tool in ("history", "brief"):
                    tasks.start_soon(client.call_tool, tool, {})
                await anyio.sleep(0.2)
                with anyio.fail_after(0.2):  # the event loop isn't blocked by a solve
                    await client.list_tools()

    anyio.run(go)
    first, second = sorted(e["time"] for e in bench.events("start"))
    assert second >= min(e["time"] for e in bench.events("end"))


def test_progress_is_sent(bench):
    bench.does(sleep=0.8)
    seen = []

    async def progress(value, total, message):
        seen.append((value, message))

    async def go():
        async with Client(design_server.make_server(bench.loop(every=0.1))) as client:
            await client.call_tool("history", {}, progress_callback=progress)
            await anyio.sleep(0.1)

    anyio.run(go)
    values = [v for v, _ in seen]
    assert len(values) >= 3 and values == sorted(set(values)) and "working" in seen[0][1]


def test_a_cancelled_call_lets_its_child_finish_before_the_next(bench):
    bench.does(sleep=1.0)

    async def go():
        # "legacy" sends real JSON-RPC, so a cancel is a message, as from a client.
        server = design_server.make_server(bench.loop())
        async with Client(server, mode="legacy") as client:
            with anyio.move_on_after(0.5) as scope:
                await client.call_tool("history", {})
            assert scope.cancelled_caught
            bench.does()
            answer = await client.call_tool("brief", {})
            assert not answer.is_error

    anyio.run(go)
    ends = [e["time"] for e in bench.events("end")]
    assert len(ends) == 2 and bench.events("start")[1]["time"] >= ends[0]


# --- solves that outlast a call -----------------------------------------------------------


def test_a_long_solve_answers_still_running_and_wait_gives_its_result(bench):
    bench.does(sleep=3.0, quick=QUICK, stdout="PASS")
    said = bench.talk([("wait", {}), ("try_design", TRY), ("history", {}), ("brief", {})])
    assert said[0] == (False, said[0][1]) and "Nothing is running, and nothing has" in said[0][1]
    error, text = said[1]
    assert not error and text.startswith("STILL RUNNING: try_design of t = 7 has run for ")
    assert "not an error" in text and "Call wait" in text and len(text) < 400
    assert said[2:] == [(False, "PASS")] * 2
    # history and brief answered while the solve ran, and nothing ran twice.
    ends = {e["command"]: e["time"] for e in bench.events("end")}
    assert ends["history"] < ends["brief"] < ends["try"]
    assert [e["argv"][0] for e in bench.events()] == ["try", "history", "brief"]


def test_wait_waits_again_and_then_gives_the_last_result_again(bench):
    bench.does(sleep=1.0, quick=QUICK, stdout="Attempt 1\nPASS")
    said = bench.talk([("check", {"attempt": 1}), *[("wait", {})] * 12], wait=0.2)
    texts = [text for _, text in said]
    running = [text for text in texts if text.startswith("STILL RUNNING: check of attempt 1")]
    assert not any(error for error, _ in said)
    assert texts.index("Attempt 1\nPASS") == len(running) >= 3  # the call, and two waits or more
    again = "Nothing is running. The last result, of check of attempt 1, again:\nAttempt 1\nPASS"
    assert set(texts[len(running) + 1 :]) == {again}
    assert len(bench.events()) == 1 and len(bench.events("end")) == 1


def test_wait_passes_on_a_refusal_or_an_error_as_it_was(bench):
    bench.does(sleep=0.6, code=2, stdout="Refused, no attempt used: no attempts left")
    patient = lambda loop: setattr(loop, "patience", 30)  # noqa: E731
    said = bench.talk([("try_design", TRY), patient, ("wait", {}), ("wait", {})], wait=0.1)
    assert said[0][0] is False and "STILL RUNNING" in said[0][1]
    assert said[1] == (True, "Refused, no attempt used: no attempts left")
    assert said[2][0] is True and said[2][1].endswith(said[1][1])


def test_the_same_call_again_waits_for_the_one_that_runs(bench):
    bench.does(sleep=1.5, quick=QUICK, stdout="PASS")
    patient = lambda loop: setattr(loop, "patience", 30)  # noqa: E731
    same = {"values": {"t": 7.0}, "note": "asked again", "retry": False}
    said = bench.talk([("try_design", TRY), ("try_design", same), patient, ("try_design", same)])
    assert [text[:13] for _, text in said] == ["STILL RUNNING", "STILL RUNNING", "PASS"]
    (started,) = bench.events()  # never a second solve
    assert started["argv"][-1] == "--note=why"


def test_another_call_that_needs_the_lock_is_refused_while_a_solve_runs(bench):
    bench.does(sleep=1.5, quick=QUICK, stdout="PASS")
    others = [
        ("try_design", {"values": {"t": 8}, "note": ""}),
        ("try_design", TRY | {"retry": True}),
        ("check", {"attempt": 1}),
        ("mass", {"values": {"t": 7}}),
        ("mass", {"designs": [{"t": 7}]}),
        ("submit", {"attempt": 1}),
    ]
    said = bench.talk([("try_design", TRY), *others, ("history", {})])
    for error, text in said[1:-1]:
        assert error and text.startswith("Refused, no attempt used: try_design of t = 7 is still")
        assert "Call wait" in text
    assert said[-1] == (False, "PASS")
    assert [e["argv"][0] for e in bench.events()] == ["try", "history"]


def test_a_bad_design_in_a_list_does_not_lose_the_others(bench):
    bench.does(stdout="Masses of 2 of 2 designs")
    designs = [{"t": 7}, {"t": "7"}, {"t": 8}, {"--json": 1}]
    (said,) = bench.talk([("mass", {"designs": designs})])
    assert said == (
        False,
        "Masses of 2 of 2 designs\n"
        "  design 2 of the list: refused, the value of t must be a finite number\n"
        "  design 4 of the list: refused, '--json' is not a parameter name",
    )
    assert bench.events()[0]["argv"][-2:] == ["--design=t=7.0", "--design=t=8.0"]


def test_a_client_that_goes_away_after_still_running_loses_nothing(bench):
    """A real server process: the solve outlasts the call and then the client."""
    bench.does(sleep=2.0)
    server = subprocess.Popen(
        [sys.executable, *bench.stdio("--wait", "0.3")],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        cwd=design_server.HERE,
        encoding="utf-8",
    )
    try:
        hello = {"protocolVersion": "2025-06-18", "capabilities": {}}
        hello["clientInfo"] = {"name": "test", "version": "0"}
        for message in (
            {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/call"}
            | {"params": {"name": "try_design", "arguments": TRY}},
        ):
            server.stdin.write(json.dumps(message) + "\n")
            server.stdin.flush()
        assert json.loads(server.stdout.readline())["id"] == 1
        answer = json.loads(server.stdout.readline())
        assert answer["id"] == 2 and not answer["result"].get("isError")
        assert "STILL RUNNING" in answer["result"]["content"][0]["text"]
        server.stdin.close()
        assert bench.events("end") == []
        server.wait(timeout=15)
    finally:
        server.kill()
        server.stdout.close()
    assert len(bench.events("end")) == 1 and len(bench.events()) == 1


def test_the_wait_must_be_above_zero(bench, capsys):
    where = ["--problem", str(bench.problem), "--run", str(bench.run), "--wait", "0"]
    with pytest.raises(SystemExit):
        design_server.main(where, bench.script)
    assert "--wait must be above zero" in capsys.readouterr().err


# --- the real process ---------------------------------------------------------------------


def test_over_stdio_with_the_librarys_client(bench):
    bench.does(sleep=0.7, stdout="solved Ω", raw_stderr="noise\n", stderr="more noise\n")
    seen = []

    async def progress(value, total, message):
        seen.append(value)

    async def go():
        server = StdioServerParameters(
            command=sys.executable,
            args=bench.stdio(),
            env=dict(os.environ),
            cwd=design_server.HERE,
        )
        with anyio.fail_after(30):
            async with Client(server) as client:
                names = [t.name for t in (await client.list_tools()).tools]
                answers = [
                    await client.call_tool(
                        "try_design",
                        {"values": {"t": 7}, "note": NOTE},
                        progress_callback=progress,
                    )
                    for _ in range(2)
                ]
                return names, answers

    names, answers = anyio.run(go)
    assert names == TOOLS and seen
    assert [(a.is_error, a.content[0].text) for a in answers] == [(False, "solved Ω")] * 2
    assert bench.events()[0]["argv"][-1] == f"--note={NOTE}"


def test_over_the_wire(bench):
    """A real server process, spoken to line by line: the tools, progress, NaN as a client
    could write it, and a disconnect during a solve, which lets the child finish."""
    bench.does(sleep=1.5)
    server = subprocess.Popen(
        [sys.executable, *bench.stdio()],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        cwd=design_server.HERE,
        encoding="utf-8",
    )

    def send(line: str) -> None:
        server.stdin.write(line + "\n")
        server.stdin.flush()

    def call(number: int, arguments: str) -> str:
        return (
            f'{{"jsonrpc":"2.0","id":{number},"method":"tools/call",'
            f'"params":{{"name":"mass","arguments":{arguments}}}}}'
        )

    try:
        hello = {"protocolVersion": "2025-06-18", "capabilities": {}}
        hello["clientInfo"] = {"name": "test", "version": "0"}
        send(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello}))
        assert json.loads(server.stdout.readline())["id"] == 1
        send('{"jsonrpc":"2.0","method":"notifications/initialized"}')
        for number, value in ((2, "NaN"), (3, "Infinity"), (4, "1e999")):
            send(call(number, f'{{"values":{{"t":{value}}}}}'))
            answer = json.loads(server.stdout.readline())
            assert answer["id"] == number and "finite" in json.dumps(answer["result"])
        assert bench.events() == []
        send('{"jsonrpc":"2.0","id":5,"method":"tools/list"}')
        listed = json.loads(server.stdout.readline())["result"]["tools"]
        assert [t["name"] for t in listed] == TOOLS
        token = '"_meta":{"progressToken":"p"},"name"'
        send(call(6, '{"values":{"t":7}}').replace('"name"', token))
        progress = json.loads(server.stdout.readline())
        assert progress["method"] == "notifications/progress"
        assert progress["params"]["progressToken"] == "p"
        server.stdin.close()  # the client goes away during the solve
        assert bench.events("end") == []
        server.wait(timeout=15)
    finally:
        server.kill()
        server.stdout.close()
    assert len(bench.events("end")) == 1


# --- starting -----------------------------------------------------------------------------


def test_it_does_not_start_without_a_problem(bench, capsys):
    with pytest.raises(SystemExit) as stop:
        design_server.main(["--run", str(bench.run)], bench.script)
    assert stop.value.code == 2 and "--problem" in capsys.readouterr().err


@pytest.mark.parametrize("how", ["missing", "broken"])
def test_it_says_when_attempt_py_cannot_start(bench, capsys, how):
    if how == "missing":
        bench.script.unlink()
    else:
        bench.script.write_text("import no_such_module\n", encoding="utf-8")
    where = ["--problem", str(bench.problem), "--run", str(bench.run)]
    assert design_server.main(where, bench.script) == 2
    said = capsys.readouterr()
    assert "can't start" in said.err and said.out == ""
    assert ("no_such_module" if how == "broken" else "stand_in.py") in said.err
