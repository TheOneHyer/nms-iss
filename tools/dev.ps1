<#
.SYNOPSIS
    ISS task dispatcher: the single Windows_Tool_Bridge entry point.

.DESCRIPTION
    Run from WSL as `./dev <task> [args...]` or from Windows as
    `pwsh -NoProfile -File tools/dev.ps1 <task> [args...]`.

    Every external program is called with an argument array (`& $exe @argList`).
    No argument value is ever embedded in a command string, so paths that
    contain spaces or apostrophes stay a single argument.

    Tasks:
      check           fmt check, clippy -D warnings, workspace tests, winhttp artifact scan,
                      then RE notes lint
      fmt             cargo fmt --all
      build [-Dist]   cargo build --workspace (adds --profile dist with -Dist)
      test            cargo test --workspace
      deny            cargo deny check
      doctor          cargo run -p iss-tools -- doctor [args...]
      re-lint [args]  cargo run -q -p iss-tools -- re-lint [args...]
      sigscan [args]  cargo run -q -p iss-tools -- sigscan [args...]
      probe-check [args]
                      cargo run -q -p iss-tools -- probe-check [args...]
      workbench [args]
                      Staged build of iss-companion under .iss\workbench\build
                      (outside target/, so the running exe is not locked),
                      then runs the staged iss-companion.exe
                      -Session/-OutputRoot/-Checklists/-RepoRoot forward as
                      --session/--output-root/--checklists/--repo-root
      companion [args]
                      Alias of workbench
      probe-run [args]
                      tools/probe-run.ps1 in a child pwsh (prepares only; the user runs pyMHF)
      backup-saves    tools/backup-saves.ps1 [args...]
      restore-saves   tools/restore-saves.ps1 [args...]
      sync-reference  tools/sync-reference.ps1 [args...]
      probe-env       tools/setup-probe-env.ps1 [args...]
      test-probes     Probe_Test_Suite: probes\.venv python -m unittest discover
      test-scripts    Pester 5 against tools/tests/
      ci              check, release + dist builds, artifact scan, deny, test-scripts,
                      probe-env when probes\.venv is missing, then test-probes
      echo-args       print every received argument as a JSON array (diagnostic)
#>

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$scriptArgs = @($args)
$RepoRoot = Split-Path -Parent $PSScriptRoot
$ToolsDir = $PSScriptRoot

function Write-Usage {
    [Console]::Error.WriteLine('usage: dev <task> [args...]')
    [Console]::Error.WriteLine('tasks: check fmt build test deny doctor re-lint sigscan probe-check workbench companion probe-run backup-saves restore-saves sync-reference probe-env test-probes test-scripts ci echo-args')
}

function Exit-Unavailable([string]$Task, [string]$Path) {
    [Console]::Error.WriteLine("task '$Task' not available yet: $Path missing")
    exit 3
}

function Assert-Path([string]$Task, [string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { Exit-Unavailable $Task $Path }
}

function Get-Cargo {
    $cmd = Get-Command -Name 'cargo' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $cmd) { return $cmd.Source }
    $fallback = Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $fallback) { return $fallback }
    [Console]::Error.WriteLine("cargo not found on PATH or at '$fallback'; run tools/install-devtools.ps1")
    exit 4
}

function Get-Pwsh {
    $self = (Get-Process -Id $PID).Path
    if ($self) { return $self }
    return 'pwsh'
}

# Runs one named step and stops the whole task on the first failure.
function Invoke-Step([string]$Name, [string]$Exe, [string[]]$ArgList) {
    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Exe @ArgList
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        [Console]::Error.WriteLine("step '$Name' failed (exit $code)")
        exit $code
    }
}

function Invoke-Cargo([string]$Name, [string[]]$ArgList) {
    Assert-Path $script:Task (Join-Path -Path $RepoRoot -ChildPath 'Cargo.toml')
    Invoke-Step $Name (Get-Cargo) $ArgList
}

# Runs one iss-tools subcommand through cargo with the task's arguments.
function Invoke-IssTool([string]$Command, [string[]]$ArgList) {
    Assert-Path $script:Task (Join-Path -Path $RepoRoot -ChildPath 'crates\iss-tools\Cargo.toml')
    Invoke-Cargo "iss-tools $Command" (@('run', '-q', '-p', 'iss-tools', '--', $Command) + $ArgList)
}

