#Requires -Version 7
<#
.SYNOPSIS
    Idempotent installer for the ISS core developer tools.

.DESCRIPTION
    Detects every core tool and its version first, then installs only what is
    missing or below the `min` version in tools/tools.toml. After installing,
    it re-detects, writes each detected version into `recorded` in
    tools/tools.toml, and regenerates docs/tools.md.

    Core tools handled here: rustup, rust (MSVC host + rustfmt + clippy),
    vs_buildtools (MSVC C++ toolchain + Windows SDK), git, gh, python
    (python.org 3.13), pwsh, pester (5.x), cargo_deny. It also installs the
    recommended Kiro extensions from .vscode/extensions.json.

    Installs that may raise a UAC prompt are announced first as a USER STEP
    with the exact command.

    This script never installs Cheat Engine and never changes global or system
    Git configuration.

    Extension point: add a spec to $ToolSpecs (see "Tool specs" below). Task
    21.1 adds jdk, ghidra, and x64dbg there.

.PARAMETER DryRun
    Detect and report only. Installs nothing and writes no file. Exits 0.

.PARAMETER SkipExtensions
    Do not detect or install Kiro extensions.

.PARAMETER Only
    Limit detection and installation to the named tools (tools.toml names).
    Accepts an array or one comma-separated string (as passed by pwsh -File).

.PARAMETER LogPath
    Progress log file (appended). Default: $env:TEMP\iss-install-devtools.log.

.PARAMETER ExtensionTimeoutSeconds
    Time limit for each kiro.cmd call. On timeout the process tree is killed
    and a USER STEP is printed instead. Default 30.

.EXAMPLE
    pwsh -NoProfile -File tools/install-devtools.ps1 -DryRun

.NOTES
    Exit codes: 0 = all handled tools pass (always 0 with -DryRun);
    1 = at least one tool is still missing or below min after installing;
    2 = usage or inventory error.
    The last output line is always `DONE rc=<n>`.
