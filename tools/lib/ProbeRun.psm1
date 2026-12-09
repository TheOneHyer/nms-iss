#Requires -Version 7
<#
.SYNOPSIS
    Reusable implementation of the diagnosis-probes Probe_Runner.

.DESCRIPTION
    Runs the Requirement 10 preconditions in order, writes a Probe_Session
    directory only after they all pass, and prepares the pyMHF stubs. It never
    launches NMS, pyMHF, or the Companion: the user receives the exact command
    as a USER STEP and the optional Companion command as an OPTIONAL USER STEP.

    Every external result is obtained through an injectable scriptblock:
      -DoctorScript        returns the doctor exit/result and may write the
                           doctor JSON and local TOML paths in its context.
      -SigscanScript       returns the signature-scanner exit/result.
      -ProcessListScript   returns the running process objects or names.
      -BackupScript        returns the backup exit/result and backup directory.

    The default callbacks invoke the real repository tools. Tests can replace
    all four callbacks and point every path at TestDrive:.

    Exported functions:
      Invoke-ProbeRun                  run all gates and prepare a session
      New-ProbeRunSession              write session.json and mods stubs
      Get-ProbeRunSessionEligibility   build the Python eligibility table
      Read-ProbeRunSignatureCatalog    read nmspy_internal and patterns
      Get-ProbeTopicClassName          find the topic class a stub subclasses
      New-ProbeRunSessionId            allocate a UTC timestamp + 4 hex id
      ConvertTo-ProbeRunPythonLiteral  quote a path for a generated stub
      ConvertTo-ProbeRunTomlString     quote a path as a TOML string
      New-ProbeRunPymhfConfig          build mods/pymhf.toml content
      Get-ProbeRunPymhfCommand         build the USER STEP command
      New-ProbeRunGameLaunchSpec       build the machine-readable launch spec
#>

Set-StrictMode -Version Latest

# Fallback identity for the hooks nmspy itself installs. The authoritative
# source is the nmspy_internal field in the signature catalog; this list keeps
# a synthetic/partial catalog from hiding an internal hook's gate.
$script:KnownNmspyInternalIds = @(
    'nmspy.cTkFSM.StateChange',
    'nmspy.cTkFSMState.StateChange',
    'nmspy.cGcApplication.Update',
    'nmspy.cGcTextChatInput.ParseTextForCommands',
    'nmspy.cGcTextChatManager.Say'
)

# Reuse the tested doctor-written local.toml reader and its path semantics.
Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'ProbeEnv.psm1') -Force

function Write-ProbeRunMessage([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
}

function Write-ProbeRunError([string]$Message) {
    [Console]::Error.WriteLine($Message)
}

function Write-ProbeRunJsonLine {
    <# Writes one compact machine-readable runner line to stdout. #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][object]$Payload)

    $json = $Payload | ConvertTo-Json -Depth 20 -Compress
    [Console]::Out.WriteLine('ISS-PROBE-RUN-JSON ' + $json)
}

function Get-ProbeRunProperty {
    <# Returns the first present property (or dictionary key) from an object. #>
    [CmdletBinding()]
    param(
        [AllowNull()][object]$InputObject,
        [Parameter(Mandatory)][string[]]$Name
    )

    if ($null -eq $InputObject) { return $null }
    foreach ($key in $Name) {
        if ($InputObject -is [System.Collections.IDictionary]) {
            if ($InputObject.Contains($key)) { return $InputObject[$key] }
            continue
        }
        $property = $InputObject.PSObject.Properties[$key]
        if ($null -ne $property) { return $property.Value }
    }
    return $null
}

function Resolve-ProbeRunPath {
    <#
    .SYNOPSIS
        Resolves an absolute normalized path, anchoring relative values at BasePath.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Path,
        [Parameter(Mandatory)][string]$BasePath,
        [string]$Name = 'path'
    )

    if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Name is empty" }
    $value = $Path.Trim()
    if ($value.Length -ge 2) {
        $first = $value[0]
        $last = $value[$value.Length - 1]
        if (($first -eq '"' -and $last -eq '"') -or ($first -eq "'" -and $last -eq "'")) {
            $value = $value.Substring(1, $value.Length - 2)
        }
    }
    if ([string]::IsNullOrWhiteSpace($value)) { throw "$Name is empty" }
    if (-not [IO.Path]::IsPathRooted($value)) {
        $value = Join-Path -Path $BasePath -ChildPath $value
    }
    $full = [IO.Path]::GetFullPath($value).Replace('/', '\')
    $trimmed = $full.TrimEnd('\')
    if ($trimmed -match '^[A-Za-z]:$') { return $trimmed + '\' }
    if ($trimmed.Length -eq 0) { return $full }
    return $trimmed
}

function Test-ProbeRunPathWithin {
    <# Segment-aware case-insensitive containment test. #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Child,
        [Parameter(Mandatory)][string]$Parent,
        [Parameter(Mandatory)][string]$BasePath
    )

    $childFull = Resolve-ProbeRunPath -Path $Child -BasePath $BasePath -Name 'child path'
    $parentFull = Resolve-ProbeRunPath -Path $Parent -BasePath $BasePath -Name 'parent path'
    if ($childFull.Equals($parentFull, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    $prefix = $parentFull
    if (-not $prefix.EndsWith('\')) { $prefix += '\' }
    return $childFull.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
}

function Test-ProbeRunProtectedWritePath {
    <#
    .SYNOPSIS
        Rejects session output in the game, saves, or save-backup trees.
    .DESCRIPTION
        Name-pattern checks keep relocated copies protected even when
        local.toml is stale. The explicit roots come from the doctor.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$BasePath,
        [AllowNull()][string]$GameDirectory,
        [AllowNull()][string]$SavesDirectory
    )

    $fullPath = Resolve-ProbeRunPath -Path $Path -BasePath $BasePath -Name 'output folder'
    foreach ($root in @($GameDirectory, $SavesDirectory)) {
        if ([string]::IsNullOrWhiteSpace($root)) { continue }
        if (Test-ProbeRunPathWithin -Child $fullPath -Parent $root -BasePath $BasePath) {
            return "output folder '$fullPath' is inside protected folder '$root'"
        }
    }
    if ($fullPath -match "(?i)(^|\\)No Man's Sky(?:\\|$)") {
        return "output folder '$fullPath' is in the game folder"
    }
    if ($fullPath -match '(?i)(^|\\)NMS-Save-Backups(?:\\|$)') {
        return "output folder '$fullPath' is in the save-backup folder"
    }
    return $null
}

function Get-ProbeRunExitCode {
    <# Normalizes the ExitCode returned by an injected external-result scriptblock. #>
    [CmdletBinding()]
    param([AllowNull()][object]$Result)

    if ($null -eq $Result) { return 0 }
    if ($Result -is [bool]) {
        if ($Result) { return 0 } else { return 1 }
    }
    if ($Result -is [int] -or $Result -is [long] -or $Result -is [byte]) {
        return [int]$Result
    }
    if ($Result -is [string]) {
        $parsed = 0
        if ([int]::TryParse($Result, [ref]$parsed)) { return $parsed }
        return 0
    }
    $value = Get-ProbeRunProperty -InputObject $Result -Name @('ExitCode', 'exitCode', 'Code')
    if ($null -eq $value) {
        $success = Get-ProbeRunProperty -InputObject $Result -Name @('Success')
        if ($success -is [bool]) {
            if ($success) { return 0 } else { return 1 }
        }
        return 0
    }
    if ($value -is [bool]) {
        if ($value) { return 0 } else { return 1 }
    }
    $code = 0
    if ([int]::TryParse([string]$value, [ref]$code)) { return $code }
    return 1
}

function Get-ProbeRunLastOutput {
    <#
    .SYNOPSIS
        Invokes a scriptblock with a context and returns its last pipeline item.
    .DESCRIPTION
        Scriptblocks may write progress. Returning only the final item lets the
        test/default callback place a result object last without special
        serialization rules.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][scriptblock]$ScriptBlock,
        [AllowNull()][object]$Context
    )

    $output = @(& $ScriptBlock $Context)
    if ($output.Count -eq 0) { return $null }
    return $output[$output.Count - 1]
}

function Get-ProbeRunProcessResult {
    <#
    .SYNOPSIS
        Runs a native process without a shell, with a hard timeout.
    .DESCRIPTION
        Output is drained concurrently so a process that fills either pipe
        cannot block. With -StreamOutput each line is printed as it arrives,
        which keeps the long save backup observable.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [string[]]$ArgumentList = @(),
        [Parameter(Mandatory)][string]$WorkingDirectory,
        [ValidateRange(1, 3600)][int]$TimeoutSeconds = 300,
        [string]$Description = 'process',
        [switch]$StreamOutput
    )

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    foreach ($argument in $ArgumentList) { [void]$psi.ArgumentList.Add([string]$argument) }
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

    $stdout = [Collections.Generic.List[string]]::new()
    $stderr = [Collections.Generic.List[string]]::new()
    $stopwatch = [Diagnostics.Stopwatch]::StartNew()
    $timedOut = $false
    $stdoutDone = $false
    $stderrDone = $false
    $stdoutTask = $process.StandardOutput.ReadLineAsync()
    $stderrTask = $process.StandardError.ReadLineAsync()

    $recordLine = {
        param([AllowNull()][string]$Line, [bool]$IsError)
        if ($null -eq $Line) { return $false }
        if ($IsError) {
            $stderr.Add($Line)
            if ($StreamOutput) { [Console]::Error.WriteLine($Line) }
        }
        else {
            $stdout.Add($Line)
            if ($StreamOutput) { [Console]::Out.WriteLine($Line) }
        }
        return $true
    }

    try {
        while ($true) {
            if (-not $stdoutDone -and $stdoutTask.IsCompleted) {
                $line = $stdoutTask.GetAwaiter().GetResult()
                if ($null -eq $line) { $stdoutDone = $true }
                else {
                    [void](& $recordLine $line $false)
                    $stdoutTask = $process.StandardOutput.ReadLineAsync()
                }
            }
            if (-not $stderrDone -and $stderrTask.IsCompleted) {
                $line = $stderrTask.GetAwaiter().GetResult()
                if ($null -eq $line) { $stderrDone = $true }
                else {
                    [void](& $recordLine $line $true)
                    $stderrTask = $process.StandardError.ReadLineAsync()
                }
            }

            if ($process.HasExited -and $stdoutDone -and $stderrDone) { break }
            if (-not $timedOut -and $stopwatch.Elapsed.TotalSeconds -ge $TimeoutSeconds) {
                $timedOut = $true
                try { $process.Kill($true) } catch { $null = $_ }
                try { $process.WaitForExit(5000) } catch { $null = $_ }
            }
            if ($timedOut -and $process.HasExited -and $stdoutDone -and $stderrDone) { break }
            if ($process.HasExited -and $stopwatch.Elapsed.TotalSeconds -ge ($TimeoutSeconds + 5)) {
                # Do not wait forever for a detached child holding a pipe.
                break
            }
            Start-Sleep -Milliseconds 50
        }
        if (-not $process.HasExited) {
            try { $process.WaitForExit(5000) } catch { $null = $_ }
        }
        $exitCode = if ($timedOut) { 124 } elseif ($process.HasExited) { [int]$process.ExitCode } else { -1 }
    }
    finally {
        $stopwatch.Stop()
        $process.Dispose()
    }

    $outText = ($stdout -join [Environment]::NewLine)
    $errText = ($stderr -join [Environment]::NewLine)
    $combined = (@($outText.TrimEnd(), $errText.TrimEnd()) | Where-Object { $_ }) -join "`n"
    return [pscustomobject]@{
        ExitCode = $exitCode
        Stdout   = $outText
        Stderr   = $errText
        Output   = $combined
        TimedOut = [bool]$timedOut
    }
}

function Get-ProbeRunCargo {
    $command = Get-Command -Name 'cargo' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $command) { return $command.Source }
    $fallback = Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $fallback -PathType Leaf) { return $fallback }
    throw "cargo not found on PATH or at '$fallback'; run tools/install-devtools.ps1"
}

