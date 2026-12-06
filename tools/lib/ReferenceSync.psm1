<#
.SYNOPSIS
    Helpers for tools/sync-reference.ps1.

.DESCRIPTION
    Reads the reference manifest (a small TOML subset: top-level schema and
    [repo.<id>] tables), updates pinned_commit in place without disturbing
    comments, resolves clone paths, and runs Git and ripgrep through argument
    arrays with a timeout. All functions are read-only except
    Set-ReferenceManifestPin, which writes only the manifest.

    Exported functions:
      Read-ReferenceManifest       parse and validate reference/manifest.toml
      Resolve-ReferenceClonePath   resolve a manifest path against the repo root
      Assert-ReferenceClonePath    reject the repo root or its ancestors as clones
      Set-ReferenceManifestPin     set one repo's pinned_commit in the manifest
      Find-Ripgrep                 locate rg.exe (PATH, then Kiro's bundled copy)
      Invoke-ReferenceProcess      run a native process with an argument array
      Invoke-ReferenceGit          run Git with prompts disabled
      Test-ReferenceSearchProbe    verify a search_probe through workspace search
#>

Set-StrictMode -Version Latest

$script:RepoHeaderPattern = '^\s*\[repo\.(?<id>[A-Za-z0-9_\-]+)\]\s*(?:#.*)?$'
$script:AnyHeaderPattern = '^\s*\[(?<name>[A-Za-z0-9_\-\.]+)\]\s*(?:#.*)?$'
$script:KeyValuePattern = '^\s*(?<key>[A-Za-z0-9_\-]+)\s*=\s*(?:"(?<str>(?:[^"\\]|\\.)*)"|(?<int>-?\d+))\s*(?:#.*)?$'

function ConvertFrom-ReferenceTomlString([string]$Inner) {
    $sb = [System.Text.StringBuilder]::new()
    $i = 0
    while ($i -lt $Inner.Length) {
        $c = $Inner[$i]
        if ($c -eq '\' -and $i + 1 -lt $Inner.Length) {
            $n = $Inner[$i + 1]
            switch ($n) {
                '\' { [void]$sb.Append('\') }
                '"' { [void]$sb.Append('"') }
                'n' { [void]$sb.Append("`n") }
                't' { [void]$sb.Append("`t") }
                'r' { [void]$sb.Append("`r") }
                default { [void]$sb.Append($c); [void]$sb.Append($n) }
            }
            $i += 2
            continue
        }
        [void]$sb.Append($c)
        $i++
    }
    return $sb.ToString()
}

function Read-ReferenceManifest {
    <#
    .SYNOPSIS
        Parses and validates reference/manifest.toml. Returns the schema and
        one object per [repo.<id>] in file order.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "reference manifest not found: $Path"
    }

    $schema = $null
    $current = $null
    $tables = [ordered]@{}
    $lineNo = 0
    foreach ($line in (([IO.File]::ReadAllText($Path)) -split "`r?`n")) {
        $lineNo++
        $trim = $line.Trim()
        if ($trim -eq '' -or $trim.StartsWith('#')) { continue }

        $repoHeader = [regex]::Match($line, $script:RepoHeaderPattern)
        if ($repoHeader.Success) {
            $current = $repoHeader.Groups['id'].Value
            if (-not $tables.Contains($current)) { $tables[$current] = [ordered]@{} }
            continue
        }
        if ([regex]::IsMatch($line, $script:AnyHeaderPattern)) {
            # Unknown table: keep its keys out of the preceding repo table.
            $current = $null
            continue
        }
        $kv = [regex]::Match($line, $script:KeyValuePattern)
        if ($kv.Success) {
            $key = $kv.Groups['key'].Value
            $value = if ($kv.Groups['str'].Success) {
                ConvertFrom-ReferenceTomlString $kv.Groups['str'].Value
            }
            else {
                [int64]$kv.Groups['int'].Value
            }
            if ($null -eq $current) {
                if ($key -eq 'schema') { $schema = $value }
            }
            else {
                $tables[$current][$key] = $value
            }
            continue
        }
        throw "reference manifest line ${lineNo}: unsupported syntax: $line"
    }

    if ($schema -ne 1) { throw "reference manifest '$Path' must declare schema = 1" }
    if ($tables.Count -eq 0) { throw "reference manifest '$Path' has no [repo.<id>] entries" }

    $repositories = @(foreach ($id in $tables.Keys) {
        $table = $tables[$id]
        foreach ($required in @('url', 'path', 'pinned_commit', 'search_probe')) {
            if (-not $table.Contains($required) -or [string]::IsNullOrWhiteSpace([string]$table[$required])) {
                throw "reference manifest repo '$id' is missing required key '$required'"
            }
        }
        $pin = [string]$table['pinned_commit']
        if ($pin -notmatch '^[0-9a-fA-F]{40}$') {
            throw "reference manifest repo '$id' pinned_commit must be a full 40-character commit SHA"
        }
        [pscustomobject]@{
            Id           = [string]$id
            Name         = if ($table.Contains('name')) { [string]$table['name'] } else { [string]$id }
            Url          = [string]$table['url']
            Path         = [string]$table['path']
            PinnedCommit = $pin.ToLowerInvariant()
            License      = if ($table.Contains('license')) { [string]$table['license'] } else { '' }
            SearchProbe  = [string]$table['search_probe']
        }
    })

    return [pscustomobject]@{
        Path         = (Resolve-Path -LiteralPath $Path).Path
        Schema       = [int]$schema
        Repositories = $repositories
    }
}

