<#
.SYNOPSIS
    Helpers for installing the ISS reverse-engineering tools (Ghidra, x64dbg).

.DESCRIPTION
    Kept in a module so Pester tests can import the checksum and extraction
    logic without running tools/install-devtools.ps1.

    Exported functions:
      Get-ReToolsRoot        %LOCALAPPDATA%\ISS-DevTools (or $env:ISS_DEVTOOLS_ROOT)
      Get-ReToolPath         install directory for one RE tool
      Get-FileSha256         lowercase SHA-256 of a file
      Test-FileSha256        compare a file's SHA-256 with an expected value
      Confirm-DownloadedFile verify a download, deleting it on mismatch
      Expand-ZipArchive      extract a .zip into a directory

    Checksum contract (Requirement 23.4, 23.7): a downloaded artifact is used
    only after its SHA-256 matches the value published on the official release
    page. A mismatch deletes the download and reports Verified = $false so the
    caller can exit non-zero. No function here writes to the game installation
    or the save folders.
#>

Set-StrictMode -Version Latest

function Get-ReToolsRoot {
    <#
    .SYNOPSIS
        Returns the per-user install root for the RE tools. ISS_DEVTOOLS_ROOT
        overrides it (used by tests); the default is
        %LOCALAPPDATA%\ISS-DevTools.
    #>
    [CmdletBinding()]
    param()
    if (-not [string]::IsNullOrWhiteSpace($env:ISS_DEVTOOLS_ROOT)) {
        return $env:ISS_DEVTOOLS_ROOT
    }
    $localAppData = $env:LOCALAPPDATA
    if ([string]::IsNullOrWhiteSpace($localAppData)) {
        $localAppData = Join-Path -Path $env:USERPROFILE -ChildPath 'AppData\Local'
    }
    return (Join-Path -Path $localAppData -ChildPath 'ISS-DevTools')
}

function Get-ReToolPath {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Tool)
    if ($Tool -notmatch '^[A-Za-z0-9._-]+$') { throw "invalid RE tool name: $Tool" }
    return (Join-Path -Path (Get-ReToolsRoot) -ChildPath $Tool)
}

function Get-FileSha256 {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "file not found: $Path"
    }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Test-FileSha256 {
    <#
    .SYNOPSIS
        $true when the file exists and its SHA-256 equals $ExpectedSha256
        (case-insensitive). A missing file returns $false.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedSha256
    )
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    $expected = $ExpectedSha256.Trim().ToLowerInvariant()
    if ([string]::IsNullOrEmpty($expected)) { return $false }
    return ((Get-FileSha256 -Path $Path) -eq $expected)
}

function Confirm-DownloadedFile {
    <#
    .SYNOPSIS
        Verifies a downloaded file against its published SHA-256. On a
        mismatch the file is deleted (Requirement 23.7) and Verified is
        $false; the caller must not extract or use it.

    .OUTPUTS
        PSCustomObject: Path, Verified, Deleted, Expected, Actual.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedSha256
    )
    $expected = $ExpectedSha256.Trim().ToLowerInvariant()
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [pscustomobject]@{
            Path = $Path; Verified = $false; Deleted = $false; Expected = $expected; Actual = $null
        }
    }

    $actual = Get-FileSha256 -Path $Path
    if (-not [string]::IsNullOrEmpty($expected) -and $actual -eq $expected) {
        return [pscustomobject]@{
            Path = $Path; Verified = $true; Deleted = $false; Expected = $expected; Actual = $actual
        }
    }

    Remove-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    $deleted = -not (Test-Path -LiteralPath $Path)
    return [pscustomobject]@{
        Path = $Path; Verified = $false; Deleted = $deleted; Expected = $expected; Actual = $actual
    }
}

function Test-ZipEntryDestination {
    <#
    .SYNOPSIS
        $true when a zip entry name resolves inside $DestinationRoot. Used to
        reject archive path traversal before any entry is extracted.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$DestinationRoot,
        [Parameter(Mandatory)][AllowEmptyString()][string]$EntryName
    )
    if ([string]::IsNullOrEmpty($EntryName)) { return $true }
    try {
        $root = [IO.Path]::GetFullPath($DestinationRoot)
        $target = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $EntryName))
        $prefix = $root.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
        return $target.Equals($root, [StringComparison]::OrdinalIgnoreCase) -or
            $target.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
    }
    catch {
        return $false
    }
}

function Expand-ZipArchive {
    <#
    .SYNOPSIS
        Extracts a .zip into $Destination (created if needed). Existing files
        are overwritten only when -Overwrite is passed.

    .DESCRIPTION
        Entry paths are validated before any file is written. An entry that
        would resolve outside $Destination is rejected, and extraction into a
        newly created destination is removed if the extraction itself fails.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$ZipPath,
        [Parameter(Mandatory)][string]$Destination,
        [switch]$Overwrite
    )
    if (-not (Test-Path -LiteralPath $ZipPath -PathType Leaf)) { throw "archive not found: $ZipPath" }

    $destinationExists = Test-Path -LiteralPath $Destination -PathType Container
    if ($destinationExists) {
        $hasEntries = @(Get-ChildItem -LiteralPath $Destination -Force -ErrorAction SilentlyContinue).Count -gt 0
        if ($hasEntries -and -not $Overwrite) {
            throw "destination is not empty: $Destination"
        }
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem

    # Open and validate all entry names before creating the destination or
    # extracting anything. This makes unsafe archives fail without leaving a
    # partial extraction behind.
    $archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
    try {
        foreach ($entry in $archive.Entries) {
            if (-not (Test-ZipEntryDestination -DestinationRoot $Destination -EntryName $entry.FullName)) {
                throw "archive entry '$($entry.FullName)' would extract outside destination '$Destination'"
            }
        }
    }
    finally {
        $archive.Dispose()
    }

    $createdDestination = $false
    if (-not $destinationExists) {
        [void](New-Item -ItemType Directory -Path $Destination -Force)
        $createdDestination = $true
    }
    try {
        [System.IO.Compression.ZipFile]::ExtractToDirectory($ZipPath, $Destination, [bool]$Overwrite)
    }
    catch {
        if ($createdDestination) {
            Remove-Item -LiteralPath $Destination -Recurse -Force -ErrorAction SilentlyContinue
        }
        elseif ($destinationExists) {
            # The destination was empty before extraction; remove only the
            # partial output so a failed extraction leaves no files behind.
            Get-ChildItem -LiteralPath $Destination -Force -ErrorAction SilentlyContinue |
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        }
        throw
    }
    return (Resolve-Path -LiteralPath $Destination).Path
}

Export-ModuleMember -Function Get-ReToolsRoot, Get-ReToolPath, Get-FileSha256,
    Test-FileSha256, Confirm-DownloadedFile, Expand-ZipArchive