function Get-ProbeRunPwsh {
    $self = (Get-Process -Id $PID).Path
    if (-not [string]::IsNullOrWhiteSpace($self)) { return $self }
    return 'C:\Program Files\PowerShell\7\pwsh.exe'
}

function New-ProbeRunDoctorCallback {
    <#
    .SYNOPSIS
        Default doctor callback: cargo run -p iss-tools -- doctor.
    #>
    {
        param($Context)
        $cargo = Get-ProbeRunCargo
        $arguments = @(
            'run', '-q', '-p', 'iss-tools', '--', 'doctor',
            '--json', [string]$Context.DoctorReportPath,
            '--local', [string]$Context.LocalConfigPath
        )
        $result = Get-ProbeRunProcessResult -FilePath $cargo -ArgumentList $arguments `
            -WorkingDirectory $Context.RepoRoot -TimeoutSeconds 300 -Description 'iss-tools doctor'
        [pscustomobject]@{
            ExitCode          = $result.ExitCode
            TimedOut          = $result.TimedOut
            Output            = $result.Output
            LocalConfigPath   = $Context.LocalConfigPath
            DoctorReportPath  = $Context.DoctorReportPath
        }
    }
}

function New-ProbeRunSigscanCallback {
    <#
    .SYNOPSIS
        Default signature-scanner callback: cargo run -p iss-tools -- sigscan.
    #>
    {
        param($Context)
        $cargo = Get-ProbeRunCargo
        $arguments = @(
            'run', '-q', '-p', 'iss-tools', '--', 'sigscan',
            '--signatures', [string]$Context.SignatureCatalogPath,
            '--ownership', [string]$Context.OwnershipCatalogPath,
            '--out', [string]$Context.ScanReportPath
        )
        if (-not [string]::IsNullOrWhiteSpace([string]$Context.ExePath)) {
            $arguments += @('--exe', [string]$Context.ExePath)
        }
        $result = Get-ProbeRunProcessResult -FilePath $cargo -ArgumentList $arguments `
            -WorkingDirectory $Context.RepoRoot -TimeoutSeconds 300 -Description 'iss-tools sigscan'
        [pscustomobject]@{
            ExitCode      = $result.ExitCode
            TimedOut      = $result.TimedOut
            Output        = $result.Output
            ScanReportPath = $Context.ScanReportPath
        }
    }
}

function New-ProbeRunProcessListCallback {
    <# Default process-list callback: return processes whose name is NMS. #>
    {
        param($Context)
        @(Get-Process -Name 'NMS' -ErrorAction SilentlyContinue)
    }
}

function Get-ProbeRunBackupDirectoryFromOutput([string]$Output) {
    if ([string]::IsNullOrWhiteSpace($Output)) { return $null }
    foreach ($line in ($Output -split "\r?\n")) {
        # The backup script prints: Backup complete: '<dir>' (N file(s)); ...
        $match = [regex]::Match($line, "^Backup complete: '(?<dir>.*)' \(\d+ file\(s\)\); all SHA-256 hashes matched\.\s*$")
        if ($match.Success) { return $match.Groups['dir'].Value }
    }
    return $null
}

function New-ProbeRunBackupCallback {
    <#
    .SYNOPSIS
        Default backup callback: run tools/backup-saves.ps1 as a child pwsh.
    #>
    {
        param($Context)
        $pwsh = Get-ProbeRunPwsh
        $arguments = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', [string]$Context.BackupScriptPath
        )
        if (-not [string]::IsNullOrWhiteSpace([string]$Context.SavesDirectory)) {
            $arguments += @('-SavesRoot', [string]$Context.SavesDirectory)
        }
        if (-not [string]::IsNullOrWhiteSpace([string]$Context.BackupRoot)) {
            $arguments += @('-BackupRoot', [string]$Context.BackupRoot)
        }
        $result = Get-ProbeRunProcessResult -FilePath $pwsh -ArgumentList $arguments `
            -WorkingDirectory $Context.RepoRoot -TimeoutSeconds 1800 `
            -Description 'backup-saves' -StreamOutput
        $directory = Get-ProbeRunBackupDirectoryFromOutput -Output $result.Output
        [pscustomobject]@{
            ExitCode        = $result.ExitCode
            TimedOut        = $result.TimedOut
            Output          = $result.Output
            BackupDirectory = $directory
        }
    }
}

function Read-ProbeRunJson {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Description
    )

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "$Description not found: '$Path'"
    }
    try { return ([IO.File]::ReadAllText($Path) | ConvertFrom-Json -ErrorAction Stop) }
    catch { throw "cannot read $Description '$Path': $($_.Exception.Message)" }
}

function ConvertTo-ProbeRunLocalState {
    <# Normalizes either .iss/local.toml or a directly injected local object. #>
    [CmdletBinding()]
    param(
        [AllowNull()][object]$LocalObject,
        [Parameter(Mandatory)][string]$LocalPath
    )

    if ($null -ne $LocalObject) {
        $exists = Get-ProbeRunProperty -InputObject $LocalObject -Name @('Exists')
        if ($exists -eq $false) { return $LocalObject }
        $build = Get-ProbeRunProperty -InputObject $LocalObject -Name @('GameBuild', 'game_build')
        $game = Get-ProbeRunProperty -InputObject $LocalObject -Name @('GameDirectory', 'game_dir')
        $saves = Get-ProbeRunProperty -InputObject $LocalObject -Name @('SavesDirectory', 'saves_dir')
        return [pscustomobject]@{
            Exists         = $true
            GameBuild      = if ($null -eq $build) { $null } else { [string]$build }
            GameDirectory  = if ($null -eq $game) { $null } else { [string]$game }
            SavesDirectory = if ($null -eq $saves) { $null } else { [string]$saves }
        }
    }

    return Get-ProbeLocalConfig -Path $LocalPath
}

