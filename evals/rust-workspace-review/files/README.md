# jobq

Reads the build queue file that the CI scheduler writes and prints the jobs in the order workers pick them up.

The workspace has two crates:

- `jobs-lib` loads a queue file into a `Queue` and orders its jobs.
- `jobq` is the command-line tool.

## Queue file

One job per line, as `key=value` fields separated by spaces. Lines that start with `#` are comments.

```
id=101 branch=release/2.4 priority=high worker=ci-03 started=1732190400 finished=1732190713 exit=0
id=102 branch=feature/login-retry
```

| Field | Meaning |
|---|---|
| `id` | Job number, unique in the file. Required. |
| `branch` | Git branch the job builds. Required. |
| `priority` | `low`, `normal`, `high` or `urgent`. Defaults to `normal`. |
| `worker` | Worker that took the job. |
| `started`, `finished` | Unix times. |
| `exit` | Exit code of the build. |

Release branches run ahead of everything else, then jobs run by priority and id.

## Usage

```
jobq jobs.txt
jobq jobs.txt --merge night-shift.txt
jobq jobs.txt --releases
jobq jobs.txt --running
```
