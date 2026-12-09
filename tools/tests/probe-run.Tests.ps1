#Requires -Version 7
# Pester 5 tests for the Probe_Runner (tools/probe-run.ps1 and
# tools/lib/ProbeRun.psm1). Requirements 10.1-10.13 and 21.5, 21.7.
# The -ResultJson coverage also satisfies probe-workbench Requirement 24.7.
#
# Every fixture lives under $TestDrive. The doctor, signature scan, process
# list, and backup are injected scriptblocks, so these tests never run the
# real doctor, sigscan, or backup-saves. The suite guard in BeforeAll and the
# final Describe fail if any resolved test path lands under the real save,
# save-backup, or game folders; those folders are never enumerated or written.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:ModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\ProbeRun.psm1'
    $script:BackupModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\SaveBackup.psm1'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path

    Import-Module -Name $script:ModulePath -Force
    # Read-only guard helper for the game folder recorded in .iss/local.toml.
    Import-Module -Name $script:BackupModulePath -Force

    $script:RealSavesRoot = if ($env:APPDATA) {
        Join-Path -Path $env:APPDATA -ChildPath 'HelloGames\NMS'
    }
    else {
        Join-Path -Path $HOME -ChildPath 'AppData\Roaming\HelloGames\NMS'
    }
    $script:RealBackupRoot = if ($env:USERPROFILE) {
        Join-Path -Path $env:USERPROFILE -ChildPath 'NMS-Save-Backups'
    }
    else {
        Join-Path -Path $HOME -ChildPath 'NMS-Save-Backups'
    }
    $script:RealGameRoot = Get-LocalGameDirectory -Path (Join-Path -Path $script:RepoRoot -ChildPath '.iss\local.toml')
    $script:ResolvedPaths = [System.Collections.Generic.List[string]]::new()

    function Test-PathUnder {
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][string]$Root
        )

        $p = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
        $r = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
        if ($p.Equals($r, [StringComparison]::OrdinalIgnoreCase)) { return $true }
        if (-not $r.EndsWith('\')) { $r += '\' }
        return $p.StartsWith($r, [StringComparison]::OrdinalIgnoreCase)
    }

    function Assert-SafeTestPath {
        <#
        .SYNOPSIS
            Resolves a test path and fails the suite if it escapes TestDrive or
            lands under the real save, save-backup, or game folders.
        #>
        param([Parameter(Mandatory)][string]$Path)

        $full = if ([IO.Path]::IsPathRooted($Path)) {
            [IO.Path]::GetFullPath($Path)
        }
        else {
            [IO.Path]::GetFullPath((Join-Path -Path $script:TestDriveRoot -ChildPath $Path))
        }
        $script:ResolvedPaths.Add($full)

        if (Test-PathUnder -Path $full -Root $script:RealSavesRoot) {
            throw "SUITE GUARD: '$full' is under the real save folder '$script:RealSavesRoot'"
        }
        if (Test-PathUnder -Path $full -Root $script:RealBackupRoot) {
            throw "SUITE GUARD: '$full' is under the real backup folder '$script:RealBackupRoot'"
        }
        if ($null -ne $script:RealGameRoot -and (Test-PathUnder -Path $full -Root $script:RealGameRoot)) {
            throw "SUITE GUARD: '$full' is under the real game folder '$script:RealGameRoot'"
        }
        if (-not (Test-PathUnder -Path $full -Root $script:TestDriveRoot)) {
            throw "SUITE GUARD: '$full' is outside TestDrive '$script:TestDriveRoot'"
        }
        return $full
    }

    function New-TestDirectory {
        param([Parameter(Mandatory)][string]$Name)

        $path = Assert-SafeTestPath (Join-Path -Path $script:TestDriveRoot -ChildPath $Name)
        [void][IO.Directory]::CreateDirectory($path)
        return $path
    }

    function Write-Utf8NoBom {
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][AllowEmptyString()][string]$Content
        )

        $safe = Assert-SafeTestPath $Path
        $parent = Split-Path -Parent $safe
        if ($parent) { [void][IO.Directory]::CreateDirectory($parent) }
        [IO.File]::WriteAllText($safe, $Content, [Text.UTF8Encoding]::new($false))
    }

    function New-ProbeFixture {
        <#
        .SYNOPSIS
            Builds a TestDrive-only repo/probes/topics/catalog layout. The
            output and backup roots are intentionally left absent so a gate
            that writes nothing is observable.
        #>
        param([Parameter(Mandatory)][string]$Name)

        $root = New-TestDirectory $Name
        $paths = [ordered]@{
            Root             = $root
            Repo             = Join-Path -Path $root -ChildPath 'repo'
            Probes           = Join-Path -Path $root -ChildPath 'repo\probes'
            Topics           = Join-Path -Path $root -ChildPath 'repo\probes\topics'
            Output           = Join-Path -Path $root -ChildPath 'repo\probes\output'
            LocalConfig      = Join-Path -Path $root -ChildPath 'repo\.iss\local.toml'
            DoctorReport     = Join-Path -Path $root -ChildPath 'repo\.iss\doctor.json'
            ScanReport       = Join-Path -Path $root -ChildPath 'repo\.iss\sigscan.json'
            SignatureCatalog = Join-Path -Path $root -ChildPath 'repo\docs\re-notes\data\signatures.toml'
            OwnershipCatalog = Join-Path -Path $root -ChildPath 'repo\docs\re-notes\data\nmsrs-ownership.toml'
            BackupRoot       = Join-Path -Path $root -ChildPath 'backups'
            BackupScript     = Join-Path -Path $root -ChildPath 'repo\tools\backup-saves.ps1'
            GameDir          = Join-Path -Path $root -ChildPath 'game'
            SavesDir         = Join-Path -Path $root -ChildPath 'saves'
        }
        foreach ($path in $paths.Values) { [void](Assert-SafeTestPath $path) }
        foreach ($dir in @($paths.Repo, $paths.Probes, $paths.Topics, $paths.GameDir, $paths.SavesDir)) {
            [void][IO.Directory]::CreateDirectory($dir)
        }

        Write-Utf8NoBom -Path (Join-Path -Path $paths.Topics -ChildPath 'inventory_layout.py') -Content (
            "from iss_probe.hooks import ProbeMod`n" +
            "class InventoryLayoutProbe(ProbeMod):`n" +
            "    pass`n"
        )
        Write-Utf8NoBom -Path (Join-Path -Path $paths.Topics -ChildPath 'reach_watch.py') -Content (
            "from iss_probe.hooks import ProbeMod`n" +
            "class ReachWatchProbe(ProbeMod):`n" +
            "    pass`n"
        )

        $catalog = @'
[[entry]]
id = "nmspy.cGcApplication.Update"
pattern = "48 89 5C 24"
nmspy_internal = true

[[entry]]
id = "probe.inventory_layout.Snapshot"
pattern = "40 53 48 83"
nmspy_internal = false
'@
        Write-Utf8NoBom -Path $paths.SignatureCatalog -Content ($catalog + "`n")
        Write-Utf8NoBom -Path $paths.OwnershipCatalog -Content ''

        return [pscustomobject]$paths
    }

    function New-DoctorFixture {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [string]$GameBuild = '187408',
            [string]$NmspyVersion = '187408.0',
            [bool]$MatchesBuild = $true,
            [bool]$NmsrsInstalled = $false,
            [string]$LoaderFile = '',
            [bool]$AsiLoader = $false,
            [bool]$WinhttpDll = $false,
            [string]$GameDirectory = '',
            [string]$SavesDirectory = ''
        )

        if ([string]::IsNullOrWhiteSpace($GameDirectory)) { $GameDirectory = $Fixture.GameDir }
        if ([string]::IsNullOrWhiteSpace($SavesDirectory)) { $SavesDirectory = $Fixture.SavesDir }

        $report = [pscustomobject]@{
            game      = [pscustomobject]@{ dir = $GameDirectory }
            nmsrs     = [pscustomobject]@{ installed = $NmsrsInstalled; loader_file = $LoaderFile }
            conflicts = [pscustomobject]@{ winhttp_dll = $WinhttpDll; asi_loader = $AsiLoader }
            nmspy     = [pscustomobject]@{ installed = $NmspyVersion; matches_build = $MatchesBuild }
        }
        $local = [pscustomobject]@{
            Exists         = $true
            GameBuild      = $GameBuild
            GameDirectory  = $GameDirectory
            SavesDirectory = $SavesDirectory
        }
        return [pscustomobject]@{
            ExitCode         = 0
            Output           = 'doctor fixture'
            LocalConfig      = $local
            DoctorReport     = $report
            LocalConfigPath  = $Fixture.LocalConfig
            DoctorReportPath = $Fixture.DoctorReport
        }
    }

    function New-ScanFixture {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [string]$InternalStatus = 'unique',
            [string]$InternalTargetRva = '0x1234',
            [string]$ProbeStatus = 'unique',
            [string]$ProbeTargetRva = '0x2345'
        )

        return [pscustomobject]@{
            ExitCode     = 0
            Output       = 'sigscan fixture'
            generated_at = '2026-12-06T01:02:03Z'
            exe_sha256   = ('ab' * 32)
            signatures   = @(
                [pscustomobject]@{
                    id             = 'nmspy.cGcApplication.Update'
                    status         = $InternalStatus
                    target_rva     = $InternalTargetRva
                    pattern        = '48 89 5C 24'
                    nmspy_internal = $true
                }
                [pscustomobject]@{
                    id             = 'probe.inventory_layout.Snapshot'
                    status         = $ProbeStatus
                    target_rva     = $ProbeTargetRva
                    pattern        = '40 53 48 83'
                    nmspy_internal = $false
                }
            )
            overlaps     = @(
                [pscustomobject]@{
                    signature = 'probe.inventory_layout.Snapshot'
                    owner     = 'NMS.rs'
                    name      = 'InventoryStore'
                    reason    = 'NMS.rs hook'
                }
            )
        }
    }

    function New-BackupState {
        param(
            [AllowNull()][string]$Directory,
            [int]$ExitCode = 0
        )

        return @{
            Calls  = 0
            Result = [pscustomobject]@{
                ExitCode        = $ExitCode
                Output          = if ($ExitCode -eq 0) { 'backup fixture' } else { 'backup fixture failed' }
                BackupDirectory = $Directory
            }
        }
    }

    function New-ProbeRunParameters {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [string[]]$Probes = @('inventory_layout'),
            [switch]$AllowBuildMismatch,
            [switch]$DryRun,
            [string]$SessionId = '20261206T010203Z-ab12',
            [scriptblock]$DoctorScript,
            [scriptblock]$SigscanScript,
            [scriptblock]$ProcessListScript,
            [scriptblock]$BackupScript,
            [switch]$ResultJson
        )

        $parameters = @{
            Probes               = $Probes
            RepoRoot             = $Fixture.Repo
            ProbesRoot           = $Fixture.Probes
            TopicsRoot           = $Fixture.Topics
            ProbeOutputRoot      = $Fixture.Output
            LocalConfigPath      = $Fixture.LocalConfig
            DoctorReportPath     = $Fixture.DoctorReport
            ScanReportPath       = $Fixture.ScanReport
            SignatureCatalogPath = $Fixture.SignatureCatalog
            OwnershipCatalogPath = $Fixture.OwnershipCatalog
            BackupRoot           = $Fixture.BackupRoot
            BackupScriptPath     = $Fixture.BackupScript
            PymhfVersion         = '0.2.5'
            # Invoke-ProbeRun invokes this with ScriptBlock.Invoke(); an ISO
            # string keeps the result deterministic through that conversion.
            Clock                = { '2026-12-06T01:02:03Z' }
            SessionId            = $SessionId
        }
        if ($AllowBuildMismatch) { $parameters.AllowBuildMismatch = $true }
        if ($DryRun) { $parameters.DryRun = $true }
        if ($null -ne $DoctorScript) { $parameters.DoctorScript = $DoctorScript }
        if ($null -ne $SigscanScript) { $parameters.SigscanScript = $SigscanScript }
        if ($null -ne $ProcessListScript) { $parameters.ProcessListScript = $ProcessListScript }
        if ($null -ne $BackupScript) { $parameters.BackupScript = $BackupScript }
        if ($ResultJson) { $parameters.ResultJson = $true }
        return $parameters
    }

    function Invoke-ProbeRunCaptured {
        <#
        .SYNOPSIS
            Runs Invoke-ProbeRun while capturing its console output. The
            runner writes with [Console]::Out/Error, not the pipeline.
        #>
        param([Parameter(Mandatory)][hashtable]$Parameters)

        $outWriter = [IO.StringWriter]::new()
        $errWriter = [IO.StringWriter]::new()
        $oldOut = [Console]::Out
        $oldErr = [Console]::Error
        $result = $null
        try {
            [Console]::SetOut($outWriter)
            [Console]::SetError($errWriter)
            $result = Invoke-ProbeRun @Parameters
        }
        finally {
            [Console]::SetOut($oldOut)
            [Console]::SetError($oldErr)
        }
        $stdout = $outWriter.ToString()
        $stderr = $errWriter.ToString()
        $outWriter.Dispose()
        $errWriter.Dispose()
        return [pscustomobject]@{
            Result = $result
            Stdout = $stdout
            Stderr = $stderr
        }
    }

    $script:RunnerJsonPrefix = 'ISS-PROBE-RUN-JSON '
    $script:ProbeRunScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\probe-run.ps1'

    function Get-RunnerJsonRecords {
        <#
        .SYNOPSIS
            Returns every ISS-PROBE-RUN-JSON stdout line with its raw JSON and
            parsed payload. A malformed or multiline prefixed line fails.
        #>
        param([Parameter(Mandatory)][AllowEmptyString()][string]$Stdout)

        $records = [Collections.Generic.List[object]]::new()
        foreach ($line in ($Stdout -split "\r?\n")) {
            if (-not $line.StartsWith($script:RunnerJsonPrefix, [StringComparison]::Ordinal)) {
                continue
            }
            $json = $line.Substring($script:RunnerJsonPrefix.Length)
            if ([string]::IsNullOrWhiteSpace($json) -or $json.Contains("`r") -or $json.Contains("`n")) {
                throw "prefixed runner JSON is empty or spans lines: '$line'"
            }
            $payload = $json | ConvertFrom-Json -ErrorAction Stop
            if ($null -eq $payload) {
                throw "prefixed runner JSON is not an object: '$line'"
            }
            $records.Add([pscustomobject]@{
                Line    = $line
                Json    = $json
                Payload = $payload
            })
        }
        return @($records)
    }

    function Get-RunnerFinalResult {
        <# Returns the last prefixed Runner_Result and requires every field. #>
        param([Parameter(Mandatory)][AllowEmptyString()][string]$Stdout)

        $records = @(Get-RunnerJsonRecords -Stdout $Stdout)
        if ($records.Count -eq 0) {
            throw 'no ISS-PROBE-RUN-JSON lines were written'
        }
        $final = $records[$records.Count - 1].Payload
        $names = @($final.PSObject.Properties.Name)
        $required = @(
            'schema', 'stage', 'success', 'exit_code', 'dry_run',
            'failure_code', 'failure_reason', 'game_build', 'nmspy',
            'build_mismatch', 'allow_build_mismatch', 'probes',
            'session_id', 'session_dir', 'backup_dir', 'mods_dir',
            'game_launch'
        )
        foreach ($name in $required) {
            if ($names -notcontains $name) {
                throw "final Runner_Result is missing '$name'"
            }
        }
        return $final
    }

    function New-ProbeRunEntryWrapper {
        <#
        .SYNOPSIS
            Writes a TestDrive wrapper that invokes the real probe-run.ps1
            with injected doctor, sigscan, process-list, and backup results.
            The wrapper is needed because probe-run.ps1 ends with exit and a
            -File argument cannot receive a ScriptBlock.
        #>
        param([Parameter(Mandatory)][string]$Path)

        $content = @'
#Requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ProbeRunScript,
    [Parameter(Mandatory)][string]$FixtureRoot,
    [Parameter(Mandatory)][ValidateSet('success', 'mismatch')][string]$Scenario
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repo = Join-Path -Path $FixtureRoot -ChildPath 'repo'
$probes = Join-Path -Path $repo -ChildPath 'probes'
$topics = Join-Path -Path $probes -ChildPath 'topics'
$output = Join-Path -Path $probes -ChildPath 'output'
$backupRoot = Join-Path -Path $FixtureRoot -ChildPath 'backups'
$backupDirectory = Join-Path -Path $backupRoot -ChildPath 'NMS-20261206-010203'
$gameDirectory = Join-Path -Path $FixtureRoot -ChildPath 'game'
$savesDirectory = Join-Path -Path $FixtureRoot -ChildPath 'saves'
$mismatch = $Scenario -eq 'mismatch'

$doctor = [pscustomobject]@{
    ExitCode = 0
    Output = 'injected doctor fixture'
    LocalConfig = [pscustomobject]@{
        Exists = $true
        GameBuild = '187408'
        GameDirectory = $gameDirectory
        SavesDirectory = $savesDirectory
    }
    DoctorReport = [pscustomobject]@{
        game = [pscustomobject]@{ dir = $gameDirectory }
        nmsrs = [pscustomobject]@{ installed = $false; loader_file = '' }
        conflicts = [pscustomobject]@{ winhttp_dll = $false; asi_loader = $false }
        nmspy = [pscustomobject]@{
            installed = if ($mismatch) { '187080.0' } else { '187408.0' }
            matches_build = -not $mismatch
        }
    }
}
$scan = [pscustomobject]@{
    ExitCode = 0
    Output = 'injected sigscan fixture'
    generated_at = '2026-12-06T01:02:03Z'
    exe_sha256 = ('ab' * 32)
    signatures = @(
        [pscustomobject]@{
            id = 'nmspy.cGcApplication.Update'
            status = 'unique'
            target_rva = '0x1234'
            pattern = '48 89 5C 24'
            nmspy_internal = $true
        }
        [pscustomobject]@{
            id = 'probe.inventory_layout.Snapshot'
            status = 'unique'
            target_rva = '0x2345'
            pattern = '40 53 48 83'
            nmspy_internal = $false
        }
    )
    overlaps = @()
}

$parameters = @{
    Probes = @('inventory_layout')
    RepoRoot = $repo
    ProbesRoot = $probes
    TopicsRoot = $topics
    ProbeOutputRoot = $output
    LocalConfigPath = Join-Path -Path $repo -ChildPath '.iss\local.toml'
    DoctorReportPath = Join-Path -Path $repo -ChildPath '.iss\doctor.json'
    ScanReportPath = Join-Path -Path $repo -ChildPath '.iss\sigscan.json'
    SignatureCatalogPath = Join-Path -Path $repo -ChildPath 'docs\re-notes\data\signatures.toml'
    OwnershipCatalogPath = Join-Path -Path $repo -ChildPath 'docs\re-notes\data\nmsrs-ownership.toml'
    BackupRoot = $backupRoot
    BackupScriptPath = Join-Path -Path $repo -ChildPath 'tools\backup-saves.ps1'
    PymhfVersion = '0.2.5'
    Clock = { '2026-12-06T01:02:03Z' }
    SessionId = '20261206T010203Z-ab12'
    DoctorScript = { param($Context) $doctor }
    SigscanScript = { param($Context) $scan }
    ProcessListScript = { param($Context) @() }
    BackupScript = {
        param($Context)
        [pscustomobject]@{
            ExitCode = 0
            Output = 'injected backup fixture'
            BackupDirectory = $backupDirectory
        }
    }
    ResultJson = $true
}
if (-not $mismatch) {
    $parameters.AllowBuildMismatch = $true
}

& $ProbeRunScript @parameters
$exitCode = $LASTEXITCODE
exit $exitCode
'@

        Write-Utf8NoBom -Path $Path -Content $content
        return (Assert-SafeTestPath $Path)
    }

    function Invoke-ProbeRunEntry {
        <#
        .SYNOPSIS
            Runs the real probe-run.ps1 in a child 64-bit pwsh through the
            TestDrive wrapper, capturing stdout, stderr, and the exit code.
        #>
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [Parameter(Mandatory)][string]$WrapperPath,
            [Parameter(Mandatory)][ValidateSet('success', 'mismatch')][string]$Scenario,
            [int]$TimeoutSeconds = 60
        )

        $pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
        if (-not (Test-Path -LiteralPath $pwsh -PathType Leaf)) {
            throw "64-bit PowerShell 7 not found at '$pwsh'"
        }

        $psi = [Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $pwsh
        foreach ($argument in @(
                '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
                '-File', $WrapperPath,
                '-ProbeRunScript', $script:ProbeRunScriptPath,
                '-FixtureRoot', $Fixture.Root,
                '-Scenario', $Scenario)) {
            [void]$psi.ArgumentList.Add($argument)
        }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
        $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
        $psi.WorkingDirectory = $Fixture.Root

        $process = [Diagnostics.Process]::new()
        $process.StartInfo = $psi
        try { [void]$process.Start() }
        catch {
            $process.Dispose()
            throw "failed to start probe-run.ps1 fixture: $($_.Exception.Message)"
        }

        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            try { $process.Kill($true) } catch { $null = $_ }
            throw "probe-run.ps1 fixture did not exit within $TimeoutSeconds seconds"
        }
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        $exitCode = [int]$process.ExitCode
        $process.Dispose()

        return [pscustomobject]@{
            ExitCode = $exitCode
            Stdout   = $stdout
            Stderr   = $stderr
        }
    }
}