function Get-ProbeRunDoctorState {
    <#
    .SYNOPSIS
        Runs the doctor callback and reads the Game_Build from Local_Config.
    .DESCRIPTION
        A callback may return a result object with LocalConfigPath and/or
        DoctorReportPath. Direct LocalConfig and DoctorReport objects are also
        accepted for Pester fixtures.
    #>
    [CmdletBinding()]
    param(
        [AllowNull()][scriptblock]$DoctorScript,
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string]$LocalConfigPath,
        [Parameter(Mandatory)][string]$DoctorReportPath,
        [Parameter(Mandatory)][string]$ProbesRoot,
        [Parameter(Mandatory)][string]$ProbeOutputRoot
    )

    if ($null -eq $DoctorScript) { $DoctorScript = New-ProbeRunDoctorCallback }
    $context = [pscustomobject]@{
        RepoRoot         = $RepoRoot
        LocalConfigPath  = $LocalConfigPath
        DoctorReportPath = $DoctorReportPath
        ProbesRoot       = $ProbesRoot
        ProbeOutputRoot  = $ProbeOutputRoot
    }
    $result = Get-ProbeRunLastOutput -ScriptBlock $DoctorScript -Context $context
    $exitCode = Get-ProbeRunExitCode -Result $result
    $output = Get-ProbeRunProperty -InputObject $result -Name @('Output', 'Stdout')
    if (-not [string]::IsNullOrWhiteSpace([string]$output)) {
        Write-ProbeRunMessage ([string]$output)
    }
    if ($exitCode -ne 0) {
        return [pscustomobject]@{
            Success = $false
            Reason  = "doctor failed with exit code $exitCode"
            ExitCode = $exitCode
        }
    }

    $localPath = [string](Get-ProbeRunProperty -InputObject $result -Name @('LocalConfigPath', 'LocalPath'))
    if ([string]::IsNullOrWhiteSpace($localPath)) { $localPath = $LocalConfigPath }
    $reportPath = [string](Get-ProbeRunProperty -InputObject $result -Name @('DoctorReportPath', 'ReportPath', 'JsonPath'))
    if ([string]::IsNullOrWhiteSpace($reportPath)) { $reportPath = $DoctorReportPath }

    $localObject = Get-ProbeRunProperty -InputObject $result -Name @('LocalConfig', 'Local')
    $reportObject = Get-ProbeRunProperty -InputObject $result -Name @('DoctorReport', 'Report', 'Json')
    if ($null -eq $reportObject -and $null -ne $result -and $null -ne (Get-ProbeRunProperty -InputObject $result -Name @('game')) -and $null -ne (Get-ProbeRunProperty -InputObject $result -Name @('nmspy'))) {
        $reportObject = $result
    }

    try {
        $local = ConvertTo-ProbeRunLocalState -LocalObject $localObject -LocalPath $localPath
        if ($null -eq $reportObject) {
            $reportObject = Read-ProbeRunJson -Path $reportPath -Description 'doctor report'
        }
    }
    catch {
        return [pscustomobject]@{
            Success = $false
            Reason  = $_.Exception.Message
            ExitCode = 1
        }
    }

    $build = [string]$local.GameBuild
    if ([string]::IsNullOrWhiteSpace($build) -or $build -ieq 'Unknown' -or $build -notmatch '^\d+$') {
        $shown = if ([string]::IsNullOrWhiteSpace($build)) { 'Unknown' } else { $build }
        return [pscustomobject]@{
            Success   = $false
            Reason    = "Game_Build is $shown; the doctor must establish a numeric build before a Probe_Session can start"
            ExitCode  = 1
            GameBuild = $shown
            Local     = $local
            Report    = $reportObject
        }
    }

    $gameDirectory = [string]$local.GameDirectory
    if ([string]::IsNullOrWhiteSpace($gameDirectory)) {
        $gameDirectory = [string](Get-ProbeRunProperty -InputObject (Get-ProbeRunProperty -InputObject $reportObject -Name @('game')) -Name @('dir'))
    }
    $savesDirectory = [string]$local.SavesDirectory

    $nmsrs = Get-ProbeRunProperty -InputObject $reportObject -Name @('nmsrs')
    $conflicts = Get-ProbeRunProperty -InputObject $reportObject -Name @('conflicts')
    $nmspy = Get-ProbeRunProperty -InputObject $reportObject -Name @('nmspy')

    $nmsrsInstalled = (Get-ProbeRunProperty -InputObject $nmsrs -Name @('installed')) -eq $true
    $loaderFile = [string](Get-ProbeRunProperty -InputObject $nmsrs -Name @('loader_file', 'LoaderFile'))
    $winhttp = (Get-ProbeRunProperty -InputObject $conflicts -Name @('winhttp_dll', 'winhttp')) -eq $true
    $asiLoader = (Get-ProbeRunProperty -InputObject $conflicts -Name @('asi_loader', 'asi')) -eq $true

    $nmspyVersion = [string](Get-ProbeRunProperty -InputObject $nmspy -Name @('installed', 'Installed', 'version'))
    if ([string]::IsNullOrWhiteSpace($nmspyVersion)) { $nmspyVersion = 'Unknown' }
    $matchesValue = Get-ProbeRunProperty -InputObject $nmspy -Name @('matches_build', 'MatchesBuild')
    if ($matchesValue -is [bool]) {
        $buildMismatch = -not $matchesValue
    }
    else {
        $normalizedNmspy = if ($nmspyVersion -match '^(?<build>\d+)(?:\.0)+$') { $Matches.build } else { $nmspyVersion }
        $buildMismatch = ($normalizedNmspy -ne $build)
    }

    return [pscustomobject]@{
        Success        = $true
        ExitCode       = 0
        GameBuild      = $build
        GameDirectory  = $gameDirectory
        SavesDirectory = $savesDirectory
        NmsrsInstalled = $nmsrsInstalled
        LoaderFile     = $loaderFile
        WinhttpDll     = $winhttp
        AsiLoader      = $asiLoader
        NmspyVersion   = $nmspyVersion
        BuildMismatch  = [bool]$buildMismatch
        LocalPath      = $localPath
        ReportPath     = $reportPath
        Report         = $reportObject
        Local          = $local
    }
}

function Get-ProbeRunAsiLoaderName {
    <#
    .SYNOPSIS
        Best-effort read-only name of the ASI loader the doctor detected.
    .DESCRIPTION
        doctor.json records only a boolean for ASI conflicts. To name the
        blocking file, inspect .dll/.asi files for the same exported marker
        the doctor uses. If no marker can be found, fall back to a candidate
        name, or the Binaries folder.
    #>
    [CmdletBinding()]
    param([AllowNull()][string]$GameDirectory)

    if ([string]::IsNullOrWhiteSpace($GameDirectory)) { return 'ASI loader (doctor.json)' }
    $binaries = Join-Path -Path $GameDirectory -ChildPath 'Binaries'
    if (-not (Test-Path -LiteralPath $binaries -PathType Container)) {
        return "ASI loader in '$binaries'"
    }
    $candidates = @(Get-ChildItem -LiteralPath $binaries -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Extension -ieq '.dll' -or $_.Extension -ieq '.asi' })
    $marker = [Text.Encoding]::ASCII.GetBytes('IsUltimateASILoader')
    foreach ($candidate in $candidates) {
        try {
            $bytes = [IO.File]::ReadAllBytes($candidate.FullName)
            $found = $false
            if ($bytes.Length -ge $marker.Length) {
                for ($i = 0; $i -le $bytes.Length - $marker.Length; $i++) {
                    if ($bytes[$i] -ne $marker[0]) { continue }
                    $matched = $true
                    for ($j = 1; $j -lt $marker.Length; $j++) {
                        if ($bytes[$i + $j] -ne $marker[$j]) { $matched = $false; break }
                    }
                    if ($matched) { $found = $true; break }
                }
            }
            if ($found) { return $candidate.Name }
        }
        catch { $null = $_ }
    }
    if ($candidates.Count -gt 0) { return $candidates[0].Name }
    return "ASI loader in '$binaries'"
}

