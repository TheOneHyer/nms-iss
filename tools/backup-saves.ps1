#Requires -Version 7
<#
.SYNOPSIS
    Backs up the No Man's Sky save folder with SHA-256 verification.

.DESCRIPTION
    Copies the saves tree to a timestamped NMS-yyyyMMdd-HHmmss directory under
    -BackupRoot, adding -2, -3, ... when a same-second destination already
    exists. Existing backups are never overwritten. Every source file and its
    copy are hashed with SHA-256, then backup-manifest.json is written using
    the design schema.

    The backup root is refused when it is inside the repository, the game
    folder recorded in .iss/local.toml, or the saves folder. All paths are
    handled literally and resolved independently of the current directory.

.PARAMETER SavesRoot
    Save folder to copy. Default: $env:APPDATA\HelloGames\NMS.

.PARAMETER BackupRoot
    Parent directory for backups. Default: $env:USERPROFILE\NMS-Save-Backups.

.PARAMETER DryRun
    Validates paths and reports the copy plan. Creates no directory, copies
    nothing, and writes no log or manifest.

.PARAMETER LogPath
    Progress log file (appended). Default: $env:TEMP\iss-backup-saves.log.
    Ignored with -DryRun.

.EXAMPLE
    pwsh -NoProfile -File tools/backup-saves.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/backup-saves.ps1 -SavesRoot 'D:\Saves' -BackupRoot 'E:\Backups' -DryRun

.NOTES
    Exit codes: 0 = backup copied and every hash matched (or -DryRun plan);
    1 = missing saves, refused destination, copy/read failure, or hash mismatch.
    The last output line is always DONE rc=<n>.
#>
[CmdletBinding()]
param(
    [string]$SavesRoot = $(if ($env:APPDATA) { Join-Path -Path $env:APPDATA -ChildPath 'HelloGames\NMS' } else { Join-Path -Path $HOME -ChildPath 'AppData\Roaming\HelloGames\NMS' }),
    [string]$BackupRoot = $(if ($env:USERPROFILE) { Join-Path -Path $env:USERPROFILE -ChildPath 'NMS-Save-Backups' } else { Join-Path -Path $HOME -ChildPath 'NMS-Save-Backups' }),
    [switch]$DryRun,
    [string]$LogPath = (Join-Path -Path ([IO.Path]::GetTempPath()) -ChildPath 'iss-backup-saves.log')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')).Path
$LocalConfigPath = Join-Path -Path $RepoRoot -ChildPath '.iss\local.toml'

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\SaveBackup.psm1') -Force

function Write-Info([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
    if ($DryRun -or [string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # Logging is best-effort; a log failure must not undo a verified backup.
        $null = $_
    }
}

function Exit-Script([int]$Code) {
    Write-Info "DONE rc=$Code"
    exit $Code
}

try {
    $result = Invoke-SaveBackup `
        -SavesRoot $SavesRoot `
        -BackupRoot $BackupRoot `
        -RepoRoot $RepoRoot `
        -LocalConfigPath $LocalConfigPath `
        -LogPath $(if ($DryRun) { '' } else { $LogPath }) `
        -DryRun:$DryRun
}
catch {
    $reason = $_.Exception.Message
    [Console]::Error.WriteLine("backup-saves: $reason")
    Write-Info "Backup FAILED: $reason"
    Exit-Script 1
}

if ($result.ExitCode -ne 0) {
    [Console]::Error.WriteLine("backup-saves: $($result.FailureReason)")
    Write-Info "Backup FAILED: $($result.FailureReason)"
    Exit-Script $result.ExitCode
}

if ($result.DryRun) {
    Write-Info ("DRY RUN: would create '{0}' with {1} file(s); no changes made." -f $result.BackupDirectory, $result.FileCount)
}
else {
    Write-Info ("Backup complete: '{0}' ({1} file(s)); all SHA-256 hashes matched." -f $result.BackupDirectory, $result.FileCount)
}
Exit-Script 0