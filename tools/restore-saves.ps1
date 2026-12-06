#Requires -Version 7
<#
.SYNOPSIS
    Restores a No Man's Sky save backup after confirmation and a fresh backup.

.DESCRIPTION
    Requires either -ConfirmPhrase RESTORE or -Confirm together with the exact
    text RESTORE typed on standard input. Any other confirmation input makes no
    changes and exits successfully without restoring.

    Before any restore write, the selected backup's backup-manifest.json is
    validated and every listed file is checked against its recorded SHA-256
    hash. The current saves folder is then backed up by calling
    tools/backup-saves.ps1. Restore stops immediately if that pre-backup fails.
    Only files listed in the selected backup are copied; files already in the
    saves folder are not deleted.

    Paths are handled literally. The pre-restore backup is written under
    -BackupRoot when supplied, or under the parent of -BackupDir otherwise.

.PARAMETER BackupDir
    Existing backup directory containing backup-manifest.json. Required.

.PARAMETER SavesRoot
    Save folder to restore into. Default: $env:APPDATA\HelloGames\NMS.

.PARAMETER Confirm
    Requires the exact text RESTORE on standard input before any write.

.PARAMETER ConfirmPhrase
    Non-interactive confirmation. The only accepted value is the exact,
    case-sensitive text RESTORE.

.PARAMETER BackupRoot
    Parent directory for the pre-restore backup. Default: the parent directory
    of -BackupDir.

.PARAMETER DryRun
    Verifies the backup and reports the restore plan. Calls the pre-backup
    script with -DryRun and changes neither the saves nor the backup folders.

.PARAMETER LogPath
    Progress log file (appended). Default: $env:TEMP\iss-restore-saves.log.
    Ignored with -DryRun.

.EXAMPLE
    pwsh -NoProfile -File tools/restore-saves.ps1 -BackupDir 'D:\Backups\NMS-20261206-120000' -ConfirmPhrase RESTORE

.EXAMPLE
    'RESTORE' | pwsh -NoProfile -File tools/restore-saves.ps1 -BackupDir 'D:\Backups\NMS-20261206-120000' -Confirm

.NOTES
    Exit codes: 0 = restore completed, cancelled without changes, or -DryRun
    plan; 1 = missing/invalid input, failed pre-backup, or restore/verification
    failure. The last output line is always DONE rc=<n>.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BackupDir,
    [string]$SavesRoot = $(if ($env:APPDATA) { Join-Path -Path $env:APPDATA -ChildPath 'HelloGames\NMS' } else { Join-Path -Path $HOME -ChildPath 'AppData\Roaming\HelloGames\NMS' }),
    [switch]$Confirm,
    [string]$ConfirmPhrase = '',
    [string]$BackupRoot = '',
    [switch]$DryRun,
    [string]$LogPath = (Join-Path -Path ([IO.Path]::GetTempPath()) -ChildPath 'iss-restore-saves.log')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')).Path

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\SaveRestore.psm1') -Force

function Write-Info([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
    if ($DryRun -or [string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # Logging is best-effort; a log failure must not undo a safe restore.
        $null = $_
    }
}

function Exit-Script([int]$Code) {
    Write-Info "DONE rc=$Code"
    exit $Code
}

try {
    $result = Invoke-SaveRestore `
        -BackupDirectory $BackupDir `
        -SavesDirectory $SavesRoot `
        -RepoRoot $RepoRoot `
        -Confirm:$Confirm `
        -ConfirmPhrase $ConfirmPhrase `
        -BackupRoot $BackupRoot `
        -LogPath $(if ($DryRun) { '' } else { $LogPath }) `
        -DryRun:$DryRun
}
catch {
    $reason = $_.Exception.Message
    [Console]::Error.WriteLine("restore-saves: $reason")
    Write-Info "Restore FAILED: $reason"
    Exit-Script 1
}

if ($result.Cancelled) {
    Exit-Script 0
}
if ($result.DryRun) {
    Write-Info ("DRY RUN: restore plan verified for {0} file(s); no saves changed." -f $result.FileCount)
    Exit-Script 0
}

Write-Info ("Restore complete: {0} file(s) restored from '{1}' into '{2}'." -f $result.FileCount, $result.BackupDirectory, $result.SavesDirectory)
Exit-Script 0