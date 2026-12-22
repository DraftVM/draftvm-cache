# Contributing

Bug reports and pull requests are welcome.

**Reporting a bug:** run `.claude/skills/debug-cache/diagnose.sh` and paste its output into the issue, with the `pack:` and `cache:` lines of the build. It replaces your home folder with `~`, but it still shows paths and project names, so read it before you post.

**Sending a change:** open an issue first for anything large. Add a test that fails without your change, and run the checks listed in [AGENTS.md](AGENTS.md). [change-cache](.claude/skills/change-cache/SKILL.md) lists what must stay true.

Working with a coding agent? The repo has skills for [debugging](.claude/skills/debug-cache/SKILL.md) and [changing](.claude/skills/change-cache/SKILL.md) the cache. Claude Code finds them by itself; point other agents at `AGENTS.md`.

Contributions are accepted under the [Apache-2.0 license](LICENSE), as its section 5 describes. There is no separate agreement to sign.
