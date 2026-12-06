#Requires -Version 7
<#
.SYNOPSIS
    Verified, confirmation-gated restore logic for No Man's Sky saves.

.DESCRIPTION
    Reusable core for tools/restore-saves.ps1. The selected backup manifest is
    validated and every listed backup file is SHA-256 checked before any
    restore write. The current saves are then backed up through
    tools/backup-saves.ps1; restore stops if that pre-backup fails.

    Restore never deletes files from the saves folder. It creates required
    directories and replaces only files listed in the selected backup.

    Exported functions:
      Invoke-SaveRestore             confirmation, pre-backup, and restore
      Read-VerifiedBackupManifest    validate and hash-check a backup manifest
#>

Set-StrictMode -Version Latest

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'SaveBackup.psm1') -Force

function Write-RestoreProgress([string]$Message, [string]$LogPath) {
    [Console]::Out.WriteLine($Message)
    if ([string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # Logging is best-effort; it must not make an otherwise safe restore fail.
        $null = $_
    }
}

function Get-ManifestPropertyValue($Manifest, [string]$Name) {
    $property = $Manifest.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}

function Read-VerifiedBackupManifest {
    <#
    .SYNOPSIS
        Reads a backup manifest and verifies every listed file before restore.
    .OUTPUTS
        An object with ManifestPath, FileCount, and Entries. Each entry has
        RelativePath, SourcePath, TargetPath, Size, and Sha256.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BackupDirectory,
        [Parameter(Mandatory)][string]$SavesDirectory,
        [Parameter(Mandatory)][string]$RepoRoot
    )

    $manifestPath = Join-Path -Path $BackupDirectory -ChildPath 'backup-manifest.json'
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "backup manifest not found: '$manifestPath'"
    }

    try {
        $manifest = Get-Content -LiteralPath $manifestPath -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
    }
    catch {
        throw "backup manifest is not readable JSON: '$manifestPath': $($_.Exception.Message)"
    }
    if ($null -eq $manifest) { throw "backup manifest is empty: '$manifestPath'" }

    $schema = Get-ManifestPropertyValue $manifest 'schema'
    if ($null -eq $schema -or [int]$schema -ne 1) {
        throw "backup manifest has unsupported schema '$schema': '$manifestPath'"
    }
    $algorithm = Get-ManifestPropertyValue $manifest 'algorithm'
    if ([string]$algorithm -cne 'SHA256') {
        throw "backup manifest algorithm is not SHA256: '$manifestPath'"
    }
    $allMatched = Get-ManifestPropertyValue $manifest 'all_hashes_matched'
    if ($allMatched -isnot [bool] -or -not [bool]$allMatched) {
        throw "backup manifest does not record a fully verified backup: '$manifestPath'"
    }
    if ($null -eq $Manifest.PSObject.Properties['files']) {
        throw "backup manifest has no files list: '$manifestPath'"
    }

    $entries = [Collections.Generic.List[object]]::new()
    $seenSources = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $index = 0
    foreach ($entry in @($manifest.files)) {
        $index++
        if ($null -eq $entry) { throw "backup manifest file entry $index is empty" }

        $relativeValue = Get-ManifestPropertyValue $entry 'relative_path'
        if ($relativeValue -isnot [string] -or [string]::IsNullOrWhiteSpace($relativeValue)) {
            throw "backup manifest file entry $index has no valid relative_path"
        }
        $relative = [string]$relativeValue
        if ($relative.IndexOf([char]0) -ge 0) {
            throw "backup manifest file entry $index contains a null character"
        }
        if ([IO.Path]::IsPathRooted($relative)) {
            throw "backup manifest file entry $index is not relative: '$relative'"
        }

        $shaValue = Get-ManifestPropertyValue $entry 'sha256'
        if ($shaValue -isnot [string] -or [string]$shaValue -notmatch '^[0-9A-Fa-f]{64}$') {
            throw "backup manifest file entry '$relative' has an invalid SHA-256 hash"
        }
        $verified = Get-ManifestPropertyValue $entry 'verified'
        if ($verified -isnot [bool] -or -not [bool]$verified) {
            throw "backup manifest file entry '$relative' was not verified when the backup was made"
        }

        $sizeValue = Get-ManifestPropertyValue $entry 'size'
        [long]$expectedSize = -1
        if ($null -eq $sizeValue -or -not [long]::TryParse([string]$sizeValue, [ref]$expectedSize) -or $expectedSize -lt 0) {
            throw "backup manifest file entry '$relative' has an invalid size"
        }

        $sourcePath = Resolve-BackupPath -Path $relative -BasePath $BackupDirectory -Name "backup file '$relative'"
        if (-not (Test-BackupPathWithin -Child $sourcePath -Parent $BackupDirectory -BasePath $RepoRoot)) {
            throw "backup manifest file entry escapes the backup folder: '$relative'"
        }
        if (-not $seenSources.Add($sourcePath)) {
            throw "backup manifest lists the same file more than once: '$relative'"
        }
        if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
            throw "backup file is missing: '$sourcePath'"
        }

        $targetPath = Resolve-BackupPath -Path $relative -BasePath $SavesDirectory -Name "restore target '$relative'"
        if (-not (Test-BackupPathWithin -Child $targetPath -Parent $SavesDirectory -BasePath $RepoRoot)) {
            throw "backup manifest file entry escapes the saves folder: '$relative'"
        }

        $actualSize = ([IO.FileInfo]::new($sourcePath)).Length
        if ([long]$actualSize -ne $expectedSize) {
            throw "backup file size mismatch for '$relative': manifest $expectedSize, actual $actualSize"
        }
        $actualHash = (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash
        if (-not [string]::Equals([string]$actualHash, [string]$shaValue, [StringComparison]::OrdinalIgnoreCase)) {
            throw "backup SHA-256 mismatch for '$relative': manifest $shaValue, actual $actualHash"
        }

        $entries.Add([pscustomobject]@{
                RelativePath = $relative
                SourcePath   = $sourcePath
                TargetPath   = $targetPath
                Size         = $expectedSize
                Sha256       = ([string]$shaValue).ToUpperInvariant()
            })
    }

    return [pscustomobject]@{
        ManifestPath = $manifestPath
        FileCount    = $entries.Count
        Entries      = $entries.ToArray()
    }
}

