#Requires -Version 7
<#
.SYNOPSIS
    Prepares an observe-only NMS diagnosis probe session.

.DESCRIPTION
    Runs the Requirement 10 preconditions in order: Doctor and Local_Config
    Game_Build; NMS.rs, ASI-loader, and winhttp.dll conflicts; Build_Mismatch
    approval; static signature scan and nmspy internal-hook checks; no running
    NMS.exe; valid probe names; and a verified save backup.

    After those gates pass it creates probes/output/<session-id>/ with
    session.json, mods/<probe>.py stubs, and mods/pymhf.toml (mod_dir =
    "{CURR_DIR}", log output directed to the session directory with the log
    console disabled, and the pyMHF GUI disabled). It then prints the
    backup/session details, an optional `./dev companion -Session <session-id>`
    user action, and a USER STEP with the exact pyMHF command. The runner
    never launches NMS or the Companion.

    Every external result is injectable. The scriptblock parameters are
    intended for Pester and receive a context object with the paths they need:
      -DoctorScript       doctor exit/result and optional local/report paths
      -SigscanScript      signature-scanner exit/result or Scan_Report
      -ProcessListScript  running process objects or names
      -BackupScript       backup exit/result and backup directory

.PARAMETER Probes
    Probe names (without .py) from probes/topics. Only these probes are loaded
    into the session.

.PARAMETER AllowBuildMismatch
    Explicitly opts into a session where installed nmspy does not match the
    Game_Build. Per-hook unique-signature and pattern checks still apply.

.PARAMETER DryRun
    Runs every precondition except the save backup and writes no session
    directory or stubs. Prints the plan and the non-dry-run USER STEP.

.PARAMETER ResultJson
    Writes Runner_Event and final Runner_Result lines prefixed with
    ISS-PROBE-RUN-JSON while keeping the human-readable output.

.PARAMETER RepoRoot
    Repository root. Defaults to the parent of this script's folder.

.PARAMETER ProbesRoot
    Probe root. Defaults to <RepoRoot>\probes.

.PARAMETER TopicsRoot
    Topic module folder. Defaults to <ProbesRoot>\topics.

.PARAMETER ProbeOutputRoot
    Session output root. Defaults to <ProbesRoot>\output.

.PARAMETER LocalConfigPath
    Doctor local configuration. Defaults to <RepoRoot>\.iss\local.toml.

.PARAMETER DoctorReportPath
    Doctor report. Defaults to <RepoRoot>\.iss\doctor.json.

.PARAMETER ScanReportPath
    Signature scan report. Defaults to <RepoRoot>\.iss\sigscan.json.

.PARAMETER SignatureCatalogPath
    Signature catalog. Defaults to docs/re-notes/data/signatures.toml.

.PARAMETER OwnershipCatalogPath
    NMS.rs ownership catalog. Defaults to
    docs/re-notes/data/nmsrs-ownership.toml.

.PARAMETER BackupRoot
    Save-backup parent. Defaults to %USERPROFILE%\NMS-Save-Backups.

.PARAMETER BackupScriptPath
    Save-backup entry script. Defaults to <RepoRoot>\tools\backup-saves.ps1.

.PARAMETER PymhfVersion
    pyMHF version to record. Defaults to [python_probe].pymhf in tools.toml.

.PARAMETER Clock
    Injectable UTC clock for tests. Must return a DateTimeOffset.

.PARAMETER SessionId
    Optional explicit <yyyyMMddTHHmmssZ>-<4 hex> id for a test fixture. The
    normal runner allocates a unique id from the clock and random suffix.

.EXAMPLE
    pwsh -NoProfile -File tools/probe-run.ps1 -Probes inventory_layout,reach_watch

.EXAMPLE
    pwsh -NoProfile -File tools/probe-run.ps1 -Probes inventory_layout -AllowBuildMismatch -DryRun

.NOTES
    Exit codes: 0 = ready (USER STEP printed), 1 = precondition or write
    failure. The last output line is always DONE rc=<n>.
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)][string[]]$Probes = @(),
    [switch]$AllowBuildMismatch,
    [switch]$DryRun,
    [switch]$ResultJson,

    [string]$RepoRoot = '',
    [string]$ProbesRoot = '',
    [string]$TopicsRoot = '',
    [string]$ProbeOutputRoot = '',
    [string]$LocalConfigPath = '',
    [string]$DoctorReportPath = '',
    [string]$ScanReportPath = '',
    [string]$SignatureCatalogPath = '',
    [string]$OwnershipCatalogPath = '',
    [string]$BackupRoot = '',
    [string]$BackupScriptPath = '',
    [string]$PymhfVersion = '',
    [scriptblock]$Clock = { [DateTimeOffset]::UtcNow },
    [string]$SessionId = '',

    [Alias('Doctor', 'DoctorAction', 'DoctorInvoker')]
    [scriptblock]$DoctorScript,

    [Alias('Sigscan', 'SignatureScan', 'SigscanAction', 'SignatureScanner')]
    [scriptblock]$SigscanScript,

    [Alias('ProcessList', 'Processes', 'ProcessProvider', 'ProcessListProvider')]
    [scriptblock]$ProcessListScript,

    [Alias('Backup', 'BackupAction', 'BackupInvoker')]
    [scriptblock]$BackupScript
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')).Path

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\ProbeRun.psm1') -Force

$exitCode = 1
try {
    $parameters = @{}
    foreach ($name in $PSBoundParameters.Keys) {
        $parameters[$name] = $PSBoundParameters[$name]
    }
    if (-not $parameters.ContainsKey('RepoRoot')) { $parameters.RepoRoot = $RepoRoot }

    $result = Invoke-ProbeRun @parameters
    if ($null -ne $result -and $null -ne $result.PSObject.Properties['ExitCode']) {
        $exitCode = [int]$result.ExitCode
    }
}
catch {
    [Console]::Error.WriteLine("probe-run: $($_.Exception.Message)")
    $exitCode = 1
}

[Console]::Out.WriteLine("DONE rc=$exitCode")
exit $exitCode
