#Requires -Version 7
<#
.SYNOPSIS
    Save-backup path guards, naming, copy, verification, and manifest logic.

.DESCRIPTION
    Reusable core for tools/backup-saves.ps1. All paths are resolved from
    explicit roots, never from the caller's current directory. The save folder
    is only read; the backup destination must be outside the repository, the
    game folder recorded in .iss/local.toml, and the saves folder.

    Exported functions:
      Invoke-SaveBackup          copy, hash-verify, and write the manifest
      Get-NextBackupName         timestamp-base collision suffixes (-2, -3, ...)
      Test-BackupPathWithin      segment-boundary path containment test
      Resolve-BackupPath         absolute, normalized full path
      Get-LocalGameDirectory     read game_dir from .iss/local.toml
#>

Set-StrictMode -Version Latest

function Resolve-BackupPath {
    <#
    .SYNOPSIS
        Resolves a path to an absolute full path with trailing separators removed.
    .DESCRIPTION
        Relative paths are anchored at BasePath so behavior does not depend on
        the caller's current directory. Surrounding quotes are tolerated.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Path,
        [Parameter(Mandatory)][string]$BasePath,
        [string]$Name = 'path'
    )

    if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Name is empty" }
    $p = $Path.Trim()
    if ($p.Length -ge 2) {
        $first = $p[0]
        $last = $p[$p.Length - 1]
        if (($first -eq '"' -and $last -eq '"') -or ($first -eq "'" -and $last -eq "'")) {
            $p = $p.Substring(1, $p.Length - 2)
        }
    }
    if ([string]::IsNullOrWhiteSpace($p)) { throw "$Name is empty" }

    if (-not [IO.Path]::IsPathRooted($p)) {
        $p = Join-Path -Path $BasePath -ChildPath $p
    }
    $full = [IO.Path]::GetFullPath($p).Replace('/', '\')
    $trimmed = $full.TrimEnd('\', '/')
    if ($trimmed -match '^[A-Za-z]:$') { return $trimmed + '\' }
    if ($trimmed.Length -eq 0) { return $full }
    return $trimmed
}

function Test-BackupPathWithin {
    <#
    .SYNOPSIS
        Returns true when Child is Parent or is below Parent.
    .DESCRIPTION
        Comparison is case-insensitive and respects path-segment boundaries, so
        'C:\Games\HelloGamesX' is not inside 'C:\Games\HelloGames'.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Child,
        [Parameter(Mandatory)][string]$Parent,
        [Parameter(Mandatory)][string]$BasePath
    )

    $childFull = Resolve-BackupPath -Path $Child -BasePath $BasePath -Name 'child path'
    $parentFull = Resolve-BackupPath -Path $Parent -BasePath $BasePath -Name 'parent path'
    if ($childFull.Equals($parentFull, [StringComparison]::OrdinalIgnoreCase)) { return $true }

    $prefix = $parentFull
    if (-not $prefix.EndsWith('\')) { $prefix += '\' }
    return $childFull.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
}

function ConvertFrom-LocalTomlString([string]$Inner) {
    $sb = [System.Text.StringBuilder]::new()
    $i = 0
    while ($i -lt $Inner.Length) {
        $c = $Inner[$i]
        if ($c -ne '\') {
            [void]$sb.Append($c)
            $i++
            continue
        }
        if ($i + 1 -ge $Inner.Length) { throw 'unterminated escape in local.toml string' }
        $n = $Inner[$i + 1]
        switch ($n) {
            '\' { [void]$sb.Append('\'); $i += 2; continue }
            '"' { [void]$sb.Append('"'); $i += 2; continue }
            'b' { [void]$sb.Append([char]8); $i += 2; continue }
            't' { [void]$sb.Append("`t"); $i += 2; continue }
            'n' { [void]$sb.Append("`n"); $i += 2; continue }
            'f' { [void]$sb.Append([char]12); $i += 2; continue }
            'r' { [void]$sb.Append("`r"); $i += 2; continue }
            'u' {
                if ($i + 6 -gt $Inner.Length) { throw 'short \u escape in local.toml string' }
                $hex = $Inner.Substring($i + 2, 4)
                [void]$sb.Append([char][Convert]::ToUInt16($hex, 16))
                $i += 6
                continue
            }
            'U' {
                if ($i + 10 -gt $Inner.Length) { throw 'short \U escape in local.toml string' }
                $hex = $Inner.Substring($i + 2, 8)
                [void]$sb.Append([char]::ConvertFromUtf32([Convert]::ToInt32($hex, 16)))
                $i += 10
                continue
            }
            default { throw "unsupported TOML escape '\$n' in local.toml string" }
        }
    }
    return $sb.ToString()
}

function Get-LocalGameDirectory {
    <#
    .SYNOPSIS
        Reads game_dir from local.toml, or returns $null when the file is absent.
    .DESCRIPTION
        Fails closed when the file exists but has no readable game_dir: the
        backup guard cannot prove that a destination is outside the game folder.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "local config '$Path' is not a file; cannot determine the game folder"
    }
    $text = [IO.File]::ReadAllText($Path)
    $m = [regex]::Match($text, '^\s*game_dir\s*=\s*"((?:\\.|[^"\\])*)"\s*(?:#.*)?$', [Text.RegularExpressions.RegexOptions]::Multiline)
    if (-not $m.Success) {
        throw "local config '$Path' has no readable game_dir; refusing backup"
    }
    $value = ConvertFrom-LocalTomlString $m.Groups[1].Value
    if ([string]::IsNullOrWhiteSpace($value)) {
        throw "local config '$Path' has an empty game_dir; refusing backup"
    }
    return $value
}

function Get-NextBackupName {
    <#
    .SYNOPSIS
        Returns Base, or the first free Base-2, Base-3, ... in ExistingNames.
    .DESCRIPTION
        Mirrors iss_logic::backup_name::next_backup_name. Name comparison is
        case-insensitive because Windows directory names are.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Base,
        [string[]]$ExistingNames = @()
    )

    $taken = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($name in $ExistingNames) {
        if ($null -ne $name) { [void]$taken.Add([string]$name) }
    }
    if (-not $taken.Contains($Base)) { return $Base }
    for ($n = 2; ; $n++) {
        $candidate = "$Base-$n"
        if (-not $taken.Contains($candidate)) { return $candidate }
    }
}

function Get-RelativeSavePath([string]$Root, [string]$FullName) {
    $prefix = $Root
    if (-not $prefix.EndsWith('\')) { $prefix += '\' }
    if (-not $FullName.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "source file '$FullName' is outside saves root '$Root'"
    }
    return $FullName.Substring($prefix.Length)
}

function Write-BackupProgress([string]$Message, [string]$LogPath) {
    [Console]::Out.WriteLine($Message)
    if ([string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # A log-write failure must not interrupt a backup that is otherwise safe.
        $null = $_
    }
}

function Write-NewUtf8File([string]$Path, [string]$Content) {
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Content)
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $stream.Write($bytes, 0, $bytes.Length)
    }
    finally {
        $stream.Dispose()
    }
}

function Invoke-SaveBackup {
    <#
    .SYNOPSIS
        Copies and SHA-256 verifies a save folder, then writes its manifest.
    .OUTPUTS
        A result object with ExitCode, BackupDirectory, ManifestPath,
        FileCount, AllHashesMatched, FailureReason, and DryRun.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$SavesRoot,
        [Parameter(Mandatory)][string]$BackupRoot,
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$LocalConfigPath,
        [string]$LogPath = '',
        [switch]$DryRun
    )

    $repo = Resolve-BackupPath -Path $RepoRoot -BasePath $RepoRoot -Name 'repository root'
    $saves = Resolve-BackupPath -Path $SavesRoot -BasePath $repo -Name 'saves root'
    $backup = Resolve-BackupPath -Path $BackupRoot -BasePath $repo -Name 'backup root'
    $localConfig = Resolve-BackupPath -Path $LocalConfigPath -BasePath $repo -Name 'local config path'

    # Path guards run before the saves existence check so an unsafe destination
    # is always reported as such, even when the source is missing.
    $game = Get-LocalGameDirectory -Path $localConfig
    if ($null -ne $game) {
        $game = Resolve-BackupPath -Path $game -BasePath $repo -Name 'game folder'
        if (Test-BackupPathWithin -Child $backup -Parent $game -BasePath $repo) {
            throw "refusing backup root '$backup': it is inside the game folder '$game'"
        }
    }
    if (Test-BackupPathWithin -Child $backup -Parent $repo -BasePath $repo) {
        throw "refusing backup root '$backup': it is inside the repository '$repo'"
    }
    if (Test-BackupPathWithin -Child $backup -Parent $saves -BasePath $repo) {
        throw "refusing backup root '$backup': it is inside the saves folder '$saves'"
    }
    # Even with an overridden source, never write into the well-known real save
    # folder. A test or caller must not be able to weaken that protection.
    $defaultSaves = $null
    if ($env:APPDATA) {
        $defaultSaves = Join-Path -Path $env:APPDATA -ChildPath 'HelloGames\NMS'
    }
    elseif ($HOME) {
        $defaultSaves = Join-Path -Path $HOME -ChildPath 'AppData\Roaming\HelloGames\NMS'
    }
    if ($null -ne $defaultSaves) {
        $defaultSaves = Resolve-BackupPath -Path $defaultSaves -BasePath $repo -Name 'default saves folder'
        if (-not $defaultSaves.Equals($saves, [StringComparison]::OrdinalIgnoreCase) -and
            (Test-BackupPathWithin -Child $backup -Parent $defaultSaves -BasePath $repo)) {
            throw "refusing backup root '$backup': it is inside the default saves folder '$defaultSaves'"
        }
    }

    if (-not (Test-Path -LiteralPath $saves -PathType Container)) {
        throw "saves folder not found: '$saves'"
    }
    if ((Test-Path -LiteralPath $backup) -and -not (Test-Path -LiteralPath $backup -PathType Container)) {
        throw "backup root is not a directory: '$backup'"
    }

    $sourceItems = @(Get-ChildItem -LiteralPath $saves -Recurse -Force)
    $sourceDirs = @($sourceItems | Where-Object { $_.PSIsContainer } | Sort-Object -Property FullName)
    $sourceFiles = @($sourceItems | Where-Object { -not $_.PSIsContainer } | Sort-Object -Property FullName)
    [long]$totalBytes = 0
    foreach ($file in $sourceFiles) { $totalBytes += [long]$file.Length }

    $existingNames = @()
    if (Test-Path -LiteralPath $backup -PathType Container) {
        $existingNames = @(Get-ChildItem -LiteralPath $backup -Force -Name)
    }
    $baseName = 'NMS-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
    $backupName = Get-NextBackupName -Base $baseName -ExistingNames $existingNames
    $destination = Join-Path -Path $backup -ChildPath $backupName

    Write-BackupProgress "Saves source: '$saves'" $LogPath
    Write-BackupProgress "Backup destination: '$destination'" $LogPath
    Write-BackupProgress ("Copy plan: {0} file(s), {1} folder(s), {2} byte(s)" -f $sourceFiles.Count, $sourceDirs.Count, $totalBytes) $LogPath

    if ($DryRun) {
        return [pscustomobject]@{
            ExitCode        = 0
            Success         = $true
            BackupDirectory = $destination
            ManifestPath    = $null
            FileCount       = $sourceFiles.Count
            AllHashesMatched = $null
            FailureReason   = $null
            DryRun          = $true
        }
    }

    # The destination is new by construction. Keep the existence check before
    # creating it; File.Copy with overwrite:$false and CreateNew for the
    # manifest protect against a concurrent creator of the same path.
    [void][IO.Directory]::CreateDirectory($backup)
    if (Test-Path -LiteralPath $destination) {
        throw "backup destination already exists: '$destination'"
    }
    [void][IO.Directory]::CreateDirectory($destination)

    foreach ($dir in $sourceDirs) {
        $relative = Get-RelativeSavePath -Root $saves -FullName $dir.FullName
        [void][IO.Directory]::CreateDirectory((Join-Path -Path $destination -ChildPath $relative))
    }

    $index = 0
    foreach ($file in $sourceFiles) {
        $index++
        $relative = Get-RelativeSavePath -Root $saves -FullName $file.FullName
        $target = Join-Path -Path $destination -ChildPath $relative
        $parent = Split-Path -Parent $target
        [void][IO.Directory]::CreateDirectory($parent)
        # overwrite:$false makes a destination race fail instead of replacing a file.
        [IO.File]::Copy($file.FullName, $target, $false)
        if ($index -eq 1 -or $index -eq $sourceFiles.Count -or ($index % 25) -eq 0) {
            Write-BackupProgress ("Copied {0}/{1}: {2}" -f $index, $sourceFiles.Count, $relative) $LogPath
        }
    }
    if ($sourceFiles.Count -eq 0) {
        Write-BackupProgress 'Copied 0 files (source tree has no files).' $LogPath
    }

    $records = [Collections.Generic.List[object]]::new()
    $mismatches = [Collections.Generic.List[string]]::new()
    $allMatched = $true
    $index = 0
    foreach ($file in $sourceFiles) {
        $index++
        $relative = Get-RelativeSavePath -Root $saves -FullName $file.FullName
        $target = Join-Path -Path $destination -ChildPath $relative
        $sourceHash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
        $targetHash = $null
        [long]$copySize = -1
        $readError = $null
        try {
            $targetInfo = [IO.FileInfo]::new($target)
            if (-not $targetInfo.Exists) { throw "copy is missing: '$target'" }
            $copySize = [long]$targetInfo.Length
            $targetHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
        }
        catch {
            $readError = $_.Exception.Message
        }

        $verified = ($null -ne $targetHash -and $sourceHash -eq $targetHash -and [long]$file.Length -eq $copySize)
        if (-not $verified) {
            $allMatched = $false
            if ($null -ne $readError) {
                $mismatches.Add("${relative}: $readError")
            }
            else {
                $mismatches.Add("${relative}: source SHA-256 $sourceHash, copy SHA-256 $targetHash")
            }
        }
        $records.Add([ordered]@{
                relative_path = [string]$relative
                size          = [long]$file.Length
                sha256        = [string]$sourceHash
                verified      = [bool]$verified
            })
        if ($index -eq 1 -or $index -eq $sourceFiles.Count -or ($index % 25) -eq 0) {
            Write-BackupProgress ("Verified {0}/{1}: {2}" -f $index, $sourceFiles.Count, $relative) $LogPath
        }
    }

    $createdAt = [DateTimeOffset]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [Globalization.CultureInfo]::InvariantCulture)
    $manifest = [ordered]@{
        schema            = 1
        created_at        = $createdAt
        source_root       = $saves
        backup_dir        = $destination
        algorithm         = 'SHA256'
        all_hashes_matched = [bool]$allMatched
        files             = $records.ToArray()
    }
    $manifestPath = Join-Path -Path $destination -ChildPath 'backup-manifest.json'
    $json = ($manifest | ConvertTo-Json -Depth 5) + [Environment]::NewLine
    Write-NewUtf8File -Path $manifestPath -Content $json

    if ($allMatched) {
        Write-BackupProgress ("SHA-256 verification: all {0} file(s) matched." -f $sourceFiles.Count) $LogPath
    }
    else {
        Write-BackupProgress ("SHA-256 verification: {0} file(s) failed." -f $mismatches.Count) $LogPath
        foreach ($mismatch in $mismatches) {
            Write-BackupProgress "  MISMATCH $mismatch" $LogPath
        }
    }
    Write-BackupProgress "Manifest: '$manifestPath'" $LogPath

    $failure = $null
    $exitCode = 0
    if (-not $allMatched) {
        $failure = 'hash verification failed: ' + ($mismatches -join '; ')
        $exitCode = 1
    }
    return [pscustomobject]@{
        ExitCode         = $exitCode
        Success          = ($exitCode -eq 0)
        BackupDirectory  = $destination
        ManifestPath     = $manifestPath
        FileCount        = $sourceFiles.Count
        AllHashesMatched = [bool]$allMatched
        FailureReason    = $failure
        DryRun           = $false
    }
}

Export-ModuleMember -Function Invoke-SaveBackup, Get-NextBackupName,
    Test-BackupPathWithin, Resolve-BackupPath, Get-LocalGameDirectory