# Builds the developer-only Workbench into a staged target directory outside
# target/ and runs the staged exe. Keeping the running executable out of the
# workspace target directory lets a `./dev check` started from inside the
# Workbench rebuild and test without hitting the Windows lock on its own exe.
# The four PowerShell-style launcher options map to the clap long options;
# every value stays a separate argument so paths with spaces or apostrophes
# are passed intact.
function Invoke-Workbench([string[]]$ArgList) {
    $forwarded = [System.Collections.Generic.List[string]]::new()
    foreach ($arg in $ArgList) {
        if ($arg -ieq '-Session') { $forwarded.Add('--session') }
        elseif ($arg -ieq '-OutputRoot') { $forwarded.Add('--output-root') }
        elseif ($arg -ieq '-Checklists') { $forwarded.Add('--checklists') }
        elseif ($arg -ieq '-RepoRoot') { $forwarded.Add('--repo-root') }
        else { $forwarded.Add($arg) }
    }

    $stagedTarget = Join-Path -Path $RepoRoot -ChildPath '.iss\workbench\build'
    $stagedExe = Join-Path -Path $stagedTarget -ChildPath 'debug\iss-companion.exe'

    $previousTarget = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $stagedTarget
        Invoke-Cargo 'iss-companion staged build' @('build', '-p', 'iss-companion')
    }
    finally {
        if ($null -eq $previousTarget) {
            Remove-Item -LiteralPath 'Env:CARGO_TARGET_DIR' -ErrorAction SilentlyContinue
        }
        else {
            $env:CARGO_TARGET_DIR = $previousTarget
        }
    }

    Assert-Path $script:Task $stagedExe
    Invoke-Step 'iss-companion' $stagedExe $forwarded.ToArray()
}

# winhttp.dll artifact scan over target/ (iss-tools scan-artifacts). Runs from the
# repo root (the dispatcher pushes there), so `target` is the workspace target dir.
# A missing target/ passes with a note; any hit or unreadable entry fails the step.
function Invoke-ArtifactScan {
    Invoke-Cargo 'winhttp artifact scan' @('run', '-q', '-p', 'iss-tools', '--', 'scan-artifacts', 'target')
}

# Runs a tools/*.ps1 script in a child pwsh so its parameters bind normally.
function Invoke-ToolScript([string]$Task, [string]$FileName, [string[]]$ArgList, [switch]$NoExit) {
    $path = Join-Path -Path $ToolsDir -ChildPath $FileName
    Assert-Path $Task $path
    $pwshArgs = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $path) + $ArgList
    & (Get-Pwsh) @pwshArgs
    $script:LastToolScriptExitCode = $LASTEXITCODE
    if (-not $NoExit) { exit $script:LastToolScriptExitCode }
}

function Invoke-Check {
    Invoke-Cargo 'cargo fmt --check' @('fmt', '--all', '--', '--check')
    Invoke-Cargo 'cargo clippy' @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings')
    Invoke-Cargo 'cargo test' @('test', '--workspace')
    Invoke-ArtifactScan
    Invoke-IssTool 're-lint' @()
}

function Invoke-Deny {
    Invoke-Cargo 'cargo deny check' @('deny', 'check')
}

function Invoke-TestScripts {
    $testsDir = Join-Path -Path $ToolsDir -ChildPath 'tests'
    Assert-Path 'test-scripts' $testsDir
    $pester = Get-Module -ListAvailable -Name Pester |
        Where-Object { $_.Version -ge [version]'5.5' } |
        Sort-Object -Property Version -Descending |
        Select-Object -First 1
    if ($null -eq $pester) {
        [Console]::Error.WriteLine('Pester 5.5 or newer is not installed; run tools/install-devtools.ps1')
        exit 4
    }
    Write-Host "==> Pester $($pester.Version) on $testsDir" -ForegroundColor Cyan
    Import-Module -Name $pester.Path -Force
    $cfg = New-PesterConfiguration
    $cfg.Run.Path = $testsDir
    $cfg.Run.PassThru = $true
    $cfg.Output.Verbosity = 'Detailed'
    $result = Invoke-Pester -Configuration $cfg
    if ($result.FailedCount -gt 0 -or $result.Result -ne 'Passed') {
        [Console]::Error.WriteLine("step 'test-scripts' failed ($($result.FailedCount) failed)")
        exit 1
    }
}