AfterAll {
    Remove-Module -Name ProbeRun -Force -ErrorAction SilentlyContinue
    Remove-Module -Name SaveBackup -Force -ErrorAction SilentlyContinue
}

Describe 'Probe runner precondition gates' {
    It 'stops with no session directory when <Name>' -ForEach @(
        @{
            Name = 'the Game_Build is Unknown'
            Case = 'unknown-build'
            Expected = 'Game_Build is Unknown'
            FailureCode = 'doctor'
            Stages = @('doctor')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'an NMS.rs loader is present'
            Case = 'nmsrs'
            Expected = "NMS\.rs loader detected: 'iss_dll\.dll'"
            FailureCode = 'loader'
            Stages = @('doctor', 'loader')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'an ASI loader is present'
            Case = 'asi'
            Expected = 'ASI loader detected'
            FailureCode = 'loader'
            Stages = @('doctor', 'loader')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'winhttp.dll is present'
            Case = 'winhttp'
            Expected = "loader conflict detected: 'winhttp\.dll'"
            FailureCode = 'loader'
            Stages = @('doctor', 'loader')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'the Build_Mismatch is not approved'
            Case = 'mismatch'
            Expected = 'Build_Mismatch: Game_Build 187408 has nmspy 187080\.0'
            FailureCode = 'build-mismatch'
            Stages = @('doctor', 'loader', 'build-mismatch')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'an nmspy internal hook is not unique'
            Case = 'internal-ambiguous'
            Expected = "nmspy internal hook 'nmspy\.cGcApplication\.Update' is ambiguous, not unique"
            FailureCode = 'signature'
            Stages = @('doctor', 'loader', 'build-mismatch', 'signature')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'NMS.exe is running'
            Case = 'running-nms'
            Expected = 'NMS\.exe is running'
            FailureCode = 'running-game'
            Stages = @('doctor', 'loader', 'build-mismatch', 'signature', 'running-game')
            ExpectedProbes = @('inventory_layout')
        }
        @{
            Name = 'a probe name is unknown'
            Case = 'unknown-probe'
            Expected = "probe 'does_not_exist' does not exist"
            FailureCode = 'probe-name'
            Stages = @('doctor', 'loader', 'build-mismatch', 'signature', 'running-game', 'probe-names')
            ExpectedProbes = @('does_not_exist')
        }
        @{
            Name = 'the backup fails'
            Case = 'backup-failed'
            Expected = 'backup-saves failed with exit code 1'
            FailureCode = 'backup'
            Stages = @('doctor', 'loader', 'build-mismatch', 'signature', 'running-game', 'probe-names', 'backup')
            ExpectedProbes = @('inventory_layout')
        }
    ) {
        $case = $_
        $fixture = New-ProbeFixture "gate-$($case.Case)"
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $processes = @()
        $probeNames = @('inventory_layout')
        $allowMismatch = $false
        $backupState = New-BackupState -Directory (Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203')

        switch ($case.Case) {
            'unknown-build' {
                $doctor.LocalConfig.GameBuild = 'Unknown'
            }
            'nmsrs' {
                $doctor.DoctorReport.nmsrs.installed = $true
                $doctor.DoctorReport.nmsrs.loader_file = 'iss_dll.dll'
            }
            'asi' {
                $doctor.DoctorReport.conflicts.asi_loader = $true
            }
            'winhttp' {
                $doctor.DoctorReport.conflicts.winhttp_dll = $true
            }
            'mismatch' {
                $doctor.DoctorReport.nmspy.installed = '187080.0'
                $doctor.DoctorReport.nmspy.matches_build = $false
            }
            'internal-ambiguous' {
                $scan.signatures[0].status = 'ambiguous'
            }
            'running-nms' {
                $processes = @([pscustomobject]@{ ProcessName = 'NMS' })
            }
            'unknown-probe' {
                $probeNames = @('does_not_exist')
            }
            'backup-failed' {
                $backupState = New-BackupState -Directory $null -ExitCode 1
            }
        }

        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) $processes }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture -Probes $probeNames `
            -AllowBuildMismatch:$allowMismatch -DoctorScript $doctorScript `
            -SigscanScript $sigscanScript -ProcessListScript $processScript `
            -BackupScript $backupScript -ResultJson

        $captured = Invoke-ProbeRunCaptured $parameters

        $captured.Result.Success | Should -BeFalse
        $captured.Result.ExitCode | Should -Be 1
        $captured.Result.Reason | Should -Match $case.Expected
        $captured.Stderr | Should -Match $case.Expected
        $captured.Stdout | Should -Not -Match 'OPTIONAL USER STEP: \./dev companion' `
            -Because 'a failed precondition must not print a Companion hint'
        Test-Path -LiteralPath $fixture.Output | Should -BeFalse `
            -Because 'a failed precondition must not create a Probe_Session directory'
        if ($case.Case -eq 'backup-failed') {
            $backupState.Calls | Should -Be 1
        }
        else {
            $backupState.Calls | Should -Be 0
        }

        # Every stage begins with one prefixed single-line JSON event; the
        # final prefixed line is the Runner_Result for the failed gate.
        $records = @(Get-RunnerJsonRecords -Stdout $captured.Stdout)
        $records.Count | Should -Be (@($case.Stages).Count + 1)
        for ($index = 0; $index -lt @($case.Stages).Count; $index++) {
            $event = $records[$index].Payload
            $event.schema | Should -Be 1
            $event.stage | Should -Be $case.Stages[$index]
            $event.success | Should -BeTrue
            $event.failure_code | Should -BeNullOrEmpty
            ($event.PSObject.Properties.Name | Sort-Object) -join ',' |
                Should -Be 'failure_code,schema,stage,success'
        }

        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $final.schema | Should -Be 1
        $final.stage | Should -Be $case.Stages[$case.Stages.Count - 1]
        $final.success | Should -BeFalse
        $final.exit_code | Should -Be 1
        $final.dry_run | Should -BeFalse
        $final.failure_code | Should -Be $case.FailureCode
        $final.failure_reason | Should -Match $case.Expected
        (@($final.probes) -join ',') | Should -Be (@($case.ExpectedProbes) -join ',')
        $final.session_id | Should -BeNullOrEmpty
        $final.session_dir | Should -BeNullOrEmpty
        $final.backup_dir | Should -BeNullOrEmpty
        $final.mods_dir | Should -BeNullOrEmpty
        $final.game_launch | Should -BeNull
        $records[$records.Count - 1].Line.StartsWith($script:RunnerJsonPrefix) | Should -BeTrue
        $captured.Stdout | Should -Match 'Running Doctor precondition checks\.'
    }
}

Describe 'Probe runner happy path' {
    BeforeAll {
        $script:HappyFixture = New-ProbeFixture 'happy-path'
        $script:HappyBackupDir = Join-Path -Path $script:HappyFixture.Root -ChildPath 'backups\NMS-20261206-010203'
        $script:HappyBackupState = New-BackupState -Directory $script:HappyBackupDir
        $doctor = New-DoctorFixture -Fixture $script:HappyFixture `
            -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $script:HappyFixture
        $processes = @()
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) $processes }
        $backupScript = {
            param($Context)
            $script:HappyBackupState.Calls++
            $script:HappyBackupState.Result
        }
        $parameters = New-ProbeRunParameters -Fixture $script:HappyFixture `
            -Probes @('inventory_layout') -AllowBuildMismatch `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript
        $script:HappyRun = Invoke-ProbeRunCaptured $parameters
        $script:HappySessionDir = Join-Path -Path $script:HappyFixture.Output -ChildPath '20261206T010203Z-ab12'
        $script:HappyConfigPath = Join-Path -Path $script:HappySessionDir -ChildPath 'session.json'
        $script:HappyConfigJson = Get-Content -LiteralPath $script:HappyConfigPath -Raw
        $script:HappyConfig = $script:HappyConfigJson | ConvertFrom-Json
        $script:HappyMods = Join-Path -Path $script:HappySessionDir -ChildPath 'mods'
        $script:HappyLines = $script:HappyRun.Stdout -split "\r?\n"
    }

    It 'runs the verified backup and returns a ready session' {
        $script:HappyRun.Result.Success | Should -BeTrue
        $script:HappyRun.Result.ExitCode | Should -Be 0
        $script:HappyRun.Result.DryRun | Should -BeFalse
        $script:HappyRun.Result.GameBuild | Should -Be '187408'
        $script:HappyRun.Result.NmspyVersion | Should -Be '187080.0'
        $script:HappyRun.Result.BuildMismatch | Should -BeTrue
        $script:HappyRun.Result.BackupDirectory | Should -Be $script:HappyBackupDir
        $script:HappyRun.Result.SessionId | Should -Be '20261206T010203Z-ab12'
        $script:HappyRun.Result.SessionDirectory | Should -Be $script:HappySessionDir
        $script:HappyBackupState.Calls | Should -Be 1
        Test-Path -LiteralPath $script:HappySessionDir -PathType Container | Should -BeTrue
    }

    It 'writes session.json with the session header, probe list, and eligibility table' {
        $config = $script:HappyConfig
        $config.schema | Should -Be 1
        $config.session_id | Should -Be '20261206T010203Z-ab12'
        $script:HappyConfigJson | Should -Match '"started_at"\s*:\s*"2026-12-06T01:02:03Z"'
        $config.game_build | Should -Be '187408'
        $config.nmspy | Should -Be '187080.0'
        $config.pymhf | Should -Be '0.2.5'
        $config.build_mismatch | Should -BeTrue
        @($config.probes).Count | Should -Be 1
        @($config.probes)[0] | Should -Be 'inventory_layout'
        $config.backup_dir | Should -Be $script:HappyBackupDir
        $script:HappyConfigJson | Should -Match '"scan_generated_at"\s*:\s*"2026-12-06T01:02:03Z"'
        $config.exe_sha256 | Should -Be ('ab' * 32)

        $internal = $config.eligibility.PSObject.Properties['nmspy.cGcApplication.Update'].Value
        $internal.status | Should -Be 'unique'
        $internal.target_valid | Should -BeTrue
        $internal.pattern | Should -Be '48 89 5C 24'
        $internal.nmspy_internal | Should -BeTrue
        @($internal.overlaps).Count | Should -Be 0

        $probe = $config.eligibility.PSObject.Properties['probe.inventory_layout.Snapshot'].Value
        $probe.status | Should -Be 'unique'
        $probe.target_valid | Should -BeTrue
        $probe.pattern | Should -Be '40 53 48 83'
        @($probe.overlaps).Count | Should -Be 1
        $probe.overlaps[0].owner | Should -Be 'NMS.rs'
        $probe.overlaps[0].name | Should -Be 'InventoryStore'
    }

    It 'writes only the named probe stub in the design import order' {
        $stubPath = Join-Path -Path $script:HappyMods -ChildPath 'inventory_layout.py'
        Test-Path -LiteralPath $stubPath -PathType Leaf | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $script:HappyMods -ChildPath 'reach_watch.py') `
            | Should -BeFalse -Because 'only the probes named on the command line are loaded'

        $expected = (
            "import sys; sys.path.insert(0, r`"$($script:HappyFixture.Probes)`")`n" +
            "from iss_probe.session import bind_session; bind_session(r`"$script:HappySessionDir`")`n" +
            "from topics.inventory_layout import InventoryLayoutProbe`n" +
            "class InventoryLayout(InventoryLayoutProbe): pass`n"
        )
        [IO.File]::ReadAllText($stubPath) | Should -Be $expected
    }

    It 'writes mod_dir, session log output, and disables the log console and GUI' {
        $configPath = Join-Path -Path $script:HappyMods -ChildPath 'pymhf.toml'
        Test-Path -LiteralPath $configPath -PathType Leaf | Should -BeTrue
        $sessionDirectory = $script:HappySessionDir
        $logDirValue = if ($sessionDirectory.Contains("'")) {
            '"' + $sessionDirectory.Replace('\', '\\').Replace('"', '\"') + '"'
        }
        else {
            "'$sessionDirectory'"
        }
        $expected = (
            "[pymhf]`n" +
            "mod_dir = `"{CURR_DIR}`"`n" +
            "interactive_console = false`n" +
            "`n" +
            "[pymhf.logging]`n" +
            "shown = false`n" +
            "log_dir = $logDirValue`n" +
            "`n" +
            "[pymhf.gui]`n" +
            "shown = false`n"
        )
        [IO.File]::ReadAllText($configPath) | Should -Be $expected
    }

    It 'prints the backup, session, marker reminder, Build_Mismatch, and USER STEP' {
        $script:HappyLines | Should -Contain "Backup directory: $script:HappyBackupDir"
        $script:HappyLines | Should -Contain "Session directory: $script:HappySessionDir"
        ($script:HappyLines | Where-Object { $_ -like 'Test_Save marker:*' }) | Should -Not -BeNullOrEmpty
        $script:HappyLines | Should -Contain 'Build_Mismatch: true (Game_Build 187408, nmspy 187080.0)'

        $userSteps = @($script:HappyLines | Where-Object { $_ -like 'USER STEP:*' })
        $userSteps.Count | Should -Be 1
        $expectedCommand = "pymhf run '$script:HappySessionDir\mods'"
        $userSteps[0] | Should -Be "USER STEP: $expectedCommand"
        $script:HappyRun.Result.UserStep | Should -Be $expectedCommand
    }
}

