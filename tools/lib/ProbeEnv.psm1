#Requires -Version 7
<#
.SYNOPSIS
    Reusable Python probe-environment setup logic for ISS.

.DESCRIPTION
    Selects the nmspy release for the detected Game_Build, validates that
    Python 3.13 comes from python.org (not the Microsoft Store or uv), writes
    the probe requirements and pyMHF mod_dir configuration, installs packages
    into probes\.venv, and verifies only by importing nmspy and pymhf.

    The entry script is tools/setup-probe-env.ps1. Every path is explicit and
    no function depends on the caller's current directory. The PyPI release
    lookup and Python interpreter-path resolver are injectable scriptblocks so
    tests can exercise pin selection and rejection paths without network or
    installed tools.

    Exported functions:
      Get-ProbePins                  read [python_probe] from tools.toml
      Get-ProbeLocalConfig           read build/game/saves values from local.toml
      Resolve-ProbeGameBuild         -Build override or doctor-recorded build
      Resolve-NmspyPin               choose matching or default nmspy version
      Test-PyPiRelease               check one package version on PyPI
      Test-PythonInterpreterPath     reject WindowsApps and uv-managed paths
      Get-PythonInterpreterProblem   reason a resolved path is rejected
      Resolve-Python313              resolve py -3.13's sys.executable
      Write-PyMhfLocalConfig         write [pymhf.local_config] mod_dir
      Invoke-ProbeEnvironmentSetup   full setup (or -DryRun plan)
      Get-FailedImportName           identify nmspy/pymhf from Python output
#>

Set-StrictMode -Version Latest

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'ToolsInventory.psm1') -Force

