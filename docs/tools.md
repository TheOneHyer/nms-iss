# Tools inventory

<!-- Generated from tools/tools.toml by tools/install-devtools.ps1. Do not edit by hand. -->

Every developer tool ISS needs, with its purpose, the minimum version the doctor accepts, the version recorded on the developer machine, and its official first-party source. An empty "Recorded" cell means the installer has not recorded that tool yet.

| Tool | Purpose | Min | Recorded | Official source | First spec |
|------|---------|-----|----------|-----------------|------------|
| rustup | Rust toolchain installer | 1.28.0 | 1.29.3 | winget `Rustlang.Rustup` | project-foundation |
| rust | Rust compiler and cargo (x86_64-pc-windows-msvc host, rustfmt, clippy) | 1.100.1 | 1.100.1 | rustup `stable-x86_64-pc-windows-msvc` (https://rustup.rs) | project-foundation |
| vs_buildtools | MSVC C++ toolchain and Windows SDK (linker, C compiler) | 17.0 | 18.11.12402.416 | winget `Microsoft.VisualStudio.2022.BuildTools` | project-foundation |
| git | Git for Windows, the single Git used from Windows and WSL | 2.50 | 2.53.0 | winget `Git.Git` | project-foundation |
| gh | GitHub CLI (repository creation, auth, CI runs) | 2.90 | 2.97.0 | winget `GitHub.cli` | project-foundation |
| python | python.org Python 3.13 for the probe virtual environment | 3.13.0 | 3.13.17 | winget `Python.Python.3.13` | project-foundation |
| pwsh | PowerShell 7 (Windows tool bridge and scripts) | 7.4 | 7.6.10 | winget `Microsoft.PowerShell` | project-foundation |
| pester | PowerShell test runner (Pester 5) for the script test suite | 5.5 | 5.9.1 | PowerShell Gallery `Pester` (https://www.powershellgallery.com/packages/Pester) | project-foundation |
| cargo_deny | License and advisory check | 0.18 | 0.22.2 | crates.io `cargo-deny` (https://crates.io/crates/cargo-deny) | project-foundation |
| jdk | Eclipse Temurin JDK 25, required by Ghidra 12.2 | 25 | 25.0.5.1 | winget `EclipseAdoptium.Temurin.25.JDK` | project-foundation |
| ghidra | Static reverse engineering | 12.2 | 12.2 | GitHub releases (https://github.com/NationalSecurityAgency/ghidra/releases) | project-foundation |
| x64dbg | Dynamic reverse engineering (portable build) | 2026-05-27 | 2026-05-27 | GitHub releases (https://github.com/x64dbg/x64dbg/releases) | project-foundation |

## Python probe pins

| Key | Value |
|-----|-------|
| nmspy_default | 187080.0 |
| pymhf | 0.2.5 |
