# probes/

Python diagnosis probes that run under NMS.py (`nmspy`) and pyMHF.

- Probes are read-only by default.
- Probe output goes to `probes/output/`, which is git-ignored.
- The virtual environment lives in `probes/.venv/` (git-ignored) and is created by `./dev probe-env`.
- `nmspy` is pinned to the installed game build.

## Probe Workbench

The optional Probe Workbench is a separate Rust developer binary, the evolved Probe Session Companion. Start it with `./dev workbench`; `./dev companion` is an alias. The Workbench binary itself needs neither Python nor `probes/.venv/`. Its `test-probes` step and its Game_Launch use the virtual environment, which the runner reports.

- It attaches read-only to an existing session: `session.json` and `session.jsonl` stay untouched. It never stops NMS or pyMHF.
- Its output area is `probes/output/<session-id>/companion/<run-id>/`. The Run_Record is `probes/output/<session-id>/companion/<run-id>/run-record.json`. The Pipeline_Record and its Attempt output go under `pipeline/`, and imported screenshots go under `screenshots/`. Its settings and not-yet-attached Pipeline_Records go under the git-ignored `.iss/workbench/`.
- A real `probe-run` is started only by a user click in the Workbench, or by running the printed command in a terminal. The Workbench creates no session directory itself. The runner creates one during a real `probe-run`, and the Workbench attaches to the directory that the runner's result names.
- The rules are in [ADR-0011](../docs/design/ADR-0011-probe-workbench-allowlisted-launches.md) and the procedure is in [probe-sessions.md](../docs/testing/probe-sessions.md).
