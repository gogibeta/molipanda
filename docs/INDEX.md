# Docs map

Read in this order.

| File | What it answers |
|---|---|
| `STATUS.md` | What actually works today, with the verified site table. **Start here.** |
| `TODO.md` | What to do next, ordered by impact. |
| `MISTAKES.md` | What I got wrong and the rule that prevents a repeat. |
| `handoff/LATEST.md` | Where things run, how to rebuild, what was true at handoff. |
| `LESSONS.md` | Append-only `TRIGGER -> RULE` log. |
| `CLOUDFLARE_SOLVER.md` | Agent handoff, MCP statuses, provider references and test scope. |
| `MOLI_ENGINE_PATCH.md` | Exact engine diffs + rebuild steps. |
| `TEST_SITES.txt` | Challenge page list used for testing. |
| `CFSOLVE.md` | How the pure-Rust solver works, how it is installed, measured results and limits. |

Ground rule: only `STATUS.md` is allowed to claim that something works, and only
when a command produced that exact output.