function Read-ProbeRunSignatureCatalog {
    <#
    .SYNOPSIS
        Reads id, pattern, and nmspy_internal from signatures.toml.
    .DESCRIPTION
        The scanner report intentionally records only resolution results. The
        Python HookRegistry also needs each catalog pattern, so the runner
        joins the report with these fields. This is deliberately a small
        top-level [[entry]] reader for the fields the session uses, not a
        general TOML parser.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "signature catalog not found: '$Path'"
    }
    $entries = [ordered]@{}
    $current = $null
    $flush = {
        if ($null -eq $current) { return }
        $id = [string]$current.Id
        if (-not [string]::IsNullOrWhiteSpace($id)) {
            $entries[$id] = [pscustomobject]@{
                Id            = $id
                Pattern       = [string]$current.Pattern
                NmspyInternal = [bool]$current.NmspyInternal
            }
        }
    }

    $lineNo = 0
    foreach ($line in ([IO.File]::ReadAllLines($Path))) {
        $lineNo++
        if ($line -match '^\s*\[\[entry\]\]\s*(?:#.*)?$') {
            & $flush
            $current = @{ Id = ''; Pattern = ''; NmspyInternal = $false }
            continue
        }
        if ($null -eq $current) { continue }

        if ($line -match '^\s*id\s*=\s*"((?:\\.|[^"\\])*)"\s*(?:#.*)?$') {
            $current.Id = $Matches[1].Replace('\\"', '"').Replace('\\\\', '\')
            continue
        }
        if ($line -match '^\s*pattern\s*=\s*"((?:\\.|[^"\\])*)"\s*(?:#.*)?$') {
            $current.Pattern = $Matches[1].Replace('\\"', '"').Replace('\\\\', '\')
            continue
        }
        if ($line -match '^\s*nmspy_internal\s*=\s*(?<value>true|false)\s*(?:#.*)?$') {
            $current.NmspyInternal = ($Matches.value -eq 'true')
            continue
        }
    }
    & $flush
    return $entries
}

function Test-ProbeRunTargetRva([AllowNull()][object]$Value) {
    if ($null -eq $Value) { return $false }
    $text = [string]$Value
    return $text -match '^0x[0-9A-Fa-f]+$'
}

function Get-ProbeRunSessionEligibility {
    <#
    .SYNOPSIS
        Joins Scan_Report results with catalog patterns and overlap findings.
    .DESCRIPTION
        The Python HookRegistry expects each eligibility entry to contain
        status, target_valid, pattern, and overlaps. Every catalog entry is
        represented; an internal entry missing from the report is marked
        missing so the pre-session gate cannot be bypassed.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][AllowNull()][object]$ScanReport,
        [Parameter(Mandatory)][System.Collections.IDictionary]$Catalog,
        [AllowNull()][object[]]$ReportEntries
    )

    if ($null -eq $ReportEntries) {
        $ReportEntries = @((Get-ProbeRunProperty -InputObject $ScanReport -Name @('signatures')))
        if ($ReportEntries.Count -eq 1 -and $ReportEntries[0] -is [System.Array]) {
            $ReportEntries = @($ReportEntries[0])
        }
    }

    $reportById = @{}
    foreach ($entry in @($ReportEntries)) {
        if ($null -eq $entry) { continue }
        $id = [string](Get-ProbeRunProperty -InputObject $entry -Name @('id'))
        if (-not [string]::IsNullOrWhiteSpace($id)) { $reportById[$id] = $entry }
    }

    $overlaps = @((Get-ProbeRunProperty -InputObject $ScanReport -Name @('overlaps')))
    if ($overlaps.Count -eq 1 -and $overlaps[0] -is [System.Array]) { $overlaps = @($overlaps[0]) }

    $ids = [Collections.Generic.List[string]]::new()
    foreach ($id in $Catalog.Keys) {
        if (-not $ids.Contains([string]$id)) { $ids.Add([string]$id) }
    }
    foreach ($id in $reportById.Keys) {
        if (-not $ids.Contains([string]$id)) { $ids.Add([string]$id) }
    }

    $eligibility = [ordered]@{}
    foreach ($id in $ids) {
        $catalogEntry = $null
        if ($Catalog.Contains($id)) { $catalogEntry = $Catalog[$id] }
        $reportEntry = if ($reportById.ContainsKey($id)) { $reportById[$id] } else { $null }

        $status = if ($null -eq $reportEntry) {
            'missing'
        }
        else {
            [string](Get-ProbeRunProperty -InputObject $reportEntry -Name @('status'))
        }
        if ([string]::IsNullOrWhiteSpace($status)) { $status = 'missing' }

        $targetRva = Get-ProbeRunProperty -InputObject $reportEntry -Name @('target_rva', 'targetRva')
        $targetValid = ($status -eq 'unique' -and (Test-ProbeRunTargetRva -Value $targetRva))
        $pattern = if ($null -ne $catalogEntry) {
            [string]$catalogEntry.Pattern
        }
        else {
            [string](Get-ProbeRunProperty -InputObject $reportEntry -Name @('pattern'))
        }
        $reportInternal = Get-ProbeRunProperty -InputObject $reportEntry -Name @('nmspy_internal', 'NmspyInternal')
        $nmspyInternal = ($null -ne $catalogEntry -and $catalogEntry.NmspyInternal -eq $true) -or
            ($reportInternal -eq $true) -or
            ($script:KnownNmspyInternalIds -contains $id -and $status -ne 'missing' -and $null -eq $catalogEntry)

        $entryOverlaps = [Collections.Generic.List[object]]::new()
        foreach ($overlap in @($overlaps)) {
            if ($null -eq $overlap) { continue }
            if ([string](Get-ProbeRunProperty -InputObject $overlap -Name @('signature')) -ne $id) { continue }
            $entryOverlaps.Add([ordered]@{
                owner  = [string](Get-ProbeRunProperty -InputObject $overlap -Name @('owner'))
                name   = [string](Get-ProbeRunProperty -InputObject $overlap -Name @('name'))
                reason = [string](Get-ProbeRunProperty -InputObject $overlap -Name @('reason'))
            })
        }

        $eligibility[$id] = [ordered]@{
            status         = $status
            target_valid   = [bool]$targetValid
            pattern        = $pattern
            nmspy_internal = [bool]$nmspyInternal
            overlaps       = @($entryOverlaps)
        }
    }
    return $eligibility
}

function Test-ProbeRunNmsProcess {
    [CmdletBinding()]
    param([AllowNull()][object[]]$Processes)

    foreach ($entry in @($Processes)) {
        if ($null -eq $entry) { continue }
        if ($entry -is [bool]) {
            if ($entry) { return $true }
            continue
        }
        $name = if ($entry -is [string]) {
            $entry
        }
        else {
            [string](Get-ProbeRunProperty -InputObject $entry -Name @('ProcessName', 'Name', 'name'))
        }
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $leaf = $name
        try { $leaf = [IO.Path]::GetFileName($name) } catch { $null = $_ }
        if ($leaf -ieq 'NMS' -or $leaf -ieq 'NMS.exe') { return $true }
    }
    return $false
}

function Get-ProbeTopicClassName {
    <#
    .SYNOPSIS
        Finds the topic class that subclasses ProbeMod, or derives the design's
        conventional name for a newly created topic file.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$ProbeName
    )

    $fallback = (($ProbeName -split '[-_]' | Where-Object { $_ } |
        ForEach-Object { $_.Substring(0, 1).ToUpperInvariant() + $_.Substring(1) }) -join '') + 'Probe'
    if ([string]::IsNullOrWhiteSpace($fallback) -or $fallback -eq 'Probe') {
        $fallback = 'SessionProbe'
    }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $fallback }

    $text = [IO.File]::ReadAllText($Path)
    $matches = [regex]::Matches(
        $text,
        '(?m)^\s*class\s+(?<name>[A-Za-z_]\w*)\s*\([^)]*\bProbeMod\b[^)]*\)\s*:'
    )
    if ($matches.Count -gt 0) { return [string]$matches[0].Groups['name'].Value }
    return $fallback
}

function ConvertTo-ProbeRunPythonLiteral {
    <#
    .SYNOPSIS
        Emits a Python raw string literal for a Windows path.
    .DESCRIPTION
        Windows paths cannot contain a double quote, so the design's r"..."
        form needs no escaping for a real path. The replacement also keeps
        synthetic test paths safe.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)

    return 'r"' + $Path.Replace('"', '\"') + '"'
}

function ConvertTo-ProbeRunTomlString {
    <#
    .SYNOPSIS
        Emits a TOML string for a Windows path.
    .DESCRIPTION
        Uses a TOML literal string (single quotes) so backslashes need no
        escaping. A literal string cannot contain an apostrophe, so such a
        path falls back to a basic string with backslashes and double quotes
        escaped. Windows paths cannot contain a double quote, but synthetic
        test paths are escaped too.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Value)

    if (-not $Value.Contains("'")) {
        return "'" + $Value + "'"
    }
    $escaped = $Value.Replace('\', '\\').Replace('"', '\"')
    return '"' + $escaped + '"'
}

function New-ProbeRunPymhfConfig {
    <#
    .SYNOPSIS
        Builds the session mods/pymhf.toml content.
    .DESCRIPTION
        Keeps pyMHF from writing logs into the game installation or opening
        focus-stealing windows: log output goes to the session directory, the
        log console is disabled, and the pyMHF GUI is disabled. pyMHF only
        processes hotkeys while NMS is foreground, so a GUI window holding
        focus would suppress them. The interactive console is disabled too:
        its stdin EOF would end pyMHF and then NMS, and its prompt is
        write-capable.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$SessionDirectory)

    $logDir = ConvertTo-ProbeRunTomlString -Value $SessionDirectory
    return (
        "[pymhf]`n" +
        "mod_dir = `"{CURR_DIR}`"`n" +
        "interactive_console = false`n" +
        "`n" +
        "[pymhf.logging]`n" +
        "shown = false`n" +
        "log_dir = $logDir`n" +
        "`n" +
        "[pymhf.gui]`n" +
        "shown = false`n"
    )
}

function New-ProbeRunSessionId {
    <#
    .SYNOPSIS
        Allocates <yyyyMMddTHHmmssZ>-<4 hex> without reusing a directory.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$OutputRoot,
        [DateTimeOffset]$Now = [DateTimeOffset]::UtcNow,
        [switch]$DryRun
    )

    $stamp = $Now.ToUniversalTime().ToString('yyyyMMddTHHmmssZ', [Globalization.CultureInfo]::InvariantCulture)
    for ($attempt = 0; $attempt -lt 128; $attempt++) {
        $suffix = [Security.Cryptography.RandomNumberGenerator]::GetInt32(0, 65536).ToString('x4')
        $sessionId = "$stamp-$suffix"
        $directory = Join-Path -Path $OutputRoot -ChildPath $sessionId
        if (Test-Path -LiteralPath $directory) { continue }
        if (-not $DryRun) {
            [void][IO.Directory]::CreateDirectory($directory)
            if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
                throw "failed to create session directory '$directory'"
            }
        }
        return [pscustomobject]@{
            SessionId        = $sessionId
            SessionDirectory = $directory
        }
    }
    throw "could not allocate a unique probe session id under '$OutputRoot'"
}