function Resolve-ReferenceClonePath {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$Path
    )
    if ([string]::IsNullOrWhiteSpace($Path)) { throw 'clone path is empty' }
    if ([IO.Path]::IsPathRooted($Path)) {
        return [IO.Path]::GetFullPath($Path)
    }
    $relative = $Path.Replace('/', '\')
    return [IO.Path]::GetFullPath((Join-Path -Path $RepoRoot -ChildPath $relative))
}

function Assert-ReferenceClonePath {
    <#
    .SYNOPSIS
        Refuses clone paths that are the repo root, an ancestor of it, or .git.
        Prevents a manifest typo from making Git operate on the workspace repo.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$ClonePath
    )
    $repo = [IO.Path]::GetFullPath($RepoRoot).TrimEnd('\', '/')
    $clone = [IO.Path]::GetFullPath($ClonePath).TrimEnd('\', '/')
    if ([string]::IsNullOrEmpty($clone)) { throw 'clone path resolves to an empty path' }

    $comparison = [StringComparison]::OrdinalIgnoreCase
    if ($repo.Equals($clone, $comparison) -or $repo.StartsWith($clone + '\', $comparison)) {
        throw "refusing clone path '$ClonePath': it is the repository root or one of its parents"
    }
    $gitDir = (Join-Path -Path $repo -ChildPath '.git').TrimEnd('\', '/')
    if ($clone.Equals($gitDir, $comparison) -or $clone.StartsWith($gitDir + '\', $comparison)) {
        throw "refusing clone path '$ClonePath': it is inside the repository's .git directory"
    }
}

function Set-ReferenceManifestPin {
    <#
    .SYNOPSIS
        Sets pinned_commit for one [repo.<id>] table, preserving comments and
        ordering. Writes only when the value changes. Returns $true when the
        manifest changed (or would change under -DryRun).
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$RepositoryId,
        [Parameter(Mandatory)][string]$Commit,
        [switch]$DryRun
    )
    if ($Commit -notmatch '^[0-9a-f]{40}$') { throw "invalid commit for repo '$RepositoryId': $Commit" }

    $text = [IO.File]::ReadAllText($Path)
    $lines = [System.Collections.Generic.List[string]]::new()
    foreach ($line in ($text -split "`r?`n")) { $lines.Add($line) }

    $headerPattern = '^\s*\[repo\.' + [regex]::Escape($RepositoryId) + '\]\s*(?:#.*)?$'
    $start = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ([regex]::IsMatch($lines[$i], $headerPattern)) { $start = $i; break }
    }
    if ($start -lt 0) { throw "reference manifest has no [repo.$RepositoryId] table" }

    $end = $lines.Count
    for ($i = $start + 1; $i -lt $lines.Count; $i++) {
        if ([regex]::IsMatch($lines[$i], $script:AnyHeaderPattern)) { $end = $i; break }
    }

    $pinPattern = '^\s*pinned_commit\s*=\s*"(?<value>[^"]*)"(?<tail>\s*(?:#.*)?)$'
    $lastKey = $start
    for ($i = $start + 1; $i -lt $end; $i++) {
        if ([regex]::IsMatch($lines[$i], $script:KeyValuePattern)) { $lastKey = $i }
        $match = [regex]::Match($lines[$i], $pinPattern)
        if ($match.Success) {
            if ($match.Groups['value'].Value -eq $Commit) { return $false }
            $lines[$i] = 'pinned_commit = "' + $Commit + '"' + $match.Groups['tail'].Value
            if (-not $DryRun) {
                [IO.File]::WriteAllText($Path, (($lines -join "`n").TrimEnd("`n") + "`n"), [Text.UTF8Encoding]::new($false))
            }
            return $true
        }
    }

    $lines.Insert($lastKey + 1, ('pinned_commit = "' + $Commit + '"'))
    if (-not $DryRun) {
        [IO.File]::WriteAllText($Path, (($lines -join "`n").TrimEnd("`n") + "`n"), [Text.UTF8Encoding]::new($false))
    }
    return $true
}

function Find-Ripgrep {
    <#
    .SYNOPSIS
        Finds rg.exe on PATH, then in the Kiro installation (the same ripgrep
        that backs workspace search). Returns $null when no copy is found.
    #>
    [CmdletBinding()]
    param()

    $cmd = Get-Command -Name 'rg.exe' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $cmd) { return $cmd.Source }

    $roots = [System.Collections.Generic.List[string]]::new()
    if ($env:LOCALAPPDATA) { $roots.Add((Join-Path -Path $env:LOCALAPPDATA -ChildPath 'Programs\Kiro')) }
    if ($env:ProgramFiles) { $roots.Add((Join-Path -Path $env:ProgramFiles -ChildPath 'Kiro')) }
    $kiro = Get-Command -Name 'kiro.cmd' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $kiro) {
        $roots.Add((Split-Path -Parent (Split-Path -Parent $kiro.Source)))
    }

    foreach ($root in $roots) {
        foreach ($relative in @(
                'resources\app\node_modules.asar.unpacked\@vscode\ripgrep-universal\bin\win32-x64\rg.exe',
                'resources\app\node_modules.asar.unpacked\@vscode\ripgrep\bin\rg.exe',
                'resources\app\node_modules\@vscode\ripgrep\bin\rg.exe')) {
            $candidate = Join-Path -Path $root -ChildPath $relative
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }
    return $null
}

function Invoke-ReferenceProcess {
    <#
    .SYNOPSIS
        Runs a native process with an argument array (no command-string
        interpolation), captures stdout/stderr, and enforces a timeout.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string]$WorkingDirectory,
        [string[]]$ArgumentList = @(),
        [int]$TimeoutSeconds = 600,
        [hashtable]$Environment = @{}
    )
    if (-not (Test-Path -LiteralPath $WorkingDirectory -PathType Container)) {
        throw "working directory not found: $WorkingDirectory"
    }

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    $psi.WorkingDirectory = $WorkingDirectory
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [Text.Encoding]::UTF8
    foreach ($argument in $ArgumentList) { [void]$psi.ArgumentList.Add([string]$argument) }
    foreach ($key in $Environment.Keys) { $psi.Environment[[string]$key] = [string]$Environment[$key] }

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    try {
        [void]$process.Start()
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            try { $process.Kill($true) } catch { $null = $_ }
            throw "process timed out after ${TimeoutSeconds}s: $FilePath $($ArgumentList -join ' ')"
        }
        return [pscustomobject]@{
            ExitCode = $process.ExitCode
            StdOut   = $stdoutTask.GetAwaiter().GetResult()
            StdErr   = $stderrTask.GetAwaiter().GetResult()
        }
    }
    finally {
        $process.Dispose()
    }
}