Describe 'Probe runner -ResultJson success' {
    BeforeAll {
        $script:JsonSuccessFixture = New-ProbeFixture 'result-json-success'
        $script:JsonSuccessBackupDir = Join-Path -Path $script:JsonSuccessFixture.Root `
            -ChildPath 'backups\NMS-20261206-010203'
        $venvScripts = Join-Path -Path $script:JsonSuccessFixture.Probes -ChildPath '.venv\Scripts'
        [void](Assert-SafeTestPath $venvScripts)
        [void][IO.Directory]::CreateDirectory($venvScripts)
        $script:JsonSuccessPymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'
        Write-Utf8NoBom -Path $script:JsonSuccessPymhf -Content ''

        $script:JsonSuccessBackupState = New-BackupState -Directory $script:JsonSuccessBackupDir
        $doctor = New-DoctorFixture -Fixture $script:JsonSuccessFixture `
            -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $script:JsonSuccessFixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = {
            param($Context)
            $script:JsonSuccessBackupState.Calls++
            $script:JsonSuccessBackupState.Result
        }
        $parameters = New-ProbeRunParameters -Fixture $script:JsonSuccessFixture `
            -Probes @('inventory_layout') -AllowBuildMismatch -ResultJson `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript
        $script:JsonSuccessRun = Invoke-ProbeRunCaptured $parameters
        $script:JsonSuccessLines = @($script:JsonSuccessRun.Stdout -split "\r?\n" |
            Where-Object { $_ -ne '' })
        $script:JsonSuccessRecords = @(Get-RunnerJsonRecords -Stdout $script:JsonSuccessRun.Stdout)
        $script:JsonSuccessFinal = Get-RunnerFinalResult -Stdout $script:JsonSuccessRun.Stdout
        $script:JsonSuccessSessionDir = Join-Path -Path $script:JsonSuccessFixture.Output `
            -ChildPath '20261206T010203Z-ab12'
        $script:JsonSuccessMods = Join-Path -Path $script:JsonSuccessSessionDir -ChildPath 'mods'
        $script:JsonSuccessConfig = [IO.File]::ReadAllText(
            (Join-Path -Path $script:JsonSuccessMods -ChildPath 'pymhf.toml'))
        $script:JsonSuccessUserStep = "`$env:Path = '$venvScripts;' + `$env:Path; & '$script:JsonSuccessPymhf' run '$script:JsonSuccessMods'"
    }

    It 'writes one prefixed single-line JSON event per stage and keeps human lines' {
        $expectedStages = @(
            'doctor', 'loader', 'build-mismatch', 'signature',
            'running-game', 'probe-names', 'backup', 'session-files', 'ready'
        )
        $script:JsonSuccessRecords.Count | Should -Be ($expectedStages.Count + 1)
        for ($index = 0; $index -lt $expectedStages.Count; $index++) {
            $record = $script:JsonSuccessRecords[$index]
            $record.Line.StartsWith($script:RunnerJsonPrefix) | Should -BeTrue
            @($record.Line -split "\r?\n").Count | Should -Be 1
            $record.Json | Should -Not -Match '[\r\n]'
            $event = $record.Payload
            $event.schema | Should -Be 1
            $event.stage | Should -Be $expectedStages[$index]
            $event.success | Should -BeTrue
            $event.failure_code | Should -BeNullOrEmpty
            ($event.PSObject.Properties.Name | Sort-Object) -join ',' |
                Should -Be 'failure_code,schema,stage,success'
        }

        $script:JsonSuccessLines | Should -Contain 'Running Doctor precondition checks.'
        $script:JsonSuccessLines | Should -Contain 'Running Signature_Scanner precondition checks.'
        $script:JsonSuccessLines | Should -Contain 'Running verified save backup.'
        $script:JsonSuccessLines | Should -Contain "Backup directory: $script:JsonSuccessBackupDir"
        $script:JsonSuccessLines | Should -Contain "Session directory: $script:JsonSuccessSessionDir"
        $script:JsonSuccessLines | Should -Contain 'Build_Mismatch: true (Game_Build 187408, nmspy 187080.0)'
        $script:JsonSuccessLines | Should -Contain "USER STEP: $script:JsonSuccessUserStep"
        $script:JsonSuccessLines | Should -Contain 'Probe session is ready. The runner has not launched No Man''s Sky.'
        @($script:JsonSuccessLines | Where-Object { $_ -like 'OPTIONAL USER STEP:*' }).Count |
            Should -Be 1
        $script:JsonSuccessRun.Stderr | Should -BeNullOrEmpty
    }

    It 'returns every final Runner_Result field from the real run' {
        $final = $script:JsonSuccessFinal
        $final.schema | Should -Be 1
        $final.stage | Should -Be 'ready'
        $final.success | Should -BeTrue
        $final.exit_code | Should -Be 0
        $final.dry_run | Should -BeFalse
        $final.failure_code | Should -BeNullOrEmpty
        $final.failure_reason | Should -BeNullOrEmpty
        $final.game_build | Should -Be '187408'
        $final.nmspy | Should -Be '187080.0'
        $final.build_mismatch | Should -BeTrue
        $final.allow_build_mismatch | Should -BeTrue
        (@($final.probes) -join ',') | Should -Be 'inventory_layout'
        $final.session_id | Should -Be '20261206T010203Z-ab12'
        $final.session_dir | Should -Be $script:JsonSuccessSessionDir
        $final.backup_dir | Should -Be $script:JsonSuccessBackupDir
        $final.mods_dir | Should -Be $script:JsonSuccessMods

        $final.game_launch.available | Should -BeTrue
        $final.game_launch.reason | Should -BeNullOrEmpty
        $final.game_launch.pymhf_exe | Should -Be $script:JsonSuccessPymhf
        (@($final.game_launch.args) -join '|') |
            Should -Be (@('run', $script:JsonSuccessMods) -join '|')
        $final.game_launch.path_prefix |
            Should -Be (Split-Path -Parent $script:JsonSuccessPymhf)
        $final.game_launch.user_step | Should -Be $script:JsonSuccessUserStep

        $script:JsonSuccessBackupState.Calls | Should -Be 1
        Test-Path -LiteralPath (Join-Path -Path $script:JsonSuccessSessionDir -ChildPath 'session.json') `
            -PathType Leaf | Should -BeTrue
    }

    It 'writes mods/pymhf.toml with interactive_console = false' {
        $script:JsonSuccessConfig | Should -Match '(?m)^\[pymhf\]\r?$'
        $script:JsonSuccessConfig | Should -Match '(?m)^interactive_console = false\r?$'
        $script:JsonSuccessConfig | Should -Not -Match '(?m)^interactive_console = true\r?$'
        $script:JsonSuccessConfig | Should -Match '(?m)^\[pymhf\.logging\]\r?$'
        $script:JsonSuccessConfig | Should -Match '(?m)^log_dir = '
        $script:JsonSuccessConfig | Should -Match '(?m)^\[pymhf\.gui\]\r?$'
        $script:JsonSuccessConfig | Should -Match '(?m)^shown = false\r?$'
    }
}

