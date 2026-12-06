#Requires -Version 7
<#
.SYNOPSIS
    Creates the read-only NMS.py/pyMHF probe environment without launching NMS.

.DESCRIPTION
    Uses python.org Python 3.13 through `py -3.13` to create probes\.venv.
    The resolved interpreter is rejected when it is a Microsoft Store
    (WindowsApps) or uv-managed Python.

    The Game_Build comes from -Build, otherwise .iss/local.toml (written by the
    doctor), otherwise Unknown. A matching nmspy==<Game_Build>.0 is selected
    when PyPI publishes it; otherwise the default nmspy pin in
    tools/tools.toml is used. pymhf is always pinned to the version required
    by [python_probe] in tools/tools.toml. A known build with no matching
    release emits a warning; an Unknown build also reports that compatibility
    is not established.

    Writes probes/requirements.txt and
    %APPDATA%\pymhf\nmspy\pymhf.local.toml. The latter sets
    [pymhf.local_config] mod_dir to the repository probes folder and is
    refused if that folder is inside the game installation or saves folder.

    Verification imports only nmspy and pymhf with
    `python -c "import nmspy, pymhf"`. It never calls run_module and never
    starts No Man's Sky.

.PARAMETER Build
    Numeric Hello Games Game_Build (for example 186923), or Unknown. Defaults
    to game_build in .iss/local.toml, else Unknown.

.PARAMETER ProbesRoot
    Probe folder to configure. Default: the repository probes folder.

.PARAMETER ToolsTomlPath
    Tools inventory containing [python_probe]. Default: tools/tools.toml.

.PARAMETER LocalConfigPath
    Doctor local configuration. Default: .iss/local.toml.

.PARAMETER PyMhfConfigPath
    pyMHF local config to write. Default:
    %APPDATA%\pymhf\nmspy\pymhf.local.toml.

.PARAMETER PythonLauncherPath
    Explicit path to py.exe. Default: discover the Python launcher.

.PARAMETER PyPiReleaseLookup
    Test hook: scriptblock receiving a candidate nmspy version and returning
    $true when that release exists. Default: query PyPI's nmspy JSON API.

.PARAMETER PythonPathResolver
    Test hook: scriptblock receiving the launcher path and returning the
    resolved Python 3.13 executable path.

.PARAMETER DryRun
    Resolves the build, PyPI pin, and interpreter and reports the plan without
    creating directories, writing files, installing packages, or logging.

.PARAMETER LogPath
    Progress log appended during real setup. Default:
    $env:TEMP\iss-setup-probe-env.log. Ignored with -DryRun.

.EXAMPLE
    pwsh -NoProfile -File tools/setup-probe-env.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/setup-probe-env.ps1 -Build 186923 -DryRun

.NOTES
    Exit codes: 0 = environment created and imports verified, or -DryRun plan;
    1 = invalid configuration, rejected interpreter, PyPI lookup/install
    failure, or failed import. The last output line is always DONE rc=<n>.
#>
[CmdletBinding()]
param(
    [string]$Build,
    [string]$ProbesRoot = (Join-Path -Path (Join-Path -Path $PSScriptRoot -ChildPath '..') -ChildPath 'probes'),
    [string]$ToolsTomlPath = (Join-Path -Path $PSScriptRoot -ChildPath 'tools.toml'),
    [string]$LocalConfigPath = (Join-Path -Path (Join-Path -Path $PSScriptRoot -ChildPath '..') -ChildPath '.iss\local.toml'),
    [string]$PyMhfConfigPath = $(if ($env:APPDATA) {
            Join-Path -Path $env:APPDATA -ChildPath 'pymhf\nmspy\pymhf.local.toml'
        }
        else {
            Join-Path -Path $HOME -ChildPath 'AppData\Roaming\pymhf\nmspy\pymhf.local.toml'
        }),
    [string]$PythonLauncherPath = '',
    [scriptblock]$PyPiReleaseLookup,
    [scriptblock]$PythonPathResolver,
    [switch]$DryRun,
    [string]$LogPath = (Join-Path -Path ([IO.Path]::GetTempPath()) -ChildPath 'iss-setup-probe-env.log')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')).Path

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\ProbeEnv.psm1') -Force

function Write-Info([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
    if ($DryRun -or [string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # Logging is best-effort; an import-verified environment is the result.
        $null = $_
    }
}

function Exit-Script([int]$Code) {
    Write-Info "DONE rc=$Code"
    exit $Code
}

try {
    $setupParameters = @{
        RepoRoot         = $RepoRoot
        ProbesRoot       = $ProbesRoot
        ToolsTomlPath    = $ToolsTomlPath
        LocalConfigPath  = $LocalConfigPath
        PyMhfConfigPath  = $PyMhfConfigPath
        DryRun           = [bool]$DryRun
    }
    if ($PSBoundParameters.ContainsKey('Build')) { $setupParameters.Build = $Build }
    if (-not [string]::IsNullOrWhiteSpace($PythonLauncherPath)) {
        $setupParameters.PythonLauncherPath = $PythonLauncherPath
    }
    if ($null -ne $PyPiReleaseLookup) { $setupParameters.PyPiReleaseLookup = $PyPiReleaseLookup }
    if ($null -ne $PythonPathResolver) { $setupParameters.PythonPathResolver = $PythonPathResolver }

    $result = Invoke-ProbeEnvironmentSetup @setupParameters
}
catch {
    $reason = $_.Exception.Message
    [Console]::Error.WriteLine("setup-probe-env: $reason")
    Write-Info "Probe environment setup FAILED: $reason"
    Exit-Script 1
}

if ($null -ne $result.Warning) {
    $warningLine = "WARNING: $($result.Warning)"
    Write-Info $warningLine
    [Console]::Error.WriteLine($warningLine)
}

if ($result.DryRun) {
    Write-Info ("Dry run complete: build={0}, nmspy=={1}, pymhf=={2}; no changes made." -f
        $(if ($result.BuildKnown) { $result.Build } else { 'Unknown' }), $result.NmspyVersion, $result.PymhfVersion)
}
else {
    Write-Info ("Probe environment ready: build={0}, nmspy=={1}, pymhf=={2}; imports verified." -f
        $(if ($result.BuildKnown) { $result.Build } else { 'Unknown' }), $result.NmspyVersion, $result.PymhfVersion)
}
Exit-Script 0