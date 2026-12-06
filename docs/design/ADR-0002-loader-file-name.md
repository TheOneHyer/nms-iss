# ADR-0002: Keep the crate loader filename `iss_dll.dll`

- Status: Accepted
- Date: 2026-12-06
- Requirements: 6.5, 10.1, 10.2, 10.3

## Decision

The `iss-dll` crate is named `iss_dll` and its `cdylib` output is **`iss_dll.dll`**. No build task, test, script, or packaging step may create, copy, download, or rename an artifact to **`winhttp.dll`**.

Keep the crate-name invariant test and the recursive `target/` artifact scan. The artifact scan fails on a case-insensitive `winhttp.dll` match and names the offending path. Any future deployment filename is a separate, later decision; it does not authorize a `winhttp.dll` build artifact.

## Context

Windows gives special meaning to DLL names in the game executable's directory. An export-less or incompatible `winhttp.dll` placed in `Binaries` can prevent `NMS.exe` from starting, and another installed loader may already own that name. A distinctive ISS-owned name avoids that collision while the loader integration is still being diagnosed.

## Consequence

The workspace has one invariant output name for its DLL crate, and CI and local fast checks enforce it. Builds cannot silently produce the dangerous filename. Future loader-and-skeleton and packaging work must use an approved loading mechanism and a non-conflicting deployment design rather than relying on an incidental Cargo output name.