#>
[CmdletBinding()]
param(
    [switch]$DryRun,
    [switch]$SkipExtensions,
    [string[]]$Only,
    [string]$LogPath = (Join-Path -Path ([IO.Path]::GetTempPath()) -ChildPath 'iss-install-devtools.log'),
    [ValidateRange(1, 600)][int]$ExtensionTimeoutSeconds = 30
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$TomlPath = Join-Path -Path $PSScriptRoot -ChildPath 'tools.toml'
$DocsPath = Join-Path -Path $RepoRoot -ChildPath 'docs\tools.md'
$ExtensionsPath = Join-Path -Path $RepoRoot -ChildPath '.vscode\extensions.json'
$MsvcHost = 'x86_64-pc-windows-msvc'

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\ToolsInventory.psm1') -Force

# ---------------------------------------------------------------- helpers ---

# Progress and result lines go straight to stdout (not the pipeline, so functions
# that return values stay clean) and are appended to $LogPath.
function Write-Info([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
    try { [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false)) }
    catch { $null = $_ }
}
function Write-UserStep([string]$Message) { Write-Info "USER STEP: $Message" }

function Exit-Script([int]$Code) {
    Write-Info "DONE rc=$Code"
    exit $Code
}

function Format-CommandLine([string]$Exe, [string[]]$ArgList) {
    $parts = @($Exe) + @($ArgList) | ForEach-Object {
        if ($_ -eq '' -or $_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ }
    }
    return ($parts -join ' ')
}

function Find-Exe([string[]]$Names, [string[]]$Fallbacks = @()) {
    foreach ($n in $Names) {
        $cmd = Get-Command -Name $n -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($null -ne $cmd) { return $cmd.Source }
    }
    foreach ($f in $Fallbacks) {
        if ($f -and (Test-Path -LiteralPath $f)) { return $f }
    }
    return $null
}

# Runs an executable with an argument array and captures stdout. Never throws.
function Invoke-Capture([string]$Exe, [string[]]$ArgList = @()) {
    $ErrorActionPreference = 'Continue'
    try {
        $out = & $Exe @ArgList 2>$null
        $code = $LASTEXITCODE
    }
    catch {
        return [pscustomobject]@{ Code = -1; Out = '' }
    }
    return [pscustomobject]@{ Code = $code; Out = ((@($out) | ForEach-Object { [string]$_ }) -join "`n") }
}

# Runs an executable with an argument array, streaming output. Returns the exit code.
function Invoke-Live([string]$Exe, [string[]]$ArgList) {
    Write-Info ("  > " + (Format-CommandLine $Exe $ArgList))
    $ErrorActionPreference = 'Continue'
    # Forward output to stdout/log so it does not join the return value.
    & $Exe @ArgList 2>&1 | ForEach-Object { Write-Info ("    " + [string]$_) }
    return [int]$LASTEXITCODE
}

# Runs a .cmd through cmd.exe with a time limit. Returns @{ Code; Out } or $null
# on timeout (the process tree is killed). Never throws.
function Invoke-CmdBounded([string]$CmdFile, [string[]]$ArgList, [int]$TimeoutSeconds) {
    $outFile = [IO.Path]::GetTempFileName()
    $errFile = [IO.Path]::GetTempFileName()
    try {
        $inner = '"' + $CmdFile + '"' + $(if ($ArgList) { ' ' + ($ArgList -join ' ') } else { '' })
        $cmdExe = Join-Path -Path $env:SystemRoot -ChildPath 'System32\cmd.exe'
        $p = Start-Process -FilePath $cmdExe -ArgumentList @('/d', '/s', '/c', ('"' + $inner + '"')) `
            -PassThru -NoNewWindow -RedirectStandardOutput $outFile -RedirectStandardError $errFile
        if (-not $p.WaitForExit($TimeoutSeconds * 1000)) {
            $taskkill = Join-Path -Path $env:SystemRoot -ChildPath 'System32\taskkill.exe'
            & $taskkill /T /F /PID $p.Id 2>&1 | Out-Null
            return $null
        }
        return [pscustomobject]@{ Code = $p.ExitCode; Out = [IO.File]::ReadAllText($outFile) }
    }
    catch {
        return [pscustomobject]@{ Code = -1; Out = '' }
    }
    finally {
        Remove-Item -LiteralPath $outFile, $errFile -Force -ErrorAction SilentlyContinue
    }
}

function Update-SessionPath {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $cargoBin = Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin'
    $env:Path = (@($cargoBin, $machine, $user) | Where-Object { $_ }) -join ';'
}

function New-Detection([bool]$Found, [string]$Version, [string]$Problem = $null, [string]$Detail = $null) {
    return [pscustomobject]@{ Found = $Found; Version = $Version; Problem = $Problem; Detail = $Detail }
}

function Get-WingetId([System.Collections.IDictionary]$Tool) {
    $source = [string]$Tool['source']
    if ($source.StartsWith('winget:')) { return $source.Substring(7) }
    return $null
}

function Get-WingetArgs([string]$Id, [string[]]$Extra = @()) {
    return @('install', '--id', $Id, '--exact', '--source', 'winget',
        '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity') + $Extra
}

# Installs a winget package. $Elevated announces the UAC prompt as a USER STEP first.
function Install-Winget([string]$Id, [bool]$Elevated, [string[]]$Extra = @()) {
    $winget = Find-Exe @('winget.exe', 'winget')
    $wingetArgs = Get-WingetArgs $Id $Extra
    if ($null -eq $winget) {
        Write-UserStep ("winget is not available. Install 'App Installer' from the Microsoft Store, then run: " +
            (Format-CommandLine 'winget' $wingetArgs))
        return $false
    }
    if ($Elevated) {
        Write-UserStep ("approve the UAC prompt for $Id. Command: " + (Format-CommandLine 'winget' $wingetArgs))
    }
    $code = Invoke-Live $winget $wingetArgs
    Update-SessionPath
    if ($code -ne 0) { Write-Warning "winget install $Id exited with $code" }
    return ($code -eq 0)
}

function Get-Rustup {
    return Find-Exe @('rustup') @((Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\rustup.exe'))
}

function Get-Cargo {
    return Find-Exe @('cargo') @((Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\cargo.exe'))
}

function Get-Vswhere {
    $pf86 = [Environment]::GetFolderPath('ProgramFilesX86')
    return Find-Exe @('vswhere.exe') @((Join-Path -Path $pf86 -ChildPath 'Microsoft Visual Studio\Installer\vswhere.exe'))
}

function Get-Pwsh {
    # Prefer the 64-bit PowerShell 7 (the one ./dev uses) over any 32-bit copy on PATH.
    $pf64 = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
    $x64 = Join-Path -Path $pf64 -ChildPath 'PowerShell\7\pwsh.exe'
    if (Test-Path -LiteralPath $x64) { return $x64 }
    return Find-Exe @('pwsh.exe', 'pwsh')
}

# ------------------------------------------------------------- tool specs ---
# Each spec: Name (tools.toml name), Detect { param($tool) -> New-Detection },
# Install { param($tool) -> $true/$false }. Detect must be read-only.
# Task 21.1: append specs for jdk, ghidra, and x64dbg to this list.

$ToolSpecs = [System.Collections.Generic.List[object]]::new()

$ToolSpecs.Add(@{
        Name    = 'rustup'
        Detect  = {
            param($tool)
            $exe = Get-Rustup
            if (-not $exe) { return New-Detection $false $null }
            $r = Invoke-Capture $exe @('--version')
            return New-Detection $true (Get-VersionFromText $r.Out) $null $exe
        }
        Install = {
            param($tool)
            # Rustup's winget installer is per-user and needs no elevation.
            return Install-Winget (Get-WingetId $tool) $false
        }
    })

$ToolSpecs.Add(@{
        Name    = 'rust'
        Detect  = {
            param($tool)
            $rustc = Find-Exe @('rustc') @((Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\rustc.exe'))
            if (-not $rustc) { return New-Detection $false $null }
            # Run from the repo root so rust-toolchain.toml (once present) selects the pinned toolchain.
            Push-Location -LiteralPath $RepoRoot
            try {
                $r = Invoke-Capture $rustc @('-vV')
                $rustup = Get-Rustup
                $components = if ($rustup) { (Invoke-Capture $rustup @('component', 'list', '--installed')).Out } else { '' }
            }
            finally { Pop-Location }
            if ($r.Code -ne 0) { return New-Detection $false $null 'rustc -vV failed (no usable toolchain)' }
            $release = [regex]::Match($r.Out, '(?m)^release:\s*(\S+)')
            $hostLine = [regex]::Match($r.Out, '(?m)^host:\s*(\S+)')
            $version = if ($release.Success) { $release.Groups[1].Value } else { $null }
            $hostTriple = if ($hostLine.Success) { $hostLine.Groups[1].Value } else { '' }
            $problems = @()
            if ($hostTriple -ne $MsvcHost) { $problems += "host is '$hostTriple', expected $MsvcHost" }
            foreach ($c in @('rustfmt', 'clippy')) {
                if ($components -notmatch "(?m)^$c(-preview)?-") { $problems += "component $c missing" }
            }
            $problem = if ($problems.Count -gt 0) { $problems -join '; ' } else { $null }
            return New-Detection $true $version $problem "host $hostTriple"
        }
        Install = {
            param($tool)
            $rustup = Get-Rustup
            if (-not $rustup) { Write-Warning 'rustup is required to install the Rust toolchain'; return $false }
            $toolchain = "$($tool['min'])-$MsvcHost"
            $code = Invoke-Live $rustup @('toolchain', 'install', $toolchain, '--profile', 'minimal',
                '--component', 'rustfmt', '--component', 'clippy')
            if ($code -ne 0) { return $false }
            $default = Invoke-Capture $rustup @('default')
            if ($default.Code -ne 0 -or [string]::IsNullOrWhiteSpace($default.Out)) {
                # No default toolchain yet: make the pinned one the default.
                $code = Invoke-Live $rustup @('default', $toolchain)
            }
            else {
                Write-Info "  default toolchain left unchanged ($($default.Out.Trim())); rust-toolchain.toml selects $toolchain inside the repo"
            }
            Update-SessionPath
            return ($code -eq 0)
        }
    })

$ToolSpecs.Add(@{
        Name    = 'vs_buildtools'
        Detect  = {
            param($tool)
            $vswhere = Get-Vswhere
            if (-not $vswhere) { return New-Detection $false $null 'vswhere.exe not found' }
            $r = Invoke-Capture $vswhere @('-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
                '-latest', '-format', 'json', '-utf8')
            $instances = @()
            if ($r.Code -eq 0 -and $r.Out.Trim()) { $instances = @($r.Out | ConvertFrom-Json) }
            if ($instances.Count -eq 0) { return New-Detection $false $null 'no Visual Studio instance with the MSVC x64 tools' }
            $inst = $instances[0]
            $pf86 = [Environment]::GetFolderPath('ProgramFilesX86')
            $sdkLib = Join-Path -Path $pf86 -ChildPath 'Windows Kits\10\Lib'
            $sdk = @()
            if (Test-Path -LiteralPath $sdkLib) {
                $sdk = @(Get-ChildItem -LiteralPath $sdkLib -Directory -ErrorAction SilentlyContinue |
                    Where-Object { Test-Path -LiteralPath (Join-Path -Path $_.FullName -ChildPath 'um\x64\kernel32.lib') } |
                    Sort-Object -Property Name -Descending)
            }
            $problem = if ($sdk.Count -eq 0) { 'no Windows 10/11 SDK with x64 libraries found' } else { $null }
            $sdkName = if ($sdk.Count -gt 0) { $sdk[0].Name } else { 'none' }
            return New-Detection $true ([string]$inst.installationVersion) $problem "$($inst.displayName); SDK $sdkName"
        }
        Install = {
            param($tool)
            $override = '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
            return Install-Winget (Get-WingetId $tool) $true @('--override', $override)
        }
    })

$ToolSpecs.Add(@{
        Name    = 'git'
        Detect  = {
            param($tool)
            $exe = Find-Exe @('git.exe')
            if (-not $exe) { return New-Detection $false $null }
            $r = Invoke-Capture $exe @('--version')
            return New-Detection $true (Get-VersionFromText $r.Out) $null $exe
        }
        Install = { param($tool) return Install-Winget (Get-WingetId $tool) $true }
    })

$ToolSpecs.Add(@{
        Name    = 'gh'
        Detect  = {
            param($tool)
            $exe = Find-Exe @('gh.exe')
            if (-not $exe) { return New-Detection $false $null }
            $r = Invoke-Capture $exe @('--version')
            return New-Detection $true (Get-VersionFromText $r.Out) $null $exe
        }
        Install = { param($tool) return Install-Winget (Get-WingetId $tool) $true }
    })

$ToolSpecs.Add(@{
        Name    = 'python'
        Detect  = {
            param($tool)
            $py = Find-Exe @('py.exe') @((Join-Path -Path $env:WINDIR -ChildPath 'py.exe'),
                (Join-Path -Path $env:LOCALAPPDATA -ChildPath 'Programs\Python\Launcher\py.exe'))
            if (-not $py) { return New-Detection $false $null 'py launcher not found' }
            $r = Invoke-Capture $py @('-3.13', '--version')
            if ($r.Code -ne 0) { return New-Detection $false $null 'py -3.13 found no Python 3.13' }
            $exePath = (Invoke-Capture $py @('-3.13', '-c', 'import sys; print(sys.executable)')).Out.Trim()
            $problem = $null
            if ($exePath -match '\\WindowsApps\\') { $problem = "resolves to the Microsoft Store build ($exePath); python.org build required" }
            elseif ($exePath -match '\\uv\\python\\') { $problem = "resolves to a uv-managed build ($exePath); python.org build required" }
            return New-Detection $true (Get-VersionFromText $r.Out) $problem $exePath
        }
        Install = { param($tool) return Install-Winget (Get-WingetId $tool) $true }
    })

$ToolSpecs.Add(@{
        Name    = 'pwsh'
        Detect  = {
            param($tool)
            $exe = Get-Pwsh
            if (-not $exe) { return New-Detection $false $null }
            $r = Invoke-Capture $exe @('--version')
            return New-Detection $true (Get-VersionFromText $r.Out) $null $exe
        }
        Install = { param($tool) return Install-Winget (Get-WingetId $tool) $true }
    })

$ToolSpecs.Add(@{
        Name    = 'pester'
        Detect  = {
            param($tool)
            # Pester modules are per PowerShell edition; ask pwsh 7, which runs the tests.
            $pwsh = Get-Pwsh
            $versions = @()
            if ($pwsh) {
                $r = Invoke-Capture $pwsh @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
                    'Get-Module -ListAvailable -Name Pester | ForEach-Object { $_.Version.ToString() }')
                $versions = @($r.Out -split "`n" | Where-Object { $_.Trim() } | ForEach-Object { $_.Trim() })
            }
            else {
                $versions = @(Get-Module -ListAvailable -Name Pester | ForEach-Object { $_.Version.ToString() })
            }
            $v5 = @($versions | Where-Object { $_ -match '^5\.' } | Sort-Object -Property { [version]$_ } -Descending)
            if ($v5.Count -gt 0) { return New-Detection $true $v5[0] $null "available: $($versions -join ', ')" }
            if ($versions.Count -gt 0) {
                return New-Detection $false $null "no Pester 5.x (available: $($versions -join ', '))"
            }
            return New-Detection $false $null
        }
        Install = {
            param($tool)
            $pwsh = Get-Pwsh
            if (-not $pwsh) { Write-Warning 'pwsh 7 is required to install Pester for PowerShell 7'; return $false }
            # Pin to the 5.x line (tools.toml: the project uses Pester 5; PSGallery's latest is 6.x).
            # Prefer PSResourceGet (ships with pwsh 7.4+): PowerShellGet 2.x Install-Module can fail with
            # "Administrator rights are required" even with -Scope CurrentUser (seen with a OneDrive-
            # redirected Documents folder and the inbox Pester 3.4.0). Fall back to Install-Module.
            $min = [string]$tool['min']
            $script = @"
`$ErrorActionPreference = 'Stop'
if (Get-Command -Name Install-PSResource -ErrorAction SilentlyContinue) {
    Install-PSResource -Name Pester -Version '[$min,6.0)' -Repository PSGallery -Scope CurrentUser -TrustRepository -Reinstall
} else {
    Install-Module -Name Pester -MinimumVersion $min -MaximumVersion 5.999.999 -Repository PSGallery -Scope CurrentUser -Force -SkipPublisherCheck
}
"@
            $code = Invoke-Live $pwsh @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', $script)
            if ($code -ne 0) {
                # A common cause is Windows Defender Controlled Folder Access blocking pwsh.exe from
                # writing to the (often OneDrive-redirected) Documents\PowerShell\Modules folder.
                Write-UserStep ("Pester install failed. If Windows Security reports that '$pwsh' was blocked by " +
                    "Controlled Folder Access, open Windows Security > Virus & threat protection > Ransomware protection > " +
                    "Manage ransomware protection > Allow an app through Controlled folder access, add '$pwsh', then re-run: " +
                    "tools/install-devtools.ps1 -Only pester")
            }
            return ($code -eq 0)
        }
    })

$ToolSpecs.Add(@{
        Name    = 'cargo_deny'
        Detect  = {
            param($tool)
            $cargo = Get-Cargo
            if (-not $cargo) { return New-Detection $false $null 'cargo not found' }
            $r = Invoke-Capture $cargo @('deny', '--version')
            if ($r.Code -ne 0) { return New-Detection $false $null }
            return New-Detection $true (Get-VersionFromText $r.Out) $null $null
        }
        Install = {
            param($tool)
            $cargo = Get-Cargo
            if (-not $cargo) { Write-Warning 'cargo is required to install cargo-deny'; return $false }
            $code = Invoke-Live $cargo @('install', '--locked', 'cargo-deny')
            return ($code -eq 0)
        }
    })

# --------------------------------------------------------------- evaluate ---

function Get-ToolStatus([System.Collections.IDictionary]$Tool, $Detection) {
    if (-not $Detection.Found) { return 'missing' }
    if ($Detection.Problem) { return 'problem' }
    if (-not $Detection.Version) { return 'problem' }
    if ((Compare-ToolVersion $Detection.Version ([string]$Tool['min'])) -lt 0) { return 'below-min' }
    return 'ok'
}

function Invoke-Detection($Spec, [System.Collections.IDictionary]$Tool) {
    try { $d = & $Spec.Detect $Tool }
    catch { $d = New-Detection $false $null "detection error: $($_.Exception.Message)" }
    return [pscustomobject]@{
        Name      = $Spec.Name
        Status    = Get-ToolStatus $Tool $d
        Found     = $d.Version
        Min       = [string]$Tool['min']
        Note      = (@($d.Problem, $d.Detail) | Where-Object { $_ }) -join '; '
        Detection = $d
    }
}

function Write-Report([object[]]$Results, [string]$Title) {
    Write-Info ''
    Write-Info "== $Title =="
    $fmt = '{0,-14} {1,-10} {2,-14} {3,-12} {4}'
    Write-Info ($fmt -f 'tool', 'status', 'found', 'min', 'note')
    foreach ($r in $Results) {
        Write-Info ($fmt -f $r.Name, $r.Status, [string]$r.Found, $r.Min, $r.Note)
    }
}

# ------------------------------------------------------------- extensions ---

function Invoke-Extensions([bool]$DryRunMode) {
    if (-not (Test-Path -LiteralPath $ExtensionsPath)) { Write-Warning "$ExtensionsPath not found"; return }
    $wanted = @((Get-Content -LiteralPath $ExtensionsPath -Raw | ConvertFrom-Json).recommendations)
    $kiro = Find-Exe @('kiro.cmd') @((Join-Path -Path $env:LOCALAPPDATA -ChildPath 'Programs\Kiro\bin\kiro.cmd'))
    $recommendStep = ('In Kiro, open the Extensions view and accept ' +
        "'Install Workspace Recommended Extensions' (from .vscode/extensions.json): $($wanted -join ', ')")
    Write-Info ''
    Write-Info '== Kiro extensions =='
    if (-not $kiro) {
        Write-UserStep "kiro.cmd not found. $recommendStep"
        return
    }
    if ($DryRunMode) {
        # Dry run never launches kiro.cmd.
        Write-Info "  kiro.cmd: $kiro"
        Write-Info "  would run (each bounded to ${ExtensionTimeoutSeconds}s): kiro.cmd --help, kiro.cmd --list-extensions"
        foreach ($id in $wanted) { Write-Info "  would run if missing: kiro.cmd --install-extension $id" }
        Write-Info "  fallback if unsupported or timed out: USER STEP: $recommendStep"
        return
    }
    $help = Invoke-CmdBounded $kiro @('--help') $ExtensionTimeoutSeconds
    if ($null -eq $help -or $help.Out -notmatch '--install-extension') {
        $why = if ($null -eq $help) { "kiro.cmd --help timed out after ${ExtensionTimeoutSeconds}s" } else { 'kiro.cmd does not support --install-extension' }
        Write-UserStep "$why. $recommendStep"
        return
    }
    $list = Invoke-CmdBounded $kiro @('--list-extensions') $ExtensionTimeoutSeconds
    if ($null -eq $list) {
        Write-UserStep "kiro.cmd --list-extensions timed out after ${ExtensionTimeoutSeconds}s. $recommendStep"
        return
    }
    $installed = @($list.Out -split "`r?`n" |
        Where-Object { $_.Trim() } | ForEach-Object { $_.Trim().ToLowerInvariant() })
    foreach ($id in $wanted) {
        if ($installed -contains $id.ToLowerInvariant()) { Write-Info "  ok        $id"; continue }
        Write-Info "  > kiro.cmd --install-extension $id"
        $r = Invoke-CmdBounded $kiro @('--install-extension', $id) $ExtensionTimeoutSeconds
        if ($null -eq $r) {
            Write-UserStep "kiro.cmd --install-extension $id timed out. Install $id from the Kiro Extensions view (Open VSX)"
        }
        elseif ($r.Code -ne 0) {
            Write-UserStep "kiro.cmd --install-extension $id exited $($r.Code). Install $id from the Kiro Extensions view (Open VSX)"
        }
        else { Write-Info "  installed $id" }
    }
}

# ------------------------------------------------------------------- main ---

try { $inventory = Read-ToolsInventory -Path $TomlPath }
catch { [Console]::Error.WriteLine("cannot read ${TomlPath}: $($_.Exception.Message)"); Exit-Script 2 }

Write-Info "install-devtools $(Get-Date -Format s) DryRun=$([bool]$DryRun) log=$LogPath"
Update-SessionPath

$specs = @($ToolSpecs)
if ($Only) {
    # `pwsh -File ... -Only a,b` passes "a,b" as one string; accept both forms.
    $Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    $unknown = @($Only | Where-Object { $n = $_; -not ($specs | Where-Object { $_.Name -eq $n }) })
    if ($unknown.Count -gt 0) { [Console]::Error.WriteLine("unknown tool(s): $($unknown -join ', ')"); Exit-Script 2 }
    $specs = @($specs | Where-Object { $Only -contains $_.Name })
}
foreach ($s in $specs) {
    if (-not $inventory.Contains("tool.$($s.Name)")) {
        [Console]::Error.WriteLine("tools.toml has no [tool.$($s.Name)] table"); Exit-Script 2
    }
}

$results = @(foreach ($s in $specs) { Invoke-Detection $s $inventory["tool.$($s.Name)"] })
Write-Report $results ($(if ($DryRun) { 'Detected (dry run: nothing will be installed or written)' } else { 'Detected' }))

$managed = @($ToolSpecs | ForEach-Object { $_.Name })
$unmanaged = @($inventory.Keys | Where-Object { ([string]$_).StartsWith('tool.') } |
    ForEach-Object { ([string]$_).Substring(5) } | Where-Object { $managed -notcontains $_ })
if ($unmanaged.Count -gt 0) { Write-Info "Not handled by this installer yet: $($unmanaged -join ', ')" }

if ($DryRun) {
    foreach ($r in $results | Where-Object { $_.Status -ne 'ok' }) {
        Write-Info "would install or fix: $($r.Name) ($($r.Status))"
    }
    if (-not $SkipExtensions) { Invoke-Extensions $true }
    Exit-Script 0
}

$attempted = $false
foreach ($s in $specs) {
    $r = $results | Where-Object { $_.Name -eq $s.Name }
    if ($r.Status -eq 'ok') { continue }
    Write-Info ''
    Write-Info "== Installing $($s.Name) ($($r.Status)) =="
    $attempted = $true
    $ok = $false
    try { $ok = & $s.Install $inventory["tool.$($s.Name)"] }
    catch { Write-Warning "install of $($s.Name) failed: $($_.Exception.Message)" }
    if (-not $ok) { Write-Warning "install step for $($s.Name) did not succeed" }
}

if ($attempted) {
    Update-SessionPath
    $results = @(foreach ($s in $specs) { Invoke-Detection $s $inventory["tool.$($s.Name)"] })
    Write-Report $results 'After install'
}

# Record every detected (installed) version, even one below min, so tools.toml
# matches the machine (Req 2.3); then regenerate docs/tools.md.
foreach ($r in $results) {
    if ($r.Found) {
        Set-ToolRecordedVersion -Path $TomlPath -Tool $r.Name -Version $r.Found
    }
}
[void](Update-ToolsMarkdown -TomlPath $TomlPath -OutPath $DocsPath)
Write-Info "Recorded versions in $TomlPath and regenerated $DocsPath"

if (-not $SkipExtensions) { Invoke-Extensions $false }

$failing = @($results | Where-Object { $_.Status -ne 'ok' })
if ($failing.Count -gt 0) {
    [Console]::Error.WriteLine("still failing: $(($failing | ForEach-Object { "$($_.Name) ($($_.Status))" }) -join ', ')")
    Exit-Script 1
}
Exit-Script 0
