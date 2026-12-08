# probes/

Python diagnosis probes that run under NMS.py (`nmspy`) and pyMHF.

- Probes are read-only by default.
- Probe output goes to `probes/output/`, which is git-ignored.
- The virtual environment lives in `probes/.venv/` (git-ignored) and is created by `./dev probe-env`.
- `nmspy` is pinned to the installed game build.

## Companion

The optional Probe Session Companion is a separate Rust developer binary (`./dev companion`). It needs neither Python nor `probes/.venv/`.

- It attaches read-only to an existing session: `session.json` and `session.jsonl` stay untouched.
- Its only output area is `probes/output/<session-id>/companion/<run-id>/`. The Run_Record is `probes/output/<session-id>/companion/<run-id>/run-record.json`, and imported screenshots go under `probes/output/<session-id>/companion/<run-id>/screenshots/`.
- It does not create or delete session directories.
