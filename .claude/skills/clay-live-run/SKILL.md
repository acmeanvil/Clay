---
name: clay-live-run
description: Run Clay's test design tasks live with an AI agent over the clay-mcp server, score the results with clay-check, and record the findings. Use when asked to do a live run, evaluate an agent or model on the tasks, or turn a run's transcript into fixes.
---

# A live run of the test design tasks

Milestone 1 asks whether an agent can design parts through Clay's MCP tools. A live run
answers that for one agent and model on a set of tasks. Its findings are what decide the
next changes to the guide, the renders, `measure` and the tasks (see commit 88dd885 for
the first run's findings).

## 1. Build the server and checker

```sh
cargo build --release   # target/release/clay-mcp, target/release/clay-check
```

The agent's client needs `target/release/clay-mcp` as a stdio MCP server. For
looking_glass, see the README's `[[mcp_servers]]` entry.

## 2. Run each task in its own empty folder

```sh
mkdir -p /tmp/clay-runs/<date>/<task>   # outside the repo, so nothing gets committed
target/release/clay-check --prompt tasks/<task>.toml   # the prompt to give the agent
```

Start the agent's session in that folder and give it the prompt unchanged. Don't help it
along: a hint during the run makes the result meaningless. Keep the transcript.

## 3. Score

```sh
target/release/clay-check tasks/<task>.toml /tmp/clay-runs/<date>/<task>/<task>.rhai
```

The checker exits 1 if any check fails. A missing `<task>.rhai` counts as a failure.

## 4. Read the transcript, not just the score

For each task, note:

- Pass or fail, and which checks failed.
- Tool calls: how many `build`, `render` and `measure` calls, and roughly how long they took.
- Where the agent was misled: the guide was unclear, a render hid something, `measure`
  wording led it the wrong way, an error message didn't say what to fix.
- Whether a failing check was really the agent's fault. If a correct design failed, the
  check is too strict: add the design to `tasks/right/` and fix the check.
- New mistakes worth keeping as `tasks/wrong/<task>__<mistake>.rhai` (see the
  `clay-new-task` skill).

## 5. Record and act

Write the findings up as `docs/runs/<date>-<name>.md`: agent, model, date, Clay's commit,
a table of results, then the findings grouped as guide, tools, tasks. Add it to the table in
`docs/runs/README.md`. Then make the fixes as separate commits, and
re-run the tasks they affect. Never put a task's solution into the guide while fixing it
(the tests forbid it).