function New-ProbeRunStubContent {
    <# Generates one per-probe stub exactly in the design's import order. #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$ProbeName,
        [Parameter(Mandatory)][string]$TopicClass,
        [Parameter(Mandatory)][string]$ProbesRoot,
        [Parameter(Mandatory)][string]$SessionDirectory
    )

    $stubClass = if ($TopicClass -match '^(?<base>.+)Probe$') { $Matches.base } else { $TopicClass + 'Session' }
    if ([string]::IsNullOrWhiteSpace($stubClass)) { $stubClass = 'SessionProbe' }
    $probesLiteral = ConvertTo-ProbeRunPythonLiteral -Path $ProbesRoot
    $sessionLiteral = ConvertTo-ProbeRunPythonLiteral -Path $SessionDirectory
    return (
        "import sys; sys.path.insert(0, $probesLiteral)`n" +
        "from iss_probe.session import bind_session; bind_session($sessionLiteral)`n" +
        "from topics.$ProbeName import $TopicClass`n" +
        "class $stubClass($TopicClass): pass`n"
    )
}

function New-ProbeRunSession {
    <#
    .SYNOPSIS
        Writes session.json and mods/<name>.py + mods/pymhf.toml.
    .DESCRIPTION
        With -DryRun no directory or file is created; the configuration and
        stub contents are still returned for the caller's plan.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$SessionDirectory,
        [Parameter(Mandatory)][string]$SessionId,
        [Parameter(Mandatory)][string]$StartedAt,
        [Parameter(Mandatory)][string]$GameBuild,
        [Parameter(Mandatory)][string]$NmspyVersion,
        [Parameter(Mandatory)][string]$PymhfVersion,
        [Parameter(Mandatory)][bool]$BuildMismatch,
        [Parameter(Mandatory)][string[]]$Probes,
        [AllowNull()][string]$BackupDirectory,
        [Parameter(Mandatory)][string]$ProbesRoot,
        [Parameter(Mandatory)][string]$TopicsRoot,
        [Parameter(Mandatory)][System.Collections.IDictionary]$Eligibility,
        [AllowNull()][object]$ScanReport,
        [switch]$DryRun
    )

    $topicClasses = [ordered]@{}
    foreach ($probe in $Probes) {
        $topicPath = Join-Path -Path $TopicsRoot -ChildPath ($probe + '.py')
        $topicClasses[$probe] = Get-ProbeTopicClassName -Path $topicPath -ProbeName $probe
    }

    $config = [ordered]@{
        schema         = 1
        session_id     = $SessionId
        started_at     = $StartedAt
        game_build     = $GameBuild
        nmspy          = $NmspyVersion
        pymhf          = $PymhfVersion
        build_mismatch = [bool]$BuildMismatch
        probes         = @($Probes)
        backup_dir     = $BackupDirectory
        eligibility    = $Eligibility
    }
    $scanGenerated = Get-ProbeRunProperty -InputObject $ScanReport -Name @('generated_at')
    $scanSha = Get-ProbeRunProperty -InputObject $ScanReport -Name @('exe_sha256')
    if (-not [string]::IsNullOrWhiteSpace([string]$scanGenerated)) {
        $config.scan_generated_at = [string]$scanGenerated
    }
    if (-not [string]::IsNullOrWhiteSpace([string]$scanSha)) {
        $config.exe_sha256 = [string]$scanSha
    }

    $stubContents = [ordered]@{}
    foreach ($probe in $Probes) {
        $stubContents[$probe] = New-ProbeRunStubContent -ProbeName $probe `
            -TopicClass ([string]$topicClasses[$probe]) -ProbesRoot $ProbesRoot `
            -SessionDirectory $SessionDirectory
    }
    $pyMhfConfig = New-ProbeRunPymhfConfig -SessionDirectory $SessionDirectory

    $result = [pscustomobject]@{
        SessionDirectory = $SessionDirectory
        ConfigPath       = Join-Path -Path $SessionDirectory -ChildPath 'session.json'
        ModsDirectory    = Join-Path -Path $SessionDirectory -ChildPath 'mods'
        Config           = $config
        StubContents     = $stubContents
        PyMhfConfig      = $pyMhfConfig
        TopicClasses     = $topicClasses
        DryRun           = [bool]$DryRun
    }
    if ($DryRun) { return $result }

    $modsDirectory = $result.ModsDirectory
    [void][IO.Directory]::CreateDirectory($SessionDirectory)
    [void][IO.Directory]::CreateDirectory($modsDirectory)
    $json = ($config | ConvertTo-Json -Depth 20) + "`n"
    [IO.File]::WriteAllText($result.ConfigPath, $json, [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path -Path $modsDirectory -ChildPath 'pymhf.toml'), $pyMhfConfig, [Text.UTF8Encoding]::new($false))
    foreach ($probe in $Probes) {
        $stubPath = Join-Path -Path $modsDirectory -ChildPath ($probe + '.py')
        [IO.File]::WriteAllText($stubPath, [string]$stubContents[$probe], [Text.UTF8Encoding]::new($false))
    }
    return $result
}

function Get-ProbeRunPymhfCommand {
    <#
    .SYNOPSIS
        Returns the USER STEP command for the session mods folder.
    .DESCRIPTION
        Uses pymhf from the probe venv when it exists. The command first makes
        that venv's Scripts directory available on PATH for this one shell.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$SessionDirectory,
        [Parameter(Mandatory)][string]$ProbesRoot
    )

    $mods = Join-Path -Path $SessionDirectory -ChildPath 'mods'
    $venvScripts = Join-Path -Path $ProbesRoot -ChildPath '.venv\Scripts'
    $quote = { param([string]$Value) "'" + $Value.Replace("'", "''") + "'" }
    $modsQuoted = & $quote $mods
    $venvPymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'
    if (Test-Path -LiteralPath $venvPymhf -PathType Leaf) {
        $scriptsQuoted = & $quote ($venvScripts + ';')
        $pymhfQuoted = & $quote $venvPymhf
        # Single-quoted format string: $env:Path must remain literal text for
        # the user's shell. A double-quoted string would expand the current
        # process PATH here; PowerShell does not treat backslash as an escape.
        return ('$env:Path = {0} + $env:Path; & {1} run {2}' -f $scriptsQuoted, $pymhfQuoted, $modsQuoted)
    }
    return "pymhf run $modsQuoted"
}

function New-ProbeRunGameLaunchSpec {
    <#
    .SYNOPSIS
        Builds the machine-readable Game_Launch specification.
    .DESCRIPTION
        The executable, mods directory, and PATH prefix are absolute. The
        human-readable USER STEP command comes from Get-ProbeRunPymhfCommand.
        A missing probes\.venv\Scripts\pymhf.exe is reported as unavailable
        with a reason; it does not make the runner fail.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$SessionDirectory,
        [Parameter(Mandatory)][string]$ProbesRoot
    )

    $mods = [IO.Path]::GetFullPath((Join-Path -Path $SessionDirectory -ChildPath 'mods'))
    $venvScripts = [IO.Path]::GetFullPath((Join-Path -Path $ProbesRoot -ChildPath '.venv\Scripts'))
    $venvPymhf = [IO.Path]::GetFullPath((Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'))
    $userStep = Get-ProbeRunPymhfCommand -SessionDirectory $SessionDirectory -ProbesRoot $ProbesRoot
    $available = Test-Path -LiteralPath $venvPymhf -PathType Leaf

    return [pscustomobject][ordered]@{
        available   = [bool]$available
        pymhf_exe   = $venvPymhf
        args        = @('run', $mods)
        path_prefix = $venvScripts
        user_step   = $userStep
        reason      = if ($available) {
            $null
        }
        else {
            "pyMHF executable not found: '$venvPymhf'"
        }
    }
}

function Format-ProbeRunCommandArgument([string]$Value) {
    return "'" + $Value.Replace("'", "''") + "'"
}

function Get-ProbeRunNonDryUserStep {
    <# Returns the exact non-DryRun invocation for the user. #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$RepoRoot,
        [Parameter(Mandatory)][string[]]$Probes,
        [switch]$AllowBuildMismatch
    )

    $parts = [Collections.Generic.List[string]]::new()
    $parts.Add('./dev')
    $parts.Add('probe-run')
    $parts.Add('-Probes')
    $parts.Add((Format-ProbeRunCommandArgument ($Probes -join ',')))
    if ($AllowBuildMismatch) { $parts.Add('-AllowBuildMismatch') }
    return ($parts -join ' ')
}

function New-ProbeRunFailure {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Reason,
        [int]$ExitCode = 1,
        [AllowNull()][object]$State,
        [string]$FailureCode = ''
    )

    Write-ProbeRunError "probe-run: $Reason"
    $result = [ordered]@{
        Success  = $false
        ExitCode = $ExitCode
        Reason   = $Reason
    }
    if (-not [string]::IsNullOrWhiteSpace($FailureCode)) {
        $result.FailureCode = $FailureCode
    }
    if ($null -ne $State) {
        $result.GameBuild = Get-ProbeRunProperty -InputObject $State -Name @('GameBuild')
        $result.NmspyVersion = Get-ProbeRunProperty -InputObject $State -Name @('NmspyVersion', 'Nmspy')
        $result.BuildMismatch = Get-ProbeRunProperty -InputObject $State -Name @('BuildMismatch')
    }
    return [pscustomobject]$result
}

