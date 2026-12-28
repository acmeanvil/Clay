# Live runs

Notes from running the [test design tasks](../../tasks/README.md) live with an agent over
Clay's MCP server. Each note records the agent, the model, the date and Clay's commit, a
table of results, and the findings grouped as guide, tools and tasks. The fixes go in
separate commits, which the note names.

| Run | Agent and model | Result |
| --- | --- | --- |
| [First run](2026-11-24-first-run.md) | not recorded | not recorded; findings only |
| [Second run](2026-11-24-second-run.md) | Claude Code (headless), Opus 5.5 | 5 of 5 passed |
| [Third run](2026-11-25-third-run.md) | Claude Code (headless), Opus 5.5, three attempts | 24 of 24 passed (8 tasks) |
| [Fourth run](2026-11-25-fourth-run.md) | Claude Code (headless), Sonnet 5.5 and Haiku 5.5 | 8 of 8 each |
| [Fifth run](2026-11-25-fifth-run.md) | Claude Code (headless), Opus, Sonnet and Haiku 5.5, two attempts | 12 of 12 (the two requirement briefs) |
| [Sixth run](2026-11-25-sixth-run.md) | Claude Code (headless), Opus, Sonnet and Haiku 5.5, two attempts | 10 of 12: Sonnet failed `manifold_printable` twice |
| [Seventh run](2026-11-26-seventh-run.md) | Claude Code (headless), Opus, Sonnet and Haiku 5.5, two attempts | 3 of 6 on `drained_block`: Opus 1, Sonnet 2, Haiku 0 |
| [Design loop, first run](2026-12-26-bracket-300n.md) | looking_glass, Sonnet 5.6 | bracket for 300 N, with `attempt.py` instead of the test tasks: 0.13% heavier than the best design |
| [Design loop, ten runs](2026-12-27-bracket-two.md) | Claude Code (Opus and Sonnet 5.6, Haiku 5.5) and Antigravity (Gemini 4 Neon and Carbon), two runs each | bracket with three values, over the design-loop server: 8 of 10 found the best design, Haiku was 0.4% heavier twice |
| [Design loop, twelve runs](2026-12-28-bracket-tapered.md) | Claude Code (Opus and Sonnet 5.6) and Antigravity (Gemini 4 Neon), two runs each on two problems | tapered bracket with six values: Opus and Neon found the best known design in 8 of 8, Sonnet was 0.2% to 2.7% heavier |

How to do a run: the `clay-live-run` skill (`.claude/skills/clay-live-run/SKILL.md`).