function Resolve-ProbePath {
    <#
    .SYNOPSIS
        Resolves a path against BasePath, returning an absolute path without
        trailing separators (except for a drive root).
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

function Test-ProbePathWithin {
    <# Returns true when Child is Parent or is below Parent (segment-aware). #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Child,
        [Parameter(Mandatory)][string]$Parent,
        [Parameter(Mandatory)][string]$BasePath
    )

    $childFull = Resolve-ProbePath -Path $Child -BasePath $BasePath -Name 'child path'
    $parentFull = Resolve-ProbePath -Path $Parent -BasePath $BasePath -Name 'parent path'
    if ($childFull.Equals($parentFull, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    $prefix = $parentFull
    if (-not $prefix.EndsWith('\')) { $prefix += '\' }
    return $childFull.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
}

function Get-ProbeLocalConfig {
    <#
    .SYNOPSIS
        Reads game_build, game_dir, and saves_dir from a doctor-written
        .iss/local.toml. Missing files return null values.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    $empty = [pscustomobject]@{
        Exists         = $false
        GameBuild      = $null
        GameDirectory  = $null
        SavesDirectory = $null
    }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $empty }

    try { $inventory = Read-ToolsInventory -Path $Path }
    catch { throw "cannot read local config '$Path': $($_.Exception.Message)" }

    $table = $inventory['']
    $get = {
        param([string]$Key)
        if ($table.Contains($Key) -and -not [string]::IsNullOrWhiteSpace([string]$table[$Key])) {
            return [string]$table[$Key]
        }
        return $null
    }
    return [pscustomobject]@{
        Exists         = $true
        GameBuild      = (& $get 'game_build')
        GameDirectory  = (& $get 'game_dir')
        SavesDirectory = (& $get 'saves_dir')
    }
}

function Get-ProbePins {
    <#
    .SYNOPSIS
        Reads and validates [python_probe] nmspy_default and pymhf from
        tools/tools.toml.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "tools inventory not found: '$Path'"
    }
    try { $inventory = Read-ToolsInventory -Path $Path }
    catch { throw "cannot read tools inventory '$Path': $($_.Exception.Message)" }
    if (-not $inventory.Contains('python_probe')) {
        throw "tools inventory '$Path' has no [python_probe] table"
    }
    $table = $inventory['python_probe']
    foreach ($key in @('nmspy_default', 'pymhf')) {
        if (-not $table.Contains($key) -or [string]::IsNullOrWhiteSpace([string]$table[$key])) {
            throw "tools inventory '$Path' has no [python_probe].$key"
        }
    }
    $defaultNmspy = [string]$table['nmspy_default']
    $pymhf = [string]$table['pymhf']
    foreach ($entry in @(@('nmspy_default', $defaultNmspy), @('pymhf', $pymhf))) {
        if ($entry[1] -notmatch '^\d+(?:\.\d+)+$') {
            throw "invalid [python_probe].$($entry[0]) version '$($entry[1])' in '$Path'"
        }
    }
    return [pscustomobject]@{
        NmspyDefault = $defaultNmspy
        Pymhf        = $pymhf
    }
}

function Resolve-ProbeGameBuild {
    <#
    .SYNOPSIS
        Returns a numeric Game_Build, or $null for Unknown. An explicit -Build
        overrides the doctor's .iss/local.toml value; no value means Unknown.
    .DESCRIPTION
        The only accepted build form is a numeric Hello Games build id, or the
        literal "Unknown" (case-insensitive). Steam depot build ids are never
        used as a substitute.
    #>
    [CmdletBinding()]
    param(
        [AllowNull()][string]$Build,
        [AllowNull()][object]$LocalConfig
    )

    $candidate = $null
    if (-not [string]::IsNullOrWhiteSpace($Build)) {
        $candidate = $Build.Trim()
    }
    elseif ($null -ne $LocalConfig -and $LocalConfig.Exists -and $LocalConfig.GameBuild) {
        $candidate = [string]$LocalConfig.GameBuild
    }
    if ([string]::IsNullOrWhiteSpace($candidate)) { return $null }
    if ($candidate -ieq 'unknown') { return $null }
    if ($candidate -notmatch '^\d+$') {
        throw "invalid Game_Build '$candidate'; expected a numeric build id or 'Unknown'"
    }
    return $candidate
}

function Test-PyPiRelease {
    <#
    .SYNOPSIS
        Returns true when PyPI publishes the exact package version.
    .DESCRIPTION
        Network errors are failures, not "version absent": falling back after
        an unreachable PyPI could silently install an incompatible probe
        environment. The caller may inject its own lookup instead.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Package,
        [Parameter(Mandatory)][string]$Version,
        [ValidateRange(1, 300)][int]$TimeoutSeconds = 30
    )

    if ($Package -notmatch '^[A-Za-z0-9._-]+$') { throw "invalid PyPI package name '$Package'" }
    if ($Version -notmatch '^[A-Za-z0-9._+-]+$') { throw "invalid package version '$Version'" }
    $uri = 'https://pypi.org/pypi/' + [uri]::EscapeDataString($Package) + '/json'
    try {
        $response = Invoke-RestMethod -Uri $uri -Method Get -TimeoutSec $TimeoutSeconds `
            -Headers @{ 'User-Agent' = 'ISS-setup-probe-env/1.0' } -ErrorAction Stop
    }
    catch {
        throw "PyPI lookup failed for ${Package}==${Version}: $($_.Exception.Message)"
    }
    $releases = $response.PSObject.Properties['releases']
    if ($null -eq $releases -or $null -eq $releases.Value) { return $false }
    return ($null -ne $releases.Value.PSObject.Properties[$Version])
}

function Resolve-NmspyPin {
    <#
    .SYNOPSIS
        Selects nmspy for -Build, or the tools.toml default when the build is
        Unknown or has no matching PyPI release.
    .DESCRIPTION
        -PyPiReleaseLookup is a scriptblock called with one argument: the
        candidate version string (for example '186923.0'). It must return a
        Boolean. Tests can inject this instead of calling PyPI.

        The result's Warning is non-null for an Unknown build and for a known
        build without a matching release; both cases use the default pin and
        must not be treated as build-compatible.
    #>
    [CmdletBinding()]
    param(
        [AllowNull()][string]$Build,
        [Parameter(Mandatory)][string]$DefaultVersion,
        [Parameter(Mandatory)][scriptblock]$PyPiReleaseLookup
    )

    if ($DefaultVersion -notmatch '^\d+(?:\.\d+)+$') {
        throw "invalid default nmspy version '$DefaultVersion'"
    }

    if ([string]::IsNullOrWhiteSpace($Build) -or $Build.Trim() -ieq 'unknown') {
        $warning = "Game_Build is Unknown; using default nmspy==$DefaultVersion from tools.toml. " +
            'Probes may not work until the game build is known and a matching nmspy release is selected.'
        return [pscustomobject]@{
            Build            = $null
            CandidateVersion = $null
            Version          = $DefaultVersion
            NmspyVersion     = $DefaultVersion
            Pin              = "nmspy==$DefaultVersion"
            Source           = 'default-unknown-build'
            Matched          = $false
            Compatible       = $false
            Warning          = $warning
        }
    }

    $buildId = $Build.Trim()
    if ($buildId -notmatch '^\d+$') {
        throw "invalid Game_Build '$buildId'; expected a numeric build id or 'Unknown'"
    }
    $candidate = "$buildId.0"
    $lookupOutput = @(& $PyPiReleaseLookup $candidate)
    if ($lookupOutput.Count -eq 0) {
        throw "PyPI release lookup for nmspy==$candidate returned no result"
    }
    $exists = [bool]$lookupOutput[-1]
    if ($exists) {
        return [pscustomobject]@{
            Build            = $buildId
            CandidateVersion = $candidate
            Version          = $candidate
            NmspyVersion     = $candidate
            Pin              = "nmspy==$candidate"
            Source           = 'pypi-matching-build'
            Matched          = $true
            Compatible       = $true
            Warning          = $null
        }
    }

    $warning = "Game_Build $buildId has no matching nmspy release on PyPI (nmspy==$candidate). " +
        "The default nmspy==$DefaultVersion is selected instead. " +
        'Probes may not work until a matching nmspy version is released.'
    return [pscustomobject]@{
        Build            = $buildId
        CandidateVersion = $candidate
        Version          = $DefaultVersion
        NmspyVersion     = $DefaultVersion
        Pin              = "nmspy==$DefaultVersion"
        Source           = 'default-no-matching-release'
        Matched          = $false
        Compatible       = $false
        Warning          = $warning
    }
}

function Get-PythonInterpreterProblem {
    <#
    .SYNOPSIS
        Returns $null for an acceptable resolved Python path, otherwise the
        reason it is rejected. WindowsApps and uv-managed paths are rejected.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory, Position = 0)][Alias('ResolvedPath')][AllowEmptyString()][string]$Path
    )

    if ([string]::IsNullOrWhiteSpace($Path)) { return 'the resolved interpreter path is empty' }
    $p = $Path.Trim()
    if ($p.Length -ge 2) {
        $first = $p[0]
        $last = $p[$p.Length - 1]
        if (($first -eq '"' -and $last -eq '"') -or ($first -eq "'" -and $last -eq "'")) {
            $p = $p.Substring(1, $p.Length - 2)
        }
    }
    $p = $p.Replace('/', '\')
    try { $p = [IO.Path]::GetFullPath($p) }
    catch { return "the resolved interpreter path is invalid: $p" }

    if ($p -match '(?i)(^|\\)WindowsApps(?:\\|$)') {
        return 'it is a Microsoft Store/WindowsApps interpreter, not the python.org build'
    }
    if ($p -match '(?i)(^|\\)uv\\python(?:\\|$)') {
        return 'it is a uv-managed interpreter, not the python.org build'
    }
    return $null
}

function Test-PythonInterpreterPath {
    <# Returns $true only for a resolved path that is not WindowsApps or uv. #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory, Position = 0)][Alias('ResolvedPath')][AllowEmptyString()][string]$Path
    )

    return [string]::IsNullOrEmpty((Get-PythonInterpreterProblem -Path $Path))
}

function Find-PythonLauncher {
    [CmdletBinding()]
    param(
        [string]$PythonLauncherPath = '',
        [Parameter(Mandatory)][string]$BasePath
    )

    if (-not [string]::IsNullOrWhiteSpace($PythonLauncherPath)) {
        $explicit = $PythonLauncherPath
        if (-not [IO.Path]::IsPathRooted($explicit)) {
            $explicit = Join-Path -Path $BasePath -ChildPath $explicit
        }
        $explicit = [IO.Path]::GetFullPath($explicit)
        if (-not (Test-Path -LiteralPath $explicit -PathType Leaf)) {
            throw "Python launcher not found: '$explicit'"
        }
        return (Resolve-Path -LiteralPath $explicit).Path
    }
    $cmd = Get-Command -Name 'py.exe' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $cmd) { return $cmd.Source }
    $fallbacks = @()
    if ($env:WINDIR) { $fallbacks += Join-Path -Path $env:WINDIR -ChildPath 'py.exe' }
    if ($env:LOCALAPPDATA) {
        $fallbacks += Join-Path -Path $env:LOCALAPPDATA -ChildPath 'Programs\Python\Launcher\py.exe'
    }
    foreach ($candidate in $fallbacks) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
    }
    throw "Python launcher 'py.exe' was not found; install python.org Python 3.13"
}

function Invoke-ProbeProcess {
    <#
    .SYNOPSIS
        Runs an executable with an argument array and a hard timeout. Returns
        ExitCode, Stdout, Stderr, Output, and TimedOut without throwing on a
        non-zero exit.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [string[]]$ArgumentList = @(),
        [Parameter(Mandatory)][string]$WorkingDirectory,
        [ValidateRange(1, 3600)][int]$TimeoutSeconds = 120,
        [string]$Description = 'process'
    )

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    foreach ($argument in $ArgumentList) { [void]$psi.ArgumentList.Add($argument) }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    $psi.WorkingDirectory = $WorkingDirectory

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    try { [void]$process.Start() }
    catch {
        $process.Dispose()
        throw "$Description failed to start '$FilePath': $($_.Exception.Message)"
    }

    try {
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        $completed = $process.WaitForExit($TimeoutSeconds * 1000)
        if (-not $completed) {
            try { $process.Kill($true) }
            catch { $null = $_ }
            [void]$process.WaitForExit(5000)
        }
        else {
            $process.WaitForExit()
        }
        $stdout = $outTask.GetAwaiter().GetResult()
        $stderr = $errTask.GetAwaiter().GetResult()
        $exitCode = if ($process.HasExited) { [int]$process.ExitCode } else { -1 }
        $combined = (@($stdout.TrimEnd(), $stderr.TrimEnd()) | Where-Object { $_ }) -join "`n"
        return [pscustomobject]@{
            ExitCode = $exitCode
            Stdout   = $stdout
            Stderr   = $stderr
            Output   = $combined
            TimedOut = (-not $completed)
        }
    }
    finally {
        $process.Dispose()
    }
}

function Resolve-Python313 {
    <#
    .SYNOPSIS
        Resolves the python.org Python 3.13 interpreter behind `py -3.13`.
    .DESCRIPTION
        -PythonPathResolver is an optional test hook. It receives the launcher
        path (or an empty string when none was supplied) and returns the
        resolved sys.executable path. The real path uses only
        `py -3.13 -c "import sys; print(sys.executable)"`.
    #>
    [CmdletBinding()]
    param(
        [string]$PythonLauncherPath = '',
        [scriptblock]$PythonPathResolver,
        [Parameter(Mandatory)][string]$WorkingDirectory
    )

    $launcher = $PythonLauncherPath
    if ([string]::IsNullOrWhiteSpace($launcher) -and $null -eq $PythonPathResolver) {
        $launcher = Find-PythonLauncher -BasePath $WorkingDirectory
    }

    if ($null -ne $PythonPathResolver) {
        $rawOutput = @(& $PythonPathResolver $launcher)
        if ($rawOutput.Count -eq 0) { throw 'Python path resolver returned no result' }
        $raw = [string]$rawOutput[-1]
    }
    else {
        $resolved = Invoke-ProbeProcess -FilePath $launcher `
            -ArgumentList @('-3.13', '-c', 'import sys; print(sys.executable)') `
            -WorkingDirectory $WorkingDirectory -TimeoutSeconds 30 `
            -Description 'resolve Python 3.13 interpreter'
        if ($resolved.TimedOut) {
            throw 'timed out resolving Python 3.13 with the py launcher'
        }
        if ($resolved.ExitCode -ne 0) {
            throw ("py -3.13 could not resolve a Python 3.13 interpreter (exit {0}): {1}" -f
                $resolved.ExitCode, $resolved.Output)
        }
        $raw = ($resolved.Stdout -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
    }

    if ([string]::IsNullOrWhiteSpace($raw)) {
        throw 'py -3.13 returned an empty interpreter path'
    }
    $resolvedPath = Resolve-ProbePath -Path $raw -BasePath $WorkingDirectory -Name 'Python 3.13 interpreter'
    $problem = Get-PythonInterpreterProblem -Path $resolvedPath
    if ($null -ne $problem) {
        throw "Python 3.13 resolved to '$resolvedPath', which is not acceptable: $problem"
    }
    return $resolvedPath
}

function ConvertTo-ProbeTomlBasicString([string]$Value) {
    $escaped = $Value.Replace('\', '\\').Replace('"', '\"').Replace("`r", '\r').Replace("`n", '\n').Replace("`t", '\t')
    return '"' + $escaped + '"'
}

function Write-PyMhfLocalConfig {
    <#
    .SYNOPSIS
        Writes %APPDATA%\pymhf\nmspy\pymhf.local.toml with
        [pymhf.local_config] mod_dir = <repo probes>.
    .DESCRIPTION
        Refuses a mod_dir or destination file inside the game or saves folder,
        when those folders are known. With -DryRun, returns the content and
        writes nothing.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][Alias('ProbesRoot')][string]$ModDir,
        [Parameter(Mandatory)][string]$BasePath,
        [AllowNull()][string]$GameDirectory,
        [AllowNull()][string]$SavesDirectory,
        [switch]$DryRun
    )

    $config = Resolve-ProbePath -Path $Path -BasePath $BasePath -Name 'pyMHF local config'
    $mods = Resolve-ProbePath -Path $ModDir -BasePath $BasePath -Name 'pyMHF mod_dir'

    foreach ($root in @($GameDirectory, $SavesDirectory)) {
        if ([string]::IsNullOrWhiteSpace($root)) { continue }
        $resolvedRoot = Resolve-ProbePath -Path $root -BasePath $BasePath -Name 'protected folder'
        if (Test-ProbePathWithin -Child $mods -Parent $resolvedRoot -BasePath $BasePath) {
            throw "refusing pyMHF mod_dir '$mods': it is inside protected folder '$resolvedRoot'"
        }
        if (Test-ProbePathWithin -Child $config -Parent $resolvedRoot -BasePath $BasePath) {
            throw "refusing pyMHF config '$config': it is inside protected folder '$resolvedRoot'"
        }
    }
    # A named game folder is refused even when local.toml is absent/stale.
    if ($mods -match "(?i)(^|\\)No Man's Sky(?:\\|$)") {
        throw "refusing pyMHF mod_dir '$mods': the mod folder must not be inside the game folder"
    }
    if ($config -match "(?i)(^|\\)No Man's Sky(?:\\|$)") {
        throw "refusing pyMHF config '$config': the config file must not be inside the game folder"
    }

    $content = "[pymhf.local_config]`nmod_dir = $(ConvertTo-ProbeTomlBasicString $mods)`n"
    if (-not $DryRun) {
        $parent = Split-Path -Parent $config
        if ($parent) { [void][IO.Directory]::CreateDirectory($parent) }
        [IO.File]::WriteAllText($config, $content, [Text.UTF8Encoding]::new($false))
    }
    return [pscustomobject]@{
        Path    = $config
        ModDir  = $mods
        Content = $content
    }
}