function Invoke-SaveRestore {
    <#
    .SYNOPSIS
        Restores a verified backup after confirmation and a fresh pre-backup.
    .OUTPUTS
        A result object with ExitCode, Success, Cancelled, DryRun, FileCount,
        BackupDirectory, SavesDirectory, PreBackupRoot, and FailureReason.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BackupDirectory,
        [Parameter(Mandatory)][string]$SavesDirectory,
        [Parameter(Mandatory)][string]$RepoRoot,
        [switch]$Confirm,
        [string]$ConfirmPhrase = '',
        [string]$BackupRoot = '',
        [string]$LogPath = '',
        [switch]$DryRun
    )

    $repo = Resolve-BackupPath -Path $RepoRoot -BasePath $RepoRoot -Name 'repository root'
    $backup = Resolve-BackupPath -Path $BackupDirectory -BasePath $repo -Name 'backup directory'
    $saves = Resolve-BackupPath -Path $SavesDirectory -BasePath $repo -Name 'saves root'

    $confirmed = $false
    $confirmationDetail = 'confirmation is required; no changes made.'
    if ([string]$ConfirmPhrase -ceq 'RESTORE') {
        $confirmed = $true
    }
    elseif ($Confirm) {
        Write-RestoreProgress "Type RESTORE to confirm restoring '$backup' over '$saves'." $LogPath
        $typed = [Console]::In.ReadLine()
        if ($null -ne $typed -and $typed -ceq 'RESTORE') {
            $confirmed = $true
        }
        else {
            $confirmationDetail = 'the typed confirmation did not match RESTORE; no changes made.'
        }
    }
    elseif (-not [string]::IsNullOrEmpty($ConfirmPhrase)) {
        $confirmationDetail = 'the supplied confirmation phrase did not match RESTORE; no changes made.'
    }

    if (-not $confirmed) {
        Write-RestoreProgress "Restore cancelled: $confirmationDetail" $LogPath
        return [pscustomobject]@{
            ExitCode         = 0
            Success          = $true
            Cancelled        = $true
            DryRun           = [bool]$DryRun
            FileCount        = 0
            BackupDirectory  = $backup
            SavesDirectory   = $saves
            PreBackupRoot    = $null
            FailureReason    = $null
        }
    }

    if (-not (Test-Path -LiteralPath $backup -PathType Container)) {
        throw "backup folder not found: '$backup'"
    }
    if (-not (Test-Path -LiteralPath $saves -PathType Container)) {
        throw "saves folder not found: '$saves'"
    }

    Write-RestoreProgress "Backup source: '$backup'" $LogPath
    Write-RestoreProgress "Restore target: '$saves'" $LogPath
    Write-RestoreProgress 'Verifying backup manifest and SHA-256 hashes before any write...' $LogPath
    $verified = Read-VerifiedBackupManifest -BackupDirectory $backup -SavesDirectory $saves -RepoRoot $repo
    Write-RestoreProgress ("Backup verified: {0} file(s) in '{1}'." -f $verified.FileCount, $verified.ManifestPath) $LogPath

    $preBackupRoot = $null
    if ([string]::IsNullOrWhiteSpace($BackupRoot)) {
        $preBackupRoot = Split-Path -Parent $backup
        if ([string]::IsNullOrWhiteSpace($preBackupRoot)) {
            throw "cannot determine a pre-restore backup folder for '$backup'; pass -BackupRoot"
        }
    }
    else {
        $preBackupRoot = Resolve-BackupPath -Path $BackupRoot -BasePath $repo -Name 'pre-restore backup root'
    }

    $backupScript = Join-Path -Path $repo -ChildPath 'tools\backup-saves.ps1'
    if (-not (Test-Path -LiteralPath $backupScript -PathType Leaf)) {
        throw "backup script not found: '$backupScript'"
    }
    $pwsh = (Get-Process -Id $PID).Path
    if ([string]::IsNullOrWhiteSpace($pwsh) -or -not (Test-Path -LiteralPath $pwsh -PathType Leaf)) {
        throw 'cannot locate the 64-bit PowerShell 7 executable for the pre-restore backup'
    }

    Write-RestoreProgress "Pre-restore backup destination root: '$preBackupRoot'" $LogPath
    $backupArgs = @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', $backupScript,
        '-SavesRoot', $saves,
        '-BackupRoot', $preBackupRoot
    )
    if ($DryRun) { $backupArgs += '-DryRun' }

    # Native stdout is part of a PowerShell function's pipeline output. Relay it
    # through Console so the returned result remains the single result object.
    & $pwsh @backupArgs | ForEach-Object { Write-RestoreProgress ([string]$_) $LogPath }
    $preBackupExit = $LASTEXITCODE
    if ($preBackupExit -ne 0) {
        throw "pre-restore backup failed with exit code $preBackupExit; restore stopped before writing"
    }
    Write-RestoreProgress 'Pre-restore backup completed successfully.' $LogPath

    if ($DryRun) {
        Write-RestoreProgress ("DRY RUN: would restore {0} file(s) from '{1}' to '{2}'; no saves changed." -f $verified.FileCount, $backup, $saves) $LogPath
        return [pscustomobject]@{
            ExitCode         = 0
            Success          = $true
            Cancelled        = $false
            DryRun           = $true
            FileCount        = $verified.FileCount
            BackupDirectory  = $backup
            SavesDirectory   = $saves
            PreBackupRoot    = $preBackupRoot
            FailureReason    = $null
        }
    }

    $index = 0
    foreach ($entry in @($verified.Entries)) {
        $index++
        try {
            $parent = Split-Path -Parent $entry.TargetPath
            [void][IO.Directory]::CreateDirectory($parent)
            [IO.File]::Copy($entry.SourcePath, $entry.TargetPath, $true)
        }
        catch {
            throw "failed to restore '$($entry.RelativePath)' to '$($entry.TargetPath)': $($_.Exception.Message)"
        }
        if ($index -eq 1 -or $index -eq $verified.FileCount -or ($index % 25) -eq 0) {
            Write-RestoreProgress ("Restored {0}/{1}: {2}" -f $index, $verified.FileCount, $entry.RelativePath) $LogPath
        }
    }

    $index = 0
    foreach ($entry in @($verified.Entries)) {
        $index++
        $restoredHash = (Get-FileHash -LiteralPath $entry.TargetPath -Algorithm SHA256).Hash
        if (-not [string]::Equals([string]$restoredHash, [string]$entry.Sha256, [StringComparison]::OrdinalIgnoreCase)) {
            throw "restored file SHA-256 mismatch for '$($entry.RelativePath)': expected $($entry.Sha256), actual $restoredHash"
        }
    }
    Write-RestoreProgress ("Restore verification: all {0} file(s) matched the backup." -f $verified.FileCount) $LogPath

    return [pscustomobject]@{
        ExitCode         = 0
        Success          = $true
        Cancelled        = $false
        DryRun           = $false
        FileCount        = $verified.FileCount
        BackupDirectory  = $backup
        SavesDirectory   = $saves
        PreBackupRoot    = $preBackupRoot
        FailureReason    = $null
    }
}

Export-ModuleMember -Function Invoke-SaveRestore, Read-VerifiedBackupManifest