function Invoke-ProbeRun {
    <#
    .SYNOPSIS
        Runs every Probe_Runner precondition in Requirement 10 order.
    .DESCRIPTION
        Gate order:
          1. doctor + numeric Game_Build from Local_Config
          2. no NMS.rs, ASI loader, or winhttp.dll
          3. Build_Mismatch requires -AllowBuildMismatch
          4. sigscan; every nmspy_internal entry must be unique with a target
          5. no NMS.exe process
          6. every named topic probe exists
          7. verified save backup (skipped by -DryRun)

        Only then are the session directory, session.json, and mods stubs
        created. The runner never starts NMS. The game invocation is returned
        and printed as a USER STEP.

        -ResultJson writes one ISS-PROBE-RUN-JSON line when each gate stage
        begins and one final Runner_Result line, while keeping the human text.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory, Position = 0)][string[]]$Probes,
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

        [Alias('Doctor', 'DoctorAction', 'DoctorInvoker')]
        [scriptblock]$DoctorScript,

        [Alias('Sigscan', 'SignatureScan', 'SigscanAction', 'SignatureScanner')]
        [scriptblock]$SigscanScript,

        [Alias('ProcessList', 'Processes', 'ProcessProvider', 'ProcessListProvider')]
        [scriptblock]$ProcessListScript,

        [Alias('Backup', 'BackupAction', 'BackupInvoker')]
        [scriptblock]$BackupScript,

        [scriptblock]$Clock = { [DateTimeOffset]::UtcNow },
        [string]$SessionId = ''
    )

    # Mutable run facts used to build the final Runner_Result on every return
    # path. Stage events are written as each gate begins.
    $runState = [ordered]@{
        Stage            = 'doctor'
        FailureCode      = 'doctor'
        Probes           = @($Probes)
        GameBuild        = $null
        Nmspy            = $null
        BuildMismatch    = $false
        SessionId        = $null
        SessionDirectory = $null
        BackupDirectory  = $null
        ModsDirectory    = $null
        GameLaunch       = $null
    }

    function Write-LocalStage {
        param([Parameter(Mandatory)][string]$Stage)

        $runState.Stage = $Stage
        $runState.FailureCode = switch ($Stage) {
            'doctor'         { 'doctor' }
            'loader'         { 'loader' }
            'build-mismatch' { 'build-mismatch' }
            'signature'      { 'signature' }
            'running-game'   { 'running-game' }
            'probe-names'    { 'probe-name' }
            'backup'         { 'backup' }
            'session-files'  { 'session-write' }
            default          { 'session-write' }
        }

        if ($ResultJson) {
            Write-ProbeRunJsonLine ([ordered]@{
                schema       = 1
                stage        = $Stage
                success      = $true
                failure_code = $null
            })
        }
    }

    function Complete-LocalProbeRun {
        param([Parameter(Mandatory)][object]$Result)

        if ($ResultJson) {
            $success = (Get-ProbeRunProperty -InputObject $Result -Name @('Success', 'success')) -eq $true

            $exitCode = Get-ProbeRunProperty -InputObject $Result -Name @('ExitCode', 'exit_code')
            if ($null -eq $exitCode) { $exitCode = if ($success) { 0 } else { 1 } }

            $failureCode = Get-ProbeRunProperty -InputObject $Result -Name @('FailureCode', 'failure_code')
            $failureReason = Get-ProbeRunProperty -InputObject $Result -Name @('Reason', 'failure_reason')
            if ($success) {
                $failureCode = $null
                $failureReason = $null
            }
            elseif ($null -eq $failureCode -or [string]::IsNullOrWhiteSpace([string]$failureCode)) {
                $failureCode = $runState.FailureCode
            }

            $gameBuild = Get-ProbeRunProperty -InputObject $Result -Name @('GameBuild', 'game_build')
            if ($null -eq $gameBuild) { $gameBuild = $runState.GameBuild }
            $nmspy = Get-ProbeRunProperty -InputObject $Result -Name @('NmspyVersion', 'nmspy')
            if ($null -eq $nmspy) { $nmspy = $runState.Nmspy }
            $buildMismatch = Get-ProbeRunProperty -InputObject $Result -Name @('BuildMismatch', 'build_mismatch')
            if ($null -eq $buildMismatch) { $buildMismatch = $runState.BuildMismatch }
            $allowMismatch = Get-ProbeRunProperty -InputObject $Result -Name @('AllowBuildMismatch', 'allow_build_mismatch')
            if ($null -eq $allowMismatch) { $allowMismatch = [bool]$AllowBuildMismatch }

            $probes = Get-ProbeRunProperty -InputObject $Result -Name @('Probes', 'probes')
            if ($null -eq $probes) { $probes = @($runState.Probes) }

            $sessionId = Get-ProbeRunProperty -InputObject $Result -Name @('SessionId', 'session_id')
            if ($null -eq $sessionId) { $sessionId = $runState.SessionId }
            $sessionDirectory = Get-ProbeRunProperty -InputObject $Result -Name @('SessionDirectory', 'session_dir')
            if ($null -eq $sessionDirectory) { $sessionDirectory = $runState.SessionDirectory }
            $backupDirectory = Get-ProbeRunProperty -InputObject $Result -Name @('BackupDirectory', 'backup_dir')
            if ($null -eq $backupDirectory) { $backupDirectory = $runState.BackupDirectory }
            $modsDirectory = Get-ProbeRunProperty -InputObject $Result -Name @('ModsDirectory', 'mods_dir')
            if ($null -eq $modsDirectory) { $modsDirectory = $runState.ModsDirectory }
            $gameLaunch = Get-ProbeRunProperty -InputObject $Result -Name @('GameLaunch', 'game_launch')
            if ($null -eq $gameLaunch) { $gameLaunch = $runState.GameLaunch }

            Write-ProbeRunJsonLine ([ordered]@{
                schema               = 1
                stage                = [string]$runState.Stage
                success              = [bool]$success
                exit_code            = [int]$exitCode
                dry_run              = [bool]$DryRun
                failure_code         = if ($null -eq $failureCode) { $null } else { [string]$failureCode }
                failure_reason       = if ($null -eq $failureReason) { $null } else { [string]$failureReason }
                game_build           = if ($null -eq $gameBuild) { $null } else { [string]$gameBuild }
                nmspy                = if ($null -eq $nmspy) { $null } else { [string]$nmspy }
                build_mismatch       = [bool]$buildMismatch
                allow_build_mismatch = [bool]$allowMismatch
                probes               = @($probes)
                session_id           = if ($null -eq $sessionId) { $null } else { [string]$sessionId }
                session_dir          = if ($null -eq $sessionDirectory) { $null } else { [string]$sessionDirectory }
                backup_dir           = if ($null -eq $backupDirectory) { $null } else { [string]$backupDirectory }
                mods_dir             = if ($null -eq $modsDirectory) { $null } else { [string]$modsDirectory }
                game_launch          = $gameLaunch
            })
        }

        return $Result
    }

    try {
        if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
            $RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..\..')).Path
        }
        else {
            $RepoRoot = Resolve-ProbeRunPath -Path $RepoRoot -BasePath (Get-Location).Path -Name 'repository root'
        }
        if ([string]::IsNullOrWhiteSpace($ProbesRoot)) {
            $ProbesRoot = Join-Path -Path $RepoRoot -ChildPath 'probes'
        }
        if ([string]::IsNullOrWhiteSpace($TopicsRoot)) {
            $TopicsRoot = Join-Path -Path $ProbesRoot -ChildPath 'topics'
        }
        if ([string]::IsNullOrWhiteSpace($ProbeOutputRoot)) {
            $ProbeOutputRoot = Join-Path -Path $ProbesRoot -ChildPath 'output'
        }
        if ([string]::IsNullOrWhiteSpace($LocalConfigPath)) {
            $LocalConfigPath = Join-Path -Path $RepoRoot -ChildPath '.iss\local.toml'
        }
        if ([string]::IsNullOrWhiteSpace($DoctorReportPath)) {
            $DoctorReportPath = Join-Path -Path $RepoRoot -ChildPath '.iss\doctor.json'
        }
        if ([string]::IsNullOrWhiteSpace($ScanReportPath)) {
            $ScanReportPath = Join-Path -Path $RepoRoot -ChildPath '.iss\sigscan.json'
        }
        if ([string]::IsNullOrWhiteSpace($SignatureCatalogPath)) {
            $SignatureCatalogPath = Join-Path -Path $RepoRoot -ChildPath 'docs\re-notes\data\signatures.toml'
        }
        if ([string]::IsNullOrWhiteSpace($OwnershipCatalogPath)) {
            $OwnershipCatalogPath = Join-Path -Path $RepoRoot -ChildPath 'docs\re-notes\data\nmsrs-ownership.toml'
        }
        if ([string]::IsNullOrWhiteSpace($BackupScriptPath)) {
            $BackupScriptPath = Join-Path -Path $RepoRoot -ChildPath 'tools\backup-saves.ps1'
        }
        if ([string]::IsNullOrWhiteSpace($PymhfVersion)) {
            try {
                $pins = Get-ProbePins -Path (Join-Path -Path $RepoRoot -ChildPath 'tools\tools.toml')
                $PymhfVersion = [string]$pins.Pymhf
            }
            catch { $PymhfVersion = 'Unknown' }
        }
        if ([string]::IsNullOrWhiteSpace($BackupRoot)) {
            $profile = if ($env:USERPROFILE) { $env:USERPROFILE } else { $HOME }
            $BackupRoot = Join-Path -Path $profile -ChildPath 'NMS-Save-Backups'
        }

        $resolved = [ordered]@{}
        foreach ($pair in @(
                @('ProbesRoot', $ProbesRoot), @('TopicsRoot', $TopicsRoot),
                @('ProbeOutputRoot', $ProbeOutputRoot), @('LocalConfigPath', $LocalConfigPath),
                @('DoctorReportPath', $DoctorReportPath), @('ScanReportPath', $ScanReportPath),
                @('SignatureCatalogPath', $SignatureCatalogPath),
                @('OwnershipCatalogPath', $OwnershipCatalogPath),
                @('BackupRoot', $BackupRoot), @('BackupScriptPath', $BackupScriptPath))) {
            $resolved[$pair[0]] = Resolve-ProbeRunPath -Path ([string]$pair[1]) -BasePath $RepoRoot -Name $pair[0]
        }
        $ProbesRoot = $resolved.ProbesRoot
        $TopicsRoot = $resolved.TopicsRoot
        $ProbeOutputRoot = $resolved.ProbeOutputRoot
        $LocalConfigPath = $resolved.LocalConfigPath
        $DoctorReportPath = $resolved.DoctorReportPath
        $ScanReportPath = $resolved.ScanReportPath
        $SignatureCatalogPath = $resolved.SignatureCatalogPath
        $OwnershipCatalogPath = $resolved.OwnershipCatalogPath
        $BackupRoot = $resolved.BackupRoot
        $BackupScriptPath = $resolved.BackupScriptPath

        if ($null -eq $DoctorScript) { $DoctorScript = New-ProbeRunDoctorCallback }
        if ($null -eq $SigscanScript) { $SigscanScript = New-ProbeRunSigscanCallback }
        if ($null -eq $ProcessListScript) { $ProcessListScript = New-ProbeRunProcessListCallback }
        # Do not replace $BackupScript here: it must not be called under -DryRun.

        # 1-2. Doctor, local build, loaders, Build_Mismatch.
        Write-LocalStage 'doctor'
        Write-ProbeRunMessage 'Running Doctor precondition checks.'
        $doctor = Get-ProbeRunDoctorState -DoctorScript $DoctorScript -RepoRoot $RepoRoot `
            -LocalConfigPath $LocalConfigPath -DoctorReportPath $DoctorReportPath `
            -ProbesRoot $ProbesRoot -ProbeOutputRoot $ProbeOutputRoot
        $runState.GameBuild = Get-ProbeRunProperty -InputObject $doctor -Name @('GameBuild')
        $runState.Nmspy = Get-ProbeRunProperty -InputObject $doctor -Name @('NmspyVersion')
        $runState.BuildMismatch = (Get-ProbeRunProperty -InputObject $doctor -Name @('BuildMismatch')) -eq $true
        if (-not $doctor.Success) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason ([string]$doctor.Reason) -FailureCode 'doctor')
        }

        Write-LocalStage 'loader'
        if ($doctor.NmsrsInstalled -or -not [string]::IsNullOrWhiteSpace([string]$doctor.LoaderFile)) {
            $name = if ([string]::IsNullOrWhiteSpace([string]$doctor.LoaderFile)) { 'NMS.rs loader' } else { [string]$doctor.LoaderFile }
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "NMS.rs loader detected: '$name'. Remove it before a Probe_Session so two hooking frameworks never share NMS.exe." -State $doctor -FailureCode 'loader')
        }
        if ($doctor.AsiLoader) {
            $name = Get-ProbeRunAsiLoaderName -GameDirectory ([string]$doctor.GameDirectory)
            $reason = if ($name -like 'ASI loader*') {
                "ASI loader detected: $name. Remove it before a Probe_Session."
            }
            else {
                "ASI loader detected: '$name'. Remove it before a Probe_Session."
            }
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason $reason -State $doctor -FailureCode 'loader')
        }
        if ($doctor.WinhttpDll) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "loader conflict detected: 'winhttp.dll'. Remove it before a Probe_Session." -State $doctor -FailureCode 'loader')
        }

        Write-LocalStage 'build-mismatch'
        if ($doctor.BuildMismatch -and -not $AllowBuildMismatch) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason ("Build_Mismatch: Game_Build {0} has nmspy {1}. Re-run with -AllowBuildMismatch only for a per-hook-checked session." -f
                $doctor.GameBuild, $doctor.NmspyVersion) -State $doctor -FailureCode 'build-mismatch')
        }

        $pathProblem = Test-ProbeRunProtectedWritePath -Path $ProbeOutputRoot -BasePath $RepoRoot `
            -GameDirectory ([string]$doctor.GameDirectory) -SavesDirectory ([string]$doctor.SavesDirectory)
        if ($null -ne $pathProblem) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "refusing probe output: $pathProblem" -State $doctor -FailureCode 'session-write')
        }

        # 3. Static signature scan and nmspy internal hook gate.
        Write-LocalStage 'signature'
        Write-ProbeRunMessage 'Running Signature_Scanner precondition checks.'
        $sigscanContext = [pscustomobject]@{
            RepoRoot              = $RepoRoot
            LocalConfigPath       = $LocalConfigPath
            GameDirectory         = $doctor.GameDirectory
            ExePath               = if ([string]::IsNullOrWhiteSpace([string]$doctor.GameDirectory)) {
                ''
            }
            else {
                Join-Path -Path ([string]$doctor.GameDirectory) -ChildPath 'Binaries\NMS.exe'
            }
            ScanReportPath        = $ScanReportPath
            SignatureCatalogPath  = $SignatureCatalogPath
            OwnershipCatalogPath  = $OwnershipCatalogPath
        }
        $scanResult = Get-ProbeRunLastOutput -ScriptBlock $SigscanScript -Context $sigscanContext
        $scanExit = Get-ProbeRunExitCode -Result $scanResult
        $scanOutput = Get-ProbeRunProperty -InputObject $scanResult -Name @('Output', 'Stdout')
        if (-not [string]::IsNullOrWhiteSpace([string]$scanOutput)) {
            Write-ProbeRunMessage ([string]$scanOutput)
        }
        if ($scanExit -ne 0) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "Signature_Scanner failed with exit code $scanExit" -State $doctor -FailureCode 'signature')
        }
        $scanPath = [string](Get-ProbeRunProperty -InputObject $scanResult -Name @('ScanReportPath', 'ReportPath', 'JsonPath'))
        if ([string]::IsNullOrWhiteSpace($scanPath)) { $scanPath = $ScanReportPath }
        $scanReport = Get-ProbeRunProperty -InputObject $scanResult -Name @('ScanReport', 'Report', 'Json')
        if ($null -eq $scanReport -and $null -ne $scanResult -and $null -ne (Get-ProbeRunProperty -InputObject $scanResult -Name @('signatures'))) {
            $scanReport = $scanResult
        }
        try {
            if ($null -eq $scanReport) {
                $scanReport = Read-ProbeRunJson -Path $scanPath -Description 'signature scan report'
            }
            $catalog = Read-ProbeRunSignatureCatalog -Path $SignatureCatalogPath
        }
        catch {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason $_.Exception.Message -State $doctor -FailureCode 'signature')
        }

        $eligibility = Get-ProbeRunSessionEligibility -ScanReport $scanReport -Catalog $catalog
        $internalIds = @($eligibility.Keys | Where-Object { $eligibility[$_].nmspy_internal -eq $true })
        if ($internalIds.Count -eq 0) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "signature scan/catalog contains no nmspy_internal entries; refusing to start without the internal-hook safety checks" -State $doctor -FailureCode 'signature')
        }
        foreach ($id in $internalIds) {
            $entry = $eligibility[$id]
            if ($entry.status -ne 'unique') {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "nmspy internal hook '$id' is $($entry.status), not unique; refusing to start." -State $doctor -FailureCode 'signature')
            }
            if ($entry.target_valid -ne $true) {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "nmspy internal hook '$id' is unique but has no valid target; refusing to start." -State $doctor -FailureCode 'signature')
            }
        }

        # 4. Running game.
        Write-LocalStage 'running-game'
        $processContext = [pscustomobject]@{ RepoRoot = $RepoRoot; Name = 'NMS.exe' }
        $processes = @(& $ProcessListScript $processContext)
        if (Test-ProbeRunNmsProcess -Processes $processes) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "NMS.exe is running. Close No Man's Sky before preparing a Probe_Session." -State $doctor -FailureCode 'running-game')
        }

        # 5. Probe names.
        Write-LocalStage 'probe-names'
        $probeList = [Collections.Generic.List[string]]::new()
        foreach ($candidate in @($Probes)) {
            if ([string]::IsNullOrWhiteSpace($candidate)) { continue }
            foreach ($part in ([string]$candidate).Split(',')) {
                $name = $part.Trim()
                if ([string]::IsNullOrWhiteSpace($name)) { continue }
                if ($name.EndsWith('.py', [StringComparison]::OrdinalIgnoreCase)) {
                    $name = $name.Substring(0, $name.Length - 3)
                }
                if ($name -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') {
                    return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "invalid probe name '$name'" -State $doctor -FailureCode 'probe-name')
                }
                if (-not $probeList.Contains($name)) { $probeList.Add($name) }
            }
        }
        if ($probeList.Count -eq 0) {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason 'no probe was named; pass -Probes <name[, name ...]>' -State $doctor -FailureCode 'probe-name')
        }
        foreach ($name in $probeList) {
            $topicPath = Join-Path -Path $TopicsRoot -ChildPath ($name + '.py')
            if (-not (Test-Path -LiteralPath $topicPath -PathType Leaf)) {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "probe '$name' does not exist: '$topicPath'" -State $doctor -FailureCode 'probe-name')
            }
        }
        $runState.Probes = @($probeList)

        # 6. Backup gate. A dry run must not call the callback at all.
        Write-LocalStage 'backup'
        $now = $Clock.Invoke()
        if ($now -is [System.Array]) { $now = $now[-1] }
        if ($now -isnot [DateTimeOffset]) {
            try { $now = [DateTimeOffset]::Parse([string]$now, [Globalization.CultureInfo]::InvariantCulture) }
            catch { return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "clock returned an invalid time: $now" -State $doctor -FailureCode 'backup') }
        }
        $startedAt = $now.ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [Globalization.CultureInfo]::InvariantCulture)

        $backupDirectory = $null
        if (-not $DryRun) {
            if ($null -eq $BackupScript) { $BackupScript = New-ProbeRunBackupCallback }
            $backupContext = [pscustomobject]@{
                RepoRoot         = $RepoRoot
                ProbesRoot       = $ProbesRoot
                LocalConfigPath  = $LocalConfigPath
                GameDirectory    = $doctor.GameDirectory
                SavesDirectory   = $doctor.SavesDirectory
                BackupRoot       = $BackupRoot
                BackupScriptPath = $BackupScriptPath
            }
            Write-ProbeRunMessage 'Running verified save backup.'
            $backupResult = Get-ProbeRunLastOutput -ScriptBlock $BackupScript -Context $backupContext
            $backupExit = Get-ProbeRunExitCode -Result $backupResult
            if ($backupExit -ne 0) {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "backup-saves failed with exit code $backupExit; no Probe_Session was created." -State $doctor -FailureCode 'backup')
            }
            $backupDirectory = [string](Get-ProbeRunProperty -InputObject $backupResult -Name @('BackupDirectory', 'BackupDir', 'Directory', 'Path'))
            if ([string]::IsNullOrWhiteSpace($backupDirectory) -and $backupResult -is [string]) {
                $backupDirectory = [string]$backupResult
            }
            if ([string]::IsNullOrWhiteSpace($backupDirectory)) {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason 'backup-saves exited 0 but did not report a backup directory' -State $doctor -FailureCode 'backup')
            }
            $runState.BackupDirectory = $backupDirectory
        }

        # 7. Session artifacts. DryRun only builds the in-memory plan.
        Write-LocalStage 'session-files'
        $session = $null
        if (-not [string]::IsNullOrWhiteSpace($SessionId)) {
            if ($SessionId -notmatch '^\d{8}T\d{6}Z-[0-9a-f]{4}$') {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "invalid session id '$SessionId'; expected <yyyyMMddTHHmmssZ>-<4 hex>" -State $doctor -FailureCode 'session-write')
            }
            $sessionDirectory = Join-Path -Path $ProbeOutputRoot -ChildPath $SessionId
            if (-not $DryRun -and (Test-Path -LiteralPath $sessionDirectory)) {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "session directory already exists: '$sessionDirectory'" -State $doctor -FailureCode 'session-write')
            }
            $session = [pscustomobject]@{ SessionId = $SessionId; SessionDirectory = $sessionDirectory }
        }
        else {
            try {
                # Real sessions allocate and create only after the backup
                # succeeded; a dry run only reserves an in-memory plan id.
                $session = New-ProbeRunSessionId -OutputRoot $ProbeOutputRoot -Now $now -DryRun:$DryRun
            }
            catch {
                return Complete-LocalProbeRun (New-ProbeRunFailure -Reason $_.Exception.Message -State $doctor -FailureCode 'session-write')
            }
        }
        $runState.SessionId = $session.SessionId
        $runState.SessionDirectory = $session.SessionDirectory
        $runState.ModsDirectory = Join-Path -Path $session.SessionDirectory -ChildPath 'mods'
        $runState.GameLaunch = New-ProbeRunGameLaunchSpec -SessionDirectory $session.SessionDirectory -ProbesRoot $ProbesRoot

        $sessionResult = $null
        try {
            $sessionResult = New-ProbeRunSession -SessionDirectory $session.SessionDirectory `
                -SessionId $session.SessionId -StartedAt $startedAt -GameBuild $doctor.GameBuild `
                -NmspyVersion $doctor.NmspyVersion -PymhfVersion $PymhfVersion `
                -BuildMismatch ([bool]$doctor.BuildMismatch) -Probes @($probeList) `
                -BackupDirectory $backupDirectory -ProbesRoot $ProbesRoot -TopicsRoot $TopicsRoot `
                -Eligibility $eligibility -ScanReport $scanReport -DryRun:$DryRun
        }
        catch {
            return Complete-LocalProbeRun (New-ProbeRunFailure -Reason "could not write Probe_Session files: $($_.Exception.Message)" -State $doctor -FailureCode 'session-write')
        }

        # 8. User-facing plan and USER STEP.
        Write-LocalStage 'ready'
        if ($DryRun) {
            Write-ProbeRunMessage 'DRY RUN: no backup, session directory, or game launch was performed.'
            Write-ProbeRunMessage "Backup directory: skipped (-DryRun)"
        }
        else {
            Write-ProbeRunMessage "Backup directory: $backupDirectory"
        }
        Write-ProbeRunMessage "Session directory: $($session.SessionDirectory)"
        Write-ProbeRunMessage 'Test_Save marker: confirm the dedicated Test_Save marker is loaded; press F8 before each scripted action.'
        Write-ProbeRunMessage ("Build_Mismatch: {0} (Game_Build {1}, nmspy {2})" -f
            ([string]$doctor.BuildMismatch).ToLowerInvariant(), $doctor.GameBuild, $doctor.NmspyVersion)

        if ($DryRun) {
            Write-ProbeRunMessage ("Would write session.json and {0} mod stub(s) with mods/pymhf.toml." -f $probeList.Count)
            $nonDry = Get-ProbeRunNonDryUserStep -RepoRoot $RepoRoot -Probes @($probeList) -AllowBuildMismatch:$AllowBuildMismatch
            Write-ProbeRunMessage "USER STEP: $nonDry"
            $userStep = $nonDry
        }
        else {
            Write-ProbeRunMessage 'Probe session is ready. The runner has not launched No Man''s Sky.'
            # Optional user action only: the runner never launches the Companion.
            # The session id is validated above; quote it if that ever changes.
            $companionSession = [string]$session.SessionId
            if ($companionSession -notmatch '^[A-Za-z0-9._-]+$') {
                $companionSession = Format-ProbeRunCommandArgument $companionSession
            }
            Write-ProbeRunMessage "OPTIONAL USER STEP: ./dev companion -Session $companionSession"
            $pymhfCommand = Get-ProbeRunPymhfCommand -SessionDirectory $session.SessionDirectory -ProbesRoot $ProbesRoot
            Write-ProbeRunMessage "USER STEP: $pymhfCommand"
            $userStep = $pymhfCommand
        }

        return Complete-LocalProbeRun ([pscustomobject]@{
            Success            = $true
            ExitCode           = 0
            DryRun             = [bool]$DryRun
            GameBuild          = $doctor.GameBuild
            NmspyVersion       = $doctor.NmspyVersion
            BuildMismatch      = [bool]$doctor.BuildMismatch
            AllowBuildMismatch = [bool]$AllowBuildMismatch
            BackupDirectory    = $backupDirectory
            SessionId          = $session.SessionId
            SessionDirectory   = $session.SessionDirectory
            ModsDirectory      = $sessionResult.ModsDirectory
            GameLaunch         = $runState.GameLaunch
            Session            = $sessionResult
            Eligibility        = $eligibility
            Probes             = @($probeList)
            UserStep           = $userStep
        })
    }
    catch {
        return Complete-LocalProbeRun (New-ProbeRunFailure -Reason $_.Exception.Message -FailureCode ([string]$runState.FailureCode))
    }
}

Export-ModuleMember -Function Invoke-ProbeRun, New-ProbeRunSession,
    Get-ProbeRunSessionEligibility, Read-ProbeRunSignatureCatalog,
    Get-ProbeTopicClassName, New-ProbeRunSessionId,
    ConvertTo-ProbeRunPythonLiteral, ConvertTo-ProbeRunTomlString,
    New-ProbeRunPymhfConfig, Get-ProbeRunPymhfCommand,
    New-ProbeRunGameLaunchSpec, Get-ProbeRunNonDryUserStep