function Get-FailedImportName {
    <#
    .SYNOPSIS
        Best-effort identification of whether nmspy or pymhf failed from the
        output of `python -c "import nmspy, pymhf"`.
    #>
    [CmdletBinding()]
    param([AllowEmptyString()][string]$Output = '')

    if ([string]::IsNullOrWhiteSpace($Output)) { return 'nmspy, pymhf' }

    $missing = [regex]::Matches($Output, 'No module named\W+(?<name>[A-Za-z0-9_.]+)')
    foreach ($match in $missing) {
        $root = ($match.Groups['name'].Value -split '\.')[0]
        if ($root -ieq 'nmspy' -or $root -ieq 'pymhf') { return $root.ToLowerInvariant() }
    }

    $files = @([regex]::Matches($Output, 'File "(?<path>[^"]+)"') | ForEach-Object { $_.Groups['path'].Value })
    [array]::Reverse($files)
    foreach ($file in $files) {
        if ($file -match '(?i)[\\/]nmspy[\\/]') { return 'nmspy' }
        if ($file -match '(?i)[\\/]pymhf[\\/]') { return 'pymhf' }
    }

    if ($Output -match '(?i)\bpymhf\b') { return 'pymhf' }
    if ($Output -match '(?i)\bnmspy\b') { return 'nmspy' }
    return 'nmspy, pymhf'
}

