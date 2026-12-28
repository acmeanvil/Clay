# The design-loop server

[`design_server.py`](../experiments/bracket/design_server.py) offers the
[design loop](bracket-slice.md#the-design-loop) as MCP tools over stdio. When an agent runs
[`attempt.py`](../experiments/bracket/attempt.py) itself, it can also read and change the run
folder and its log. With the server, it can be given these tools and nothing else.

## The tools

| Tool | What it does | Cost |
| --- | --- | --- |
| `brief()` | the problem, what may change, the limits and the attempts left; the agent starts here | free |
| `mass(values)` or `mass(designs)` | the mass of one design, or of up to 20 at once, without a solve | free |
| `try_design(values, note, retry=false)` | builds, solves, judges and logs one design | one attempt; half a minute to a few minutes |
| `check(attempt)` | solves a passing attempt on a finer mesh | one attempt; longer than a try |
| `wait()` | the result of the call that is still running, or the last one's again | free |
| `history()` | every attempt, and the lightest pass | free |
| `submit(attempt)` | the final answer, once; closes the run | free |

`values` maps parameter names to numbers, such as `{"t": 7.5}`, and `designs` is a list of
those. In a list, a design with a bad name or number is refused on its own line and the rest
are still weighed. A try of values that already
have a result gives it again, free; `retry` is for a design that ended in an error.

Each tool runs one `attempt.py` command and returns its text. An attempt that ended in an
error is a result that says ERROR; a refusal is a tool error. Unknown arguments, wrong types,
names that aren't plain identifiers and numbers that aren't finite are refused before
`attempt.py` starts.

**Long solves.** Many clients stop waiting for a tool call after a few minutes. So a `mass`,
`try_design`, `check` or `submit` that hasn't ended after 100 seconds (`--wait`) answers
STILL RUNNING, which is not an error, and the agent calls `wait` until the result comes. Only
one of these runs at a time. Meanwhile `history` and `brief` answer, the same call again waits
for the one that is running, and any other is refused and uses no attempt. Calls also send
progress about every 10 seconds, if the client asks for it.

## Starting it

The maintainer fixes the problem and the run folder; no tool takes a path.

```sh
python design_server.py --problem <problem file> --run <run folder> [--program <package program>] \
  [--wait <seconds>]
```

It needs Puzzle's `dev` environment (which has the `mcp` package), with CalculiX on
`PUZZLE_SOLVER_PATH`, as in [the bracket slice](bracket-slice.md#how-to-run-it). Without
`--program`, `cargo` must be on the `PATH` to build Clay's `package` program. An MCP client
may pass on only a few environment variables, so set what is needed in its configuration:

```json
{
  "mcpServers": {
    "clay-design": {
      "command": "pixi",
      "args": [
        "run", "--frozen", "--manifest-path", "<Puzzle's pixi manifest>", "-e", "dev",
        "python", "<Clay>/experiments/bracket/design_server.py",
        "--problem", "<Clay>/experiments/bracket/problems/l_bracket.toml",
        "--run", "<a folder the agent can't open>/run-1"
      ],
      "env": { "PUZZLE_SOLVER_PATH": "<CalculiX's folder>" }
    }
  }
}
```

**Time limit:** set `--wait` below the client's own limit for a tool call.

A solve belongs to no call. If its call is cancelled or the client closes the connection, it
still runs to its end and its result is logged. A client that also kills the server's
processes stops the solve: the MCP Python library's client does this about two seconds after
disconnecting. The attempt is then logged as interrupted and counts, and `<run folder>/lock`
may be left behind. Delete it once no `attempt.py` is running.

What `attempt.py` writes to stderr goes to `<run folder>.server.log`, beside the run folder.

## What it protects

The server runs as the same user as the agent. **It protects the log only if the agent has no
other way to reach the files:** no shell, no file tools, and a run folder (and server log)
outside anything it can open. An agent with a shell can change the log as before, or run
`attempt.py` itself. The same goes for the problem file and the scripts.

In what goes to the agent, the run folder, the problem file's folder, the repository, the
home folder and the temporary folder are replaced by short names such as `<run>`; so are the
folders of Python, Puzzle, the solver and `--program`. This covers both slash styles and
doubled backslashes, and ignores case on Windows. Other folders, and other spellings of
these (such as Windows short names or `/mnt/c` paths), are not looked for. It is there to
keep paths out of the conversation, not to hide them from a determined agent.

## Afterwards

There is no tool for `confirm`. The maintainer runs it with `attempt.py`, on the same problem
and run folder:

```sh
python attempt.py confirm --problem <problem file> --run <run folder>
```
