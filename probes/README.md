# probes/

Python diagnosis probes that run under NMS.py (`nmspy`) and pyMHF.

- Probes are read-only by default.
- Probe output goes to `probes/output/`, which is git-ignored.
- The virtual environment lives in `probes/.venv/` (git-ignored) and is created by `./dev probe-env`.
- `nmspy` is pinned to the installed game build.