function Write-ProbeMessage([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
}

function Invoke-ProbeEnvironmentSetup {
    <#
    .SYNOPSIS
        Selects pins and creates/verifies probes\.venv, or reports the plan
        with -DryRun.
    .DESCRIPTION
        Test hooks:
          -PyPiReleaseLookup   scriptblock(version) -> Boolean
          -PythonPathResolver  scriptblock(launcher) -> resolved python.exe

        -Build takes precedence over game_build in -LocalConfigPath. Without
        -Build, the doctor's value is used; an absent/Unknown value selects the
        tools.toml default. The script never launches NMS or calls run_module.
    #>
    [CmdletBinding()]
    param(
        [AllowNull()][string]$Build,
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$ProbesRoot,
        [Parameter(Mandatory)][string]$ToolsTomlPath,
        [Parameter(Mandatory)][string]$LocalConfigPath,
        [Parameter(Mandatory)][string]$PyMhfConfigPath,
        [string]$PythonLauncherPath = '',
        [scriptblock]$PyPiReleaseLookup,
        [scriptblock]$PythonPathResolver,
        [switch]$DryRun
    )

    $repo = Resolve-ProbePath -Path $RepoRoot -BasePath $RepoRoot -Name 'repository root'
    $probes = Resolve-ProbePath -Path $ProbesRoot -BasePath $repo -Name 'probes folder'
    $toolsToml = Resolve-ProbePath -Path $ToolsTomlPath -BasePath $repo -Name 'tools inventory'
    $localPath = Resolve-ProbePath -Path $LocalConfigPath -BasePath $repo -Name 'local config'
    $pyMhfConfig = Resolve-ProbePath -Path $PyMhfConfigPath -BasePath $repo -Name 'pyMHF local config'

    $local = Get-ProbeLocalConfig -Path $localPath
    $buildWasPassed = $PSBoundParameters.ContainsKey('Build') -and -not [string]::IsNullOrWhiteSpace($Build)
    $buildId = if ($buildWasPassed) {
        Resolve-ProbeGameBuild -Build $Build
    }
    else {
        Resolve-ProbeGameBuild -LocalConfig $local
    }

    $pins = Get-ProbePins -Path $toolsToml
    $lookup = if ($null -ne $PyPiReleaseLookup) {
        $PyPiReleaseLookup
    }
    else {
        { param([string]$Version) Test-PyPiRelease -Package 'nmspy' -Version $Version }
    }
    $pin = Resolve-NmspyPin -Build $buildId -DefaultVersion $pins.NmspyDefault -PyPiReleaseLookup $lookup

    # The Python launcher is only needed for real creation, but resolving the
    # interpreter is part of both the plan and the real safety checks.
    $launcher = $PythonLauncherPath
    if ([string]::IsNullOrWhiteSpace($launcher) -and $null -eq $PythonPathResolver) {
        $launcher = Find-PythonLauncher -BasePath $repo
    }
    $python = Resolve-Python313 -PythonLauncherPath $launcher -PythonPathResolver $PythonPathResolver `
        -WorkingDirectory $repo

    $game = $local.GameDirectory
    $saves = $local.SavesDirectory
    if (($probes -match "(?i)(^|\\)No Man's Sky(?:\\|$)") -or
        ($pyMhfConfig -match "(?i)(^|\\)No Man's Sky(?:\\$)")) {
        throw "refusing probe environment: the probes folder and pyMHF config must not be inside the game folder"
    }
    if ($null -ne $game) {
        if (Test-ProbePathWithin -Child $probes -Parent $game -BasePath $repo) {
            throw "refusing probe environment: probes folder '$probes' is inside game folder '$game'"
        }
        if (Test-ProbePathWithin -Child $pyMhfConfig -Parent $game -BasePath $repo) {
            throw "refusing pyMHF config '$pyMhfConfig': it is inside game folder '$game'"
        }
    }
    if ($null -ne $saves) {
        if (Test-ProbePathWithin -Child $probes -Parent $saves -BasePath $repo) {
            throw "refusing probe environment: probes folder '$probes' is inside saves folder '$saves'"
        }
    }

    $venv = Join-Path -Path $probes -ChildPath '.venv'
    $venvPython = Join-Path -Path $venv -ChildPath 'Scripts\python.exe'
    $requirements = Join-Path -Path $probes -ChildPath 'requirements.txt'
    $buildLabel = if ($null -eq $buildId) { 'Unknown' } else { $buildId }

    Write-ProbeMessage "Game_Build: $buildLabel"
    Write-ProbeMessage "Python 3.13: $python"
    Write-ProbeMessage "Selected: nmspy==$($pin.Version), pymhf==$($pins.Pymhf)"

    if ($DryRun) {
        Write-ProbeMessage "DRY RUN: would create '$venv' with py -3.13 -m venv"
        Write-ProbeMessage "DRY RUN: would write '$requirements'"
        Write-ProbeMessage "DRY RUN: would write '$pyMhfConfig'"
        Write-ProbeMessage 'DRY RUN: would install with the venv python -m pip install -r'
        Write-ProbeMessage 'DRY RUN: would verify only with python -c "import nmspy, pymhf"'
    }
    else {
        if ([string]::IsNullOrWhiteSpace($launcher)) {
            throw 'the py launcher path is required to create the virtual environment'
        }
        [void][IO.Directory]::CreateDirectory($probes)

        Write-ProbeMessage "Creating virtual environment: '$venv'"
        $venvResult = Invoke-ProbeProcess -FilePath $launcher `
            -ArgumentList @('-3.13', '-m', 'venv', $venv) `
            -WorkingDirectory $repo -TimeoutSeconds 300 -Description 'create probe virtual environment'
        if ($venvResult.TimedOut) {
            throw "creating probes/.venv timed out. USER STEP: run '$launcher -3.13 -m venv `"$venv`"' manually and re-run setup"
        }
        if ($venvResult.ExitCode -ne 0) {
            throw ("creating probes/.venv failed (exit {0}): {1}" -f $venvResult.ExitCode, $venvResult.Output)
        }
        if (-not (Test-Path -LiteralPath $venvPython -PathType Leaf)) {
            throw "virtual environment was created without '$venvPython'"
        }

        $requirementsContent = "nmspy==$($pin.Version)`npymhf==$($pins.Pymhf)`n"
        [IO.File]::WriteAllText($requirements, $requirementsContent, [Text.UTF8Encoding]::new($false))
        Write-ProbeMessage "Wrote '$requirements'"

        Write-ProbeMessage "Installing nmspy==$($pin.Version) and pymhf==$($pins.Pymhf)"
        $pipResult = Invoke-ProbeProcess -FilePath $venvPython `
            -ArgumentList @('-m', 'pip', 'install', '-r', $requirements) `
            -WorkingDirectory $repo -TimeoutSeconds 900 -Description 'install probe dependencies'
        if ($pipResult.TimedOut) {
            throw "pip install timed out. USER STEP: run '$venvPython -m pip install -r `"$requirements`"' manually and re-run setup"
        }
        if ($pipResult.ExitCode -ne 0) {
            throw ("pip install failed (exit {0}): {1}" -f $pipResult.ExitCode, $pipResult.Output)
        }

        $configResult = Write-PyMhfLocalConfig -Path $pyMhfConfig -ModDir $probes -BasePath $repo `
            -GameDirectory $game -SavesDirectory $saves
        Write-ProbeMessage "Wrote pyMHF mod_dir to '$($configResult.Path)'"

        # pyMHF 0.2.5 builds interactive questionary prompts at import time.
        # Its supported non-interactive switch is PYTEST_VERSION (checked in
        # pymhf/__init__.py); without it, prompt_toolkit fails on the
        # redirected output this script uses. Set it only for this child so
        # the import check needs no console. It does not start the game.
        Write-ProbeMessage 'Verifying imports: python -c "import nmspy, pymhf"'
        $previousPytestVersion = $env:PYTEST_VERSION
        try {
            $env:PYTEST_VERSION = '1'
            $verify = Invoke-ProbeProcess -FilePath $venvPython `
                -ArgumentList @('-c', 'import nmspy, pymhf') `
                -WorkingDirectory $repo -TimeoutSeconds 120 -Description 'probe import verification'
        }
        finally {
            $env:PYTEST_VERSION = $previousPytestVersion
        }
        if ($verify.TimedOut) {
            throw 'probe import verification timed out running: python -c "import nmspy, pymhf"'
        }
        if ($verify.ExitCode -ne 0) {
            $failed = Get-FailedImportName -Output $verify.Output
            throw ("probe import verification failed: import of '{0}' failed " +
                "(python -c `"import nmspy, pymhf`", exit {1}): {2}" -f $failed, $verify.ExitCode, $verify.Output)
        }
        Write-ProbeMessage 'Import verification passed: nmspy, pymhf'
    }

    return [pscustomobject]@{
        ExitCode         = 0
        Success          = $true
        DryRun           = [bool]$DryRun
        Build            = $buildId
        BuildKnown       = ($null -ne $buildId)
        NmspyVersion     = $pin.Version
        PymhfVersion     = $pins.Pymhf
        Warning          = $pin.Warning
        PythonPath       = $python
        PythonLauncher   = $launcher
        ProbesRoot       = $probes
        VenvPath         = $venv
        RequirementsPath = $requirements
        PyMhfConfigPath  = $pyMhfConfig
        PinSource        = $pin.Source
    }
}

Export-ModuleMember -Function Get-ProbePins, Get-ProbeLocalConfig, Resolve-ProbeGameBuild,
    Resolve-NmspyPin, Test-PyPiRelease, Test-PythonInterpreterPath,
    Get-PythonInterpreterProblem, Resolve-Python313, Write-PyMhfLocalConfig,
    Invoke-ProbeEnvironmentSetup, Get-FailedImportName
