Write the command-line tool `logstat` in this project. Use any crates you like. It counts log lines per service and is used in shell scripts.

A valid line is `<timestamp> <LEVEL> <service> <message>`, separated by single spaces. LEVEL is DEBUG, INFO, WARN or ERROR. The message may be empty or contain spaces. All other lines are malformed, also when they are not valid UTF-8 in the first three fields; bytes in the message do not matter. Empty lines are skipped and not counted.

```
logstat [--level LEVEL] [--top N] [FILE]
```

- Reads FILE, or standard input when FILE is missing or `-`.
- `--level` counts only lines of that level or a more severe one. `--top` prints only the first N rows.
- Prints one row per service, `<count><TAB><service>`: highest count first, equal counts in alphabetical order.
- When there were malformed lines, prints `logstat: skipped N malformed lines` to standard error (`1 malformed line` for one). The exit code is still 0.
- Exit code 1 when the file cannot be read, with a message on standard error that names the file. Exit code 2 for wrong arguments.