Describe 'Probe runner -ResultJson Build_Mismatch' {
    It 'reports the build mismatch code, both versions, and no session or backup' {
        $fixture = New-ProbeFixture 'result-json-build-mismatch'
        $backupState = New-BackupState -Directory (Join-Path -Path $fixture.Root `
            -ChildPath 'backups\NMS-20261206-010203')
        $doctor = New-DoctorFixture -Fixture $fixture `
            -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -ResultJson -DoctorScript $doctorScript `
            -SigscanScript $sigscanScript -ProcessListScript $processScript `
            -BackupScript $backupScript

        $captured = Invoke-ProbeRunCaptured $parameters
        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $records = @(Get-RunnerJsonRecords -Stdout $captured.Stdout)

        $captured.Result.Success | Should -BeFalse
        $captured.Result.ExitCode | Should -Be 1
        $final.schema | Should -Be 1
        $final.stage | Should -Be 'build-mismatch'
        $final.success | Should -BeFalse
        $final.exit_code | Should -Be 1
        $final.dry_run | Should -BeFalse
        $final.failure_code | Should -Be 'build-mismatch'
        $final.failure_reason | Should -Match 'Build_Mismatch: Game_Build 187408 has nmspy 187080\.0'
        $final.game_build | Should -Be '187408'
        $final.nmspy | Should -Be '187080.0'
        $final.build_mismatch | Should -BeTrue
        $final.allow_build_mismatch | Should -BeFalse
        $final.session_id | Should -BeNullOrEmpty
        $final.session_dir | Should -BeNullOrEmpty
        $final.backup_dir | Should -BeNullOrEmpty
        $final.game_launch | Should -BeNull
        (@($records.Payload.stage)) | Should -Be @('doctor', 'loader', 'build-mismatch', 'build-mismatch')
        $backupState.Calls | Should -Be 0
        Test-Path -LiteralPath $fixture.Output | Should -BeFalse
    }
}

Describe 'Probe runner -ResultJson dry run' {
    It 'reports the dry-run result and writes no session, stub, or backup' {
        $fixture = New-ProbeFixture 'result-json-dry-run'
        [void](Assert-SafeTestPath $fixture.Output)
        [void][IO.Directory]::CreateDirectory($fixture.Output)
        $venvScripts = Join-Path -Path $fixture.Probes -ChildPath '.venv\Scripts'
        [void](Assert-SafeTestPath $venvScripts)
        [void][IO.Directory]::CreateDirectory($venvScripts)
        $pymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'
        Write-Utf8NoBom -Path $pymhf -Content ''

        $backupState = New-BackupState -Directory (Join-Path -Path $fixture.Root `
            -ChildPath 'backups\NMS-20261206-010203')
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -DryRun -ResultJson `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript

        $snapshot = {
            @(Get-ChildItem -LiteralPath $fixture.Root -Recurse -Force |
                ForEach-Object {
                    $relative = [IO.Path]::GetRelativePath($fixture.Root, $_.FullName)
                    "$relative|$($_.PSIsContainer)|$(if ($_.PSIsContainer) { 0 } else { $_.Length })"
                } | Sort-Object)
        }
        $before = & $snapshot
        $captured = Invoke-ProbeRunCaptured $parameters
        $after = & $snapshot

        $lines = @($captured.Stdout -split "\r?\n" | Where-Object { $_ -ne '' })
        $records = @(Get-RunnerJsonRecords -Stdout $captured.Stdout)
        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $sessionDir = Join-Path -Path $fixture.Output -ChildPath '20261206T010203Z-ab12'
        $mods = Join-Path -Path $sessionDir -ChildPath 'mods'
        $expectedStages = @(
            'doctor', 'loader', 'build-mismatch', 'signature',
            'running-game', 'probe-names', 'backup', 'session-files', 'ready'
        )

        ($after -join "`n") | Should -Be ($before -join "`n") `
            -Because '-DryRun must not create, modify, or delete any file or directory'
        $captured.Result.Success | Should -BeTrue
        $captured.Result.ExitCode | Should -Be 0
        $captured.Result.DryRun | Should -BeTrue
        $final.success | Should -BeTrue
        $final.exit_code | Should -Be 0
        $final.dry_run | Should -BeTrue
        $final.failure_code | Should -BeNullOrEmpty
        $final.failure_reason | Should -BeNullOrEmpty
        $final.game_build | Should -Be '187408'
        $final.nmspy | Should -Be '187408.0'
        $final.build_mismatch | Should -BeFalse
        $final.allow_build_mismatch | Should -BeFalse
        $final.session_id | Should -Be '20261206T010203Z-ab12'
        $final.session_dir | Should -Be $sessionDir
        $final.backup_dir | Should -BeNullOrEmpty
        $final.mods_dir | Should -Be $mods
        $final.game_launch.available | Should -BeTrue
        $final.game_launch.pymhf_exe | Should -Be $pymhf
        (@($records.Payload.stage)) | Should -Be ($expectedStages + 'ready')
        $lines | Should -Contain 'DRY RUN: no backup, session directory, or game launch was performed.'
        $lines | Should -Contain 'Backup directory: skipped (-DryRun)'
        @($lines | Where-Object { $_ -like 'OPTIONAL USER STEP:*' }).Count | Should -Be 0
        $backupState.Calls | Should -Be 0
        Test-Path -LiteralPath $sessionDir | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $mods -ChildPath 'pymhf.toml') | Should -BeFalse
    }
}

Describe 'Probe runner -ResultJson missing pymhf.exe' {
    It 'keeps the run successful but reports game_launch unavailable with the reason' {
        $fixture = New-ProbeFixture 'result-json-missing-pymhf'
        $backupDir = Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203'
        $backupState = New-BackupState -Directory $backupDir
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -ResultJson -DoctorScript $doctorScript `
            -SigscanScript $sigscanScript -ProcessListScript $processScript `
            -BackupScript $backupScript

        $captured = Invoke-ProbeRunCaptured $parameters
        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $sessionDir = Join-Path -Path $fixture.Output -ChildPath '20261206T010203Z-ab12'
        $mods = Join-Path -Path $sessionDir -ChildPath 'mods'
        $venvScripts = Join-Path -Path $fixture.Probes -ChildPath '.venv\Scripts'
        $pymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'

        $captured.Result.Success | Should -BeTrue
        $final.success | Should -BeTrue
        $final.failure_code | Should -BeNullOrEmpty
        $final.session_dir | Should -Be $sessionDir
        $final.game_launch.available | Should -BeFalse
        $final.game_launch.pymhf_exe | Should -Be $pymhf
        $final.game_launch.reason | Should -Be "pyMHF executable not found: '$pymhf'"
        (@($final.game_launch.args) -join '|') | Should -Be (@('run', $mods) -join '|')
        $final.game_launch.path_prefix | Should -Be $venvScripts
        $final.game_launch.user_step | Should -Be "pymhf run '$mods'"
        Test-Path -LiteralPath $pymhf | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $mods -ChildPath 'pymhf.toml') -PathType Leaf |
            Should -BeTrue -Because 'a missing pyMHF executable does not make the runner fail'
    }
}

Describe 'Probe runner -ResultJson paths with spaces and apostrophes' {
    It 'preserves every path exactly in the final result and human command' {
        $fixture = New-ProbeFixture "result-json O'Brien path"
        $venvScripts = Join-Path -Path $fixture.Probes -ChildPath '.venv\Scripts'
        [void](Assert-SafeTestPath $venvScripts)
        [void][IO.Directory]::CreateDirectory($venvScripts)
        $pymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'
        Write-Utf8NoBom -Path $pymhf -Content ''
        $backupDir = Join-Path -Path $fixture.Root -ChildPath "backups\NMS O'Brien 20261206"
        $backupState = New-BackupState -Directory $backupDir
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -ResultJson -DoctorScript $doctorScript `
            -SigscanScript $sigscanScript -ProcessListScript $processScript `
            -BackupScript $backupScript

        $captured = Invoke-ProbeRunCaptured $parameters
        $records = @(Get-RunnerJsonRecords -Stdout $captured.Stdout)
        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $sessionDir = Join-Path -Path $fixture.Output -ChildPath '20261206T010203Z-ab12'
        $mods = Join-Path -Path $sessionDir -ChildPath 'mods'
        $lines = @($captured.Stdout -split "\r?\n" | Where-Object { $_ -ne '' })
        $userSteps = @($lines | Where-Object { $_ -like 'USER STEP:*' })

        $final.success | Should -BeTrue
        $final.session_id | Should -Be '20261206T010203Z-ab12'
        $final.session_dir | Should -Be $sessionDir
        $final.backup_dir | Should -Be $backupDir
        $final.mods_dir | Should -Be $mods
        $final.game_launch.available | Should -BeTrue
        $final.game_launch.pymhf_exe | Should -Be $pymhf
        $final.game_launch.path_prefix | Should -Be $venvScripts
        (@($final.game_launch.args) -join '|') | Should -Be (@('run', $mods) -join '|')
        @($final.game_launch.args).Count | Should -Be 2
        $records[$records.Count - 1].Json | Should -Not -Match '[\r\n]'
        $userSteps.Count | Should -Be 1
        $userSteps[0] | Should -Match ([regex]::Escape($pymhf.Replace("'", "''")))
        $userSteps[0] | Should -Match ([regex]::Escape($mods.Replace("'", "''")))

        $config = [IO.File]::ReadAllText((Join-Path -Path $mods -ChildPath 'pymhf.toml'))
        $config | Should -Match '(?m)^interactive_console = false\r?$'
        $config | Should -Not -Match '(?m)^interactive_console = true\r?$'
    }
}

Describe 'Probe runner -ResultJson session-write failure' {
    It 'reports the session-write failure after the backup stage without attaching' {
        $fixture = New-ProbeFixture 'result-json-session-write'
        $outputAsFile = Join-Path -Path $fixture.Root -ChildPath 'output-root-file'
        Write-Utf8NoBom -Path $outputAsFile -Content 'not a directory'
        $backupDir = Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203'
        $backupState = New-BackupState -Directory $backupDir
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -ResultJson -DoctorScript $doctorScript `
            -SigscanScript $sigscanScript -ProcessListScript $processScript `
            -BackupScript $backupScript
        $parameters.ProbeOutputRoot = $outputAsFile

        $captured = Invoke-ProbeRunCaptured $parameters
        $records = @(Get-RunnerJsonRecords -Stdout $captured.Stdout)
        $final = Get-RunnerFinalResult -Stdout $captured.Stdout
        $sessionDir = Join-Path -Path $outputAsFile -ChildPath '20261206T010203Z-ab12'
        $mods = Join-Path -Path $sessionDir -ChildPath 'mods'

        $captured.Result.Success | Should -BeFalse
        $captured.Result.ExitCode | Should -Be 1
        $final.success | Should -BeFalse
        $final.exit_code | Should -Be 1
        $final.failure_code | Should -Be 'session-write'
        $final.failure_reason | Should -Match 'could not write Probe_Session files:'
        $final.stage | Should -Be 'session-files'
        $final.session_id | Should -Be '20261206T010203Z-ab12'
        $final.session_dir | Should -Be $sessionDir
        $final.backup_dir | Should -Be $backupDir
        $final.mods_dir | Should -Be $mods
        $final.game_launch.available | Should -BeFalse
        (@($records.Payload.stage)) |
            Should -Be @(
                'doctor', 'loader', 'build-mismatch', 'signature',
                'running-game', 'probe-names', 'backup', 'session-files', 'session-files'
            )
        $backupState.Calls | Should -Be 1
        Test-Path -LiteralPath $outputAsFile -PathType Leaf | Should -BeTrue
        [IO.File]::ReadAllText($outputAsFile) | Should -Be 'not a directory'
    }
}

Describe 'Probe runner -ResultJson entry point' {
    BeforeAll {
        $script:EntryWrapper = New-ProbeRunEntryWrapper -Path (
            Join-Path -Path $script:TestDriveRoot -ChildPath 'probe-run-entry-wrapper.ps1')
    }

    It 'prints the final Runner_Result and DONE rc=0 on success' {
        $fixture = New-ProbeFixture 'result-json-entry-success'
        $run = Invoke-ProbeRunEntry -Fixture $fixture -WrapperPath $script:EntryWrapper `
            -Scenario 'success'
        $lines = @($run.Stdout -split "\r?\n" | Where-Object { $_ -ne '' })
        $final = Get-RunnerFinalResult -Stdout $run.Stdout
        $sessionDir = Join-Path -Path $fixture.Output -ChildPath '20261206T010203Z-ab12'

        $run.ExitCode | Should -Be 0 -Because $run.Stderr
        $lines[$lines.Count - 1] | Should -Be 'DONE rc=0'
        $lines[$lines.Count - 2].StartsWith($script:RunnerJsonPrefix) | Should -BeTrue
        $final.success | Should -BeTrue
        $final.exit_code | Should -Be 0
        $final.stage | Should -Be 'ready'
        $final.failure_code | Should -BeNullOrEmpty
        $final.failure_reason | Should -BeNullOrEmpty
        $final.session_id | Should -Be '20261206T010203Z-ab12'
        $final.session_dir | Should -Be $sessionDir
        $lines | Should -Contain "Session directory: $sessionDir"
        Test-Path -LiteralPath (Join-Path -Path $sessionDir -ChildPath 'session.json') `
            -PathType Leaf | Should -BeTrue
        $run.Stderr | Should -BeNullOrEmpty
    }

    It 'prints the Build_Mismatch Runner_Result and DONE rc=1 on failure' {
        $fixture = New-ProbeFixture 'result-json-entry-mismatch'
        $run = Invoke-ProbeRunEntry -Fixture $fixture -WrapperPath $script:EntryWrapper `
            -Scenario 'mismatch'
        $lines = @($run.Stdout -split "\r?\n" | Where-Object { $_ -ne '' })
        $final = Get-RunnerFinalResult -Stdout $run.Stdout

        $run.ExitCode | Should -Be 1 -Because $run.Stderr
        $lines[$lines.Count - 1] | Should -Be 'DONE rc=1'
        $lines[$lines.Count - 2].StartsWith($script:RunnerJsonPrefix) | Should -BeTrue
        $final.success | Should -BeFalse
        $final.exit_code | Should -Be 1
        $final.stage | Should -Be 'build-mismatch'
        $final.failure_code | Should -Be 'build-mismatch'
        $final.game_build | Should -Be '187408'
        $final.nmspy | Should -Be '187080.0'
        $final.build_mismatch | Should -BeTrue
        $final.allow_build_mismatch | Should -BeFalse
        $run.Stderr | Should -Match 'Build_Mismatch: Game_Build 187408 has nmspy 187080\.0'
        Test-Path -LiteralPath $fixture.Output | Should -BeFalse
    }
}

Describe 'Probe runner Companion hint' {
    BeforeAll {
        # Process guards: the runner must not resolve or launch a Companion.
        # The injected process-list callback below is the only permitted
        # external process lookup for this run.
        Mock -ModuleName ProbeRun -CommandName Start-Process -MockWith {
            throw 'Probe runner must not call Start-Process'
        }
        Mock -ModuleName ProbeRun -CommandName Get-Process -MockWith {
            throw 'Probe runner must not call Get-Process outside the injected process list'
        }

        $script:HintFixture = New-ProbeFixture 'companion-hint'
        $script:HintBackupDir = Join-Path -Path $script:HintFixture.Root -ChildPath 'backups\NMS-20261206-010203'
        $script:HintBackupState = New-BackupState -Directory $script:HintBackupDir
        $script:HintProcessCalls = 0
        $doctor = New-DoctorFixture -Fixture $script:HintFixture -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $script:HintFixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = {
            param($Context)
            $script:HintProcessCalls++
            @()
        }
        $backupScript = {
            param($Context)
            $script:HintBackupState.Calls++
            $script:HintBackupState.Result
        }
        $parameters = New-ProbeRunParameters -Fixture $script:HintFixture `
            -Probes @('inventory_layout') -AllowBuildMismatch `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript
        $script:HintRun = Invoke-ProbeRunCaptured $parameters
        $script:HintLines = $script:HintRun.Stdout -split "\r?\n"
        $script:HintSessionDir = Join-Path -Path $script:HintFixture.Output -ChildPath '20261206T010203Z-ab12'
    }

    It 'prints the optional Companion command after creating the session stubs' {
        $script:HintRun.Result.Success | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $script:HintSessionDir -ChildPath 'session.json') -PathType Leaf |
            Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $script:HintSessionDir -ChildPath 'mods\inventory_layout.py') -PathType Leaf |
            Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $script:HintSessionDir -ChildPath 'mods\pymhf.toml') -PathType Leaf |
            Should -BeTrue

        $optional = @($script:HintLines | Where-Object { $_ -like 'OPTIONAL USER STEP:*' })
        $optional.Count | Should -Be 1
        $optional[0] | Should -Be 'OPTIONAL USER STEP: ./dev companion -Session 20261206T010203Z-ab12'

        $readyIndex = [Array]::IndexOf($script:HintLines,
            'Probe session is ready. The runner has not launched No Man''s Sky.')
        $optionalIndex = [Array]::IndexOf($script:HintLines, $optional[0])
        $userStepIndex = [Array]::IndexOf($script:HintLines, "USER STEP: $($script:HintRun.Result.UserStep)")
        $readyIndex | Should -BeGreaterOrEqual 0
        $optionalIndex | Should -BeGreaterThan $readyIndex `
            -Because 'the hint is printed only after the session stubs were created'
        $optionalIndex | Should -BeLessThan $userStepIndex
        $script:HintRun.Result.UserStep | Should -Be "pymhf run '$script:HintSessionDir\mods'" `
            -Because 'the optional hint does not replace the pyMHF USER STEP'
    }

    It 'keeps the successful runner exit code unchanged' {
        $script:HintRun.Result.Success | Should -BeTrue
        $script:HintRun.Result.ExitCode | Should -Be 0
        $script:HintRun.Stderr | Should -BeNullOrEmpty
        $script:HintBackupState.Calls | Should -Be 1
        $script:HintProcessCalls | Should -Be 1 `
            -Because 'the injected process-list precondition is the only process lookup'
        @($script:HintLines | Where-Object { $_ -like 'OPTIONAL USER STEP: ./dev companion*' }).Count |
            Should -Be 1
    }

    It 'quotes an argument that would need shell quoting if the helper permits one' {
        # Session ids are currently restricted to <yyyyMMddTHHmmssZ>-<4 hex>,
        # so the runner prints them verbatim. Exercise the helper directly for
        # the quoted branch that a future safe-id rule could reach.
        $quoted = InModuleScope -ModuleName ProbeRun -ScriptBlock {
            [pscustomobject]@{
                Safe       = Format-ProbeRunCommandArgument '20261206T010203Z-ab12'
                Spaced     = Format-ProbeRunCommandArgument 'session id'
                Apostrophe = Format-ProbeRunCommandArgument "O'Brien"
            }
        }

        $quoted.Safe | Should -Be "'20261206T010203Z-ab12'"
        $quoted.Spaced | Should -Be "'session id'"
        $quoted.Apostrophe | Should -Be "'O''Brien'"
    }
}

Describe 'Probe runner pyMHF config generation' {
    It 'writes the session config for <Name>' -ForEach @(
        @{
            Name             = 'a session path without an apostrophe'
            SessionDirectory = 'C:\Repos\NMS Mods\ISS - Inventory Search and Sort\probes\output\20261206T010203Z-ab12'
            ExpectedLogDir   = "'C:\Repos\NMS Mods\ISS - Inventory Search and Sort\probes\output\20261206T010203Z-ab12'"
        }
        @{
            Name             = 'a session path with an apostrophe'
            SessionDirectory = "C:\Repos\O'Brien\probes\output\20261206T010203Z-ab12"
            ExpectedLogDir   = '"C:\\Repos\\O''Brien\\probes\\output\\20261206T010203Z-ab12"'
        }
    ) {
        $case = $_
        $expected = (
            "[pymhf]`n" +
            "mod_dir = `"{CURR_DIR}`"`n" +
            "interactive_console = false`n" +
            "`n" +
            "[pymhf.logging]`n" +
            "shown = false`n" +
            "log_dir = $($case.ExpectedLogDir)`n" +
            "`n" +
            "[pymhf.gui]`n" +
            "shown = false`n"
        )
        New-ProbeRunPymhfConfig -SessionDirectory $case.SessionDirectory | Should -Be $expected
    }
}

