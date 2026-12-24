# watcher-usage

A Claude mod that saves your Claude plan usage (the 5-hour and weekly limits, as a percentage with their reset times) to Watcher's data folder (`~/Library/Application Support/Watcher/` on macOS, `~/.local/share/Watcher/` on Linux, `%APPDATA%\Watcher\` on Windows) as `claude-usage.json` whenever it moves. Watcher reads that file to fill its Claude usage ring. The mod calls no server and reads no sign-in: the figures come from Claude Code itself.

Install it for every session:

```bash
claude plugin marketplace add /path/to/watcher/claude-mod
claude plugin install watcher-usage@watcher
```