function Invoke-TestProbes {
    $python = Join-Path -Path $RepoRoot -ChildPath 'probes\.venv\Scripts\python.exe'
    if (-not (Test-Path -LiteralPath $python -PathType Leaf)) {
        [Console]::Error.WriteLine("task 'test-probes' not available: probe virtual environment missing at '$python'; run ./dev probe-env")
        exit 4
    }
    Invoke-Step 'probe tests' $python @('-m', 'unittest', 'discover', '-s', 'probes\tests', '-t', 'probes', '-v')
}

function Invoke-Ci {
    Invoke-Check
    Invoke-Cargo 'cargo build --release' @('build', '--workspace', '--release')
    Invoke-Cargo 'cargo build --profile dist' @('build', '--workspace', '--profile', 'dist')
    Invoke-ArtifactScan
    Invoke-Deny
    Invoke-TestScripts

    $venv = Join-Path -Path $RepoRoot -ChildPath 'probes\.venv'
    if (-not (Test-Path -LiteralPath $venv -PathType Container)) {
        Invoke-ToolScript 'probe-env' 'setup-probe-env.ps1' @() -NoExit
        if ($script:LastToolScriptExitCode -ne 0) {
            [Console]::Error.WriteLine("step 'probe-env' failed (exit $($script:LastToolScriptExitCode))")
            exit $script:LastToolScriptExitCode
        }
    }
    Invoke-TestProbes
}

if ($scriptArgs.Count -eq 0) {
    Write-Usage
    exit 2
}

$script:Task = [string]$scriptArgs[0]
[string[]]$rest = @($scriptArgs | Select-Object -Skip 1)

Push-Location -LiteralPath $RepoRoot
try {
    switch ($script:Task) {
        'echo-args' {
            ConvertTo-Json -InputObject @($rest) -Compress -EscapeHandling Default
        }
        'check' { Invoke-Check }
        'fmt' { Invoke-Cargo 'cargo fmt' (@('fmt', '--all') + $rest) }
        'build' {
            $cargoArgs = @('build', '--workspace')
            $extra = @($rest | Where-Object { $_ -ine '-Dist' })
            if ($rest.Count -ne $extra.Count) { $cargoArgs += @('--profile', 'dist') }
            Invoke-Cargo 'cargo build' ($cargoArgs + $extra)
        }
        'test' { Invoke-Cargo 'cargo test' (@('test', '--workspace') + $rest) }
        'deny' { Invoke-Deny }
        'doctor' {
            Assert-Path 'doctor' (Join-Path -Path $RepoRoot -ChildPath 'crates\iss-tools\Cargo.toml')
            Invoke-Cargo 'iss-tools doctor' (@('run', '-q', '-p', 'iss-tools', '--', 'doctor') + $rest)
        }
        're-lint' { Invoke-IssTool 're-lint' $rest }
        'sigscan' { Invoke-IssTool 'sigscan' $rest }
        'probe-check' { Invoke-IssTool 'probe-check' $rest }
        'workbench' { Invoke-Workbench $rest }
        'companion' { Invoke-Workbench $rest }
        'probe-run' { Invoke-ToolScript 'probe-run' 'probe-run.ps1' $rest }
        'backup-saves' { Invoke-ToolScript 'backup-saves' 'backup-saves.ps1' $rest }
        'restore-saves' { Invoke-ToolScript 'restore-saves' 'restore-saves.ps1' $rest }
        'sync-reference' { Invoke-ToolScript 'sync-reference' 'sync-reference.ps1' $rest }
        'probe-env' { Invoke-ToolScript 'probe-env' 'setup-probe-env.ps1' $rest }
        'test-probes' { Invoke-TestProbes }
        'test-scripts' { Invoke-TestScripts }
        'ci' { Invoke-Ci }
        default {
            [Console]::Error.WriteLine("unknown task '$($script:Task)'")
            Write-Usage
            exit 2
        }
    }
}
finally {
    Pop-Location
}
exit 0