Describe 'Probe runner venv USER STEP' {
    It 'prints one line with a literal $env:Path and the venv pymhf.exe command' {
        $fixture = New-ProbeFixture 'venv-user-step'
        $venvScripts = Join-Path -Path $fixture.Probes -ChildPath '.venv\Scripts'
        [void](Assert-SafeTestPath $venvScripts)
        [void][IO.Directory]::CreateDirectory($venvScripts)
        $venvPymhf = Join-Path -Path $venvScripts -ChildPath 'pymhf.exe'
        Write-Utf8NoBom -Path $venvPymhf -Content ''

        $backupDir = Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203'
        $backupState = New-BackupState -Directory $backupDir
        $doctor = New-DoctorFixture -Fixture $fixture `
            -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $fixture
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) @() }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -AllowBuildMismatch `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript

        $captured = Invoke-ProbeRunCaptured $parameters
        $lines = $captured.Stdout -split "\r?\n"
        $userSteps = @($lines | Where-Object { $_ -like 'USER STEP:*' })
        $sessionDir = Join-Path -Path $fixture.Output -ChildPath '20261206T010203Z-ab12'
        $expectedPymhf = "& '$venvPymhf' run '$sessionDir\mods'"
        $expectedCommand = "`$env:Path = '$venvScripts;' + `$env:Path; $expectedPymhf"
        $expectedLine = "USER STEP: $expectedCommand"

        $captured.Result.Success | Should -BeTrue
        $captured.Result.ExitCode | Should -Be 0
        $userSteps.Count | Should -Be 1
        $userSteps[0] | Should -Be $expectedLine
        $captured.Result.UserStep | Should -Be $expectedCommand

        # The line is one physical line and keeps $env:Path literal.
        @($userSteps[0] -split "\r?\n").Count | Should -Be 1
        $userSteps[0] | Should -Match ([regex]::Escape('$env:Path'))
        $userSteps[0] | Should -Match ([regex]::Escape($expectedPymhf))

        # No expansion of the current process PATH at generation time.
        $userSteps[0] | Should -Not -Match ([regex]::Escape(";$env:SystemRoot\system32"))
        $userSteps[0] | Should -Not -Match ([regex]::Escape(';C:\Windows\system32'))
        if (-not [string]::IsNullOrEmpty($env:Path)) {
            $userSteps[0] | Should -Not -Match ([regex]::Escape($env:Path))
        }
    }
}