function Invoke-ReferenceGit {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$GitPath,
        [Parameter(Mandatory)][string]$WorkingDirectory,
        [Parameter(Mandatory)][string[]]$ArgumentList,
        [int]$TimeoutSeconds = 600
    )
    $environment = @{
        GIT_TERMINAL_PROMPT = '0'
        GCM_INTERACTIVE     = 'never'
        GIT_OPTIONAL_LOCKS  = '0'
    }
    $processArgs = @{
        FilePath         = $GitPath
        WorkingDirectory = $WorkingDirectory
        ArgumentList     = $ArgumentList
        TimeoutSeconds   = $TimeoutSeconds
        Environment      = $environment
    }
    return Invoke-ReferenceProcess @processArgs
}

function Test-ReferenceSearchProbe {
    <#
    .SYNOPSIS
        Runs rg --fixed-strings <probe> from the repo root. When the clone is
        inside the repo, the search is scoped with a --glob so .ignore is
        honored exactly as it is for workspace search.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$RgPath,
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$ClonePath,
        [Parameter(Mandatory)][string]$SearchProbe,
        [int]$TimeoutSeconds = 120
    )
    $repo = [IO.Path]::GetFullPath($RepoRoot)
    $clone = [IO.Path]::GetFullPath($ClonePath)
    $relative = [IO.Path]::GetRelativePath($repo, $clone)
    $isInside = -not [IO.Path]::IsPathRooted($relative) -and
        $relative -ne '..' -and
        -not $relative.StartsWith('..' + [IO.Path]::DirectorySeparatorChar) -and
        -not $relative.StartsWith('..' + [IO.Path]::AltDirectorySeparatorChar)

    $arguments = [System.Collections.Generic.List[string]]::new()
    $arguments.Add('--fixed-strings')
    $arguments.Add('--files-with-matches')
    if ($isInside) {
        $glob = ($relative.Replace('\', '/')) + '/**'
        $arguments.Add('--glob')
        $arguments.Add($glob)
        $arguments.Add('--')
        $arguments.Add($SearchProbe)
    }
    else {
        $arguments.Add('--')
        $arguments.Add($SearchProbe)
        $arguments.Add($clone)
    }

    $processArgs = @{
        FilePath         = $RgPath
        WorkingDirectory = $repo
        ArgumentList     = $arguments.ToArray()
        TimeoutSeconds   = $TimeoutSeconds
    }
    $result = Invoke-ReferenceProcess @processArgs
    return [pscustomobject]@{
        Found    = ($result.ExitCode -eq 0 -and -not [string]::IsNullOrWhiteSpace($result.StdOut))
        ExitCode = $result.ExitCode
        Output   = $result.StdOut
        Error    = $result.StdErr
    }
}

Export-ModuleMember -Function Read-ReferenceManifest, Resolve-ReferenceClonePath,
    Assert-ReferenceClonePath, Set-ReferenceManifestPin, Find-Ripgrep,
    Invoke-ReferenceProcess, Invoke-ReferenceGit, Test-ReferenceSearchProbe