Describe 'Probe runner -DryRun' {
    It 'runs every precondition except backup and writes nothing' {
        $fixture = New-ProbeFixture 'dry-run'
        [void][IO.Directory]::CreateDirectory($fixture.Output)
        $backupState = New-BackupState -Directory (Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203')
        $doctor = New-DoctorFixture -Fixture $fixture `
            -GameBuild '187408' -NmspyVersion '187080.0' -MatchesBuild $false
        $scan = New-ScanFixture -Fixture $fixture
        $processes = @()
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scan }
        $processScript = { param($Context) $processes }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -Probes @('inventory_layout') -AllowBuildMismatch -DryRun `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript

        $beforeFiles = @(Get-ChildItem -LiteralPath $fixture.Root -Recurse -File -Force |
            ForEach-Object {
                $relative = [IO.Path]::GetRelativePath($fixture.Root, $_.FullName)
                "$relative|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)"
            } | Sort-Object)

        $captured = Invoke-ProbeRunCaptured $parameters
        $lines = $captured.Stdout -split "\r?\n"

        $afterFiles = @(Get-ChildItem -LiteralPath $fixture.Root -Recurse -File -Force |
            ForEach-Object {
                $relative = [IO.Path]::GetRelativePath($fixture.Root, $_.FullName)
                "$relative|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)"
            } | Sort-Object)
        ($afterFiles -join "`n") | Should -Be ($beforeFiles -join "`n") `
            -Because '-DryRun must not create, modify, or delete any file under TestDrive'

        $captured.Result.Success | Should -BeTrue
        $captured.Result.ExitCode | Should -Be 0
        $captured.Result.DryRun | Should -BeTrue
        $captured.Result.BackupDirectory | Should -BeNullOrEmpty
        $backupState.Calls | Should -Be 0 -Because '-DryRun must not call the Save_Backup_Script'
        @(Get-ChildItem -LiteralPath $fixture.Output -Force).Count | Should -Be 0 `
            -Because '-DryRun must not create a session directory or files'
        $lines | Should -Contain 'DRY RUN: no backup, session directory, or game launch was performed.'
        $lines | Should -Contain 'Backup directory: skipped (-DryRun)'
        $lines | Should -Contain 'Would write session.json and 1 mod stub(s) with mods/pymhf.toml.'
        $lines | Should -Contain 'Build_Mismatch: true (Game_Build 187408, nmspy 187080.0)'
        @($lines | Where-Object { $_ -like 'OPTIONAL USER STEP:*' }).Count | Should -Be 0 `
            -Because '-DryRun must not emit a Companion hint implying a session exists'

        $userSteps = @($lines | Where-Object { $_ -like 'USER STEP:*' })
        $userSteps.Count | Should -Be 1
        $expected = "./dev probe-run -Probes 'inventory_layout' -AllowBuildMismatch"
        $userSteps[0] | Should -Be "USER STEP: $expected"
        $captured.Result.UserStep | Should -Be $expected
    }
}

Describe 'Probe runner protected output path' {
    It 'rejects a session output root inside the saves folder and writes nothing' {
        $fixture = New-ProbeFixture 'protected-saves-output'
        $outputInsideSaves = Join-Path -Path $fixture.SavesDir -ChildPath 'probes\output'
        [void](Assert-SafeTestPath $outputInsideSaves)
        $backupState = New-BackupState -Directory (Join-Path -Path $fixture.Root -ChildPath 'backups\NMS-20261206-010203')
        $doctor = New-DoctorFixture -Fixture $fixture
        $scan = New-ScanFixture -Fixture $fixture
        $scanState = @{ Calls = 0 }
        $processes = @()
        $doctorScript = { param($Context) $doctor }
        $sigscanScript = { param($Context) $scanState.Calls++; $scan }
        $processScript = { param($Context) $processes }
        $backupScript = { param($Context) $backupState.Calls++; $backupState.Result }
        $parameters = New-ProbeRunParameters -Fixture $fixture `
            -DoctorScript $doctorScript -SigscanScript $sigscanScript `
            -ProcessListScript $processScript -BackupScript $backupScript
        $parameters.ProbeOutputRoot = $outputInsideSaves

        $captured = Invoke-ProbeRunCaptured $parameters

        $captured.Result.Success | Should -BeFalse
        $captured.Result.ExitCode | Should -Be 1
        $captured.Result.Reason | Should -Match 'refusing probe output:'
        $captured.Result.Reason | Should -Match ([regex]::Escape($fixture.SavesDir))
        Test-Path -LiteralPath $outputInsideSaves | Should -BeFalse
        $scanState.Calls | Should -Be 0 -Because 'the output path guard runs before sigscan'
        $backupState.Calls | Should -Be 0
    }
}

Describe 'Suite safety guard' {
    It 'never resolved a test path under the real save folder' {
        $script:ResolvedPaths.Count | Should -BeGreaterThan 0
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealSavesRoot | Should -BeFalse `
                -Because "test path '$path' must stay out of the real saves"
        }
    }

    It 'never resolved a test path under the real backup folder' {
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealBackupRoot | Should -BeFalse `
                -Because "test path '$path' must stay out of the real save backups"
        }
    }

    It 'never resolved a test path under the real game folder' {
        if ($null -eq $script:RealGameRoot) {
            Set-ItResult -Skipped -Because '.iss/local.toml has no game_dir on this machine'
            return
        }
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealGameRoot | Should -BeFalse `
                -Because "test path '$path' must stay out of the game install"
        }
    }

    It 'kept every test path under TestDrive' {
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:TestDriveRoot | Should -BeTrue `
                -Because "test path '$path' must stay in TestDrive"
        }
    }
}
