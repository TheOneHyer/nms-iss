#Requires -Version 7
# Pester 5 tests for the Save_Backup_Script (tools/backup-saves.ps1) and its
# reusable core (tools/lib/SaveBackup.psm1).
# Requirements 15.1-15.7 and 19.1-19.3.
#
# Every path is created under $TestDrive. The suite guard in BeforeAll and the
# final Describe fail if any test path resolves under the real save folder
# (%APPDATA%\HelloGames\NMS) or the game folder recorded in .iss/local.toml.
# The real save and game folders are never enumerated, read, or written.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:ScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\backup-saves.ps1'
    $script:ModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\SaveBackup.psm1'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path

    Import-Module -Name $script:ModulePath -Force

    $script:RealSavesRoot = if ($env:APPDATA) {
        Join-Path -Path $env:APPDATA -ChildPath 'HelloGames\NMS'
    }
    else {
        Join-Path -Path $HOME -ChildPath 'AppData\Roaming\HelloGames\NMS'
    }
    # Reading .iss/local.toml is read-only and only supplies a path string for
    # the guard; the game folder itself is never accessed.
    $script:RealGameRoot = Get-LocalGameDirectory -Path (Join-Path -Path $script:RepoRoot -ChildPath '.iss\local.toml')
    $script:ResolvedPaths = [System.Collections.Generic.List[string]]::new()

    # Table-driven fake st_* folders. Each entry is copied and verified.
    $script:SaveTreeCases = @(
        @{ Folder = 'st_1001'; Files = @('save.hg', 'mf_save.hg', 'accountdata.hg') }
        @{ Folder = 'st_2002'; Files = @('save.hg', 'mf_save.hg', 'accountdata.hg') }
    )
    $script:CopyCases = @(
        foreach ($case in $script:SaveTreeCases) {
            foreach ($file in $case.Files) {
                @{
                    Folder  = $case.Folder
                    Name    = $file
                    Content = "ISS test payload $($case.Folder)\$file"
                }
            }
        }
    )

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
            lands under the real save/game folders.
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

    function New-FakeSaveTree {
        param([Parameter(Mandatory)][string]$Root)

        $safeRoot = Assert-SafeTestPath $Root
        foreach ($case in $script:CopyCases) {
            $dir = Join-Path -Path $safeRoot -ChildPath $case.Folder
            [void][IO.Directory]::CreateDirectory($dir)
            $file = Assert-SafeTestPath (Join-Path -Path $dir -ChildPath $case.Name)
            [IO.File]::WriteAllText($file, [string]$case.Content, [Text.UTF8Encoding]::new($false))
        }
    }

    $script:FakeAppData = New-TestDirectory 'fake-appdata'
    $script:FakeHome = New-TestDirectory 'fake-home'
    $script:FakeTemp = New-TestDirectory 'fake-temp'

    function Invoke-Pwsh {
        <#
        .SYNOPSIS
            Runs 64-bit pwsh with a real argument list, a timeout, and a
            TestDrive-only environment for APPDATA/USERPROFILE/TEMP.
        #>
        param(
            [Parameter(Mandatory)][string[]]$ArgumentList,
            [int]$TimeoutMs = 60000
        )

        $psi = [System.Diagnostics.ProcessStartInfo]::new($script:Pwsh)
        foreach ($arg in $ArgumentList) { [void]$psi.ArgumentList.Add($arg) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
        $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
        $psi.WorkingDirectory = $script:RepoRoot
        $psi.Environment['APPDATA'] = $script:FakeAppData
        $psi.Environment['USERPROFILE'] = $script:FakeHome
        $psi.Environment['TEMP'] = $script:FakeTemp
        $psi.Environment['TMP'] = $script:FakeTemp

        $started = Get-Date
        $p = [System.Diagnostics.Process]::Start($psi)
        $out = $p.StandardOutput.ReadToEndAsync()
        $err = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit($TimeoutMs)) {
            try { $p.Kill($true) } catch { $null = $_ }
            return [pscustomobject]@{
                TimedOut = $true
                ExitCode = -1
                Stdout   = ''
                Stderr   = ''
                Started  = $started
                Finished = Get-Date
            }
        }
        $p.WaitForExit()
        return [pscustomobject]@{
            TimedOut = $false
            ExitCode = $p.ExitCode
            Stdout   = $out.Result
            Stderr   = $err.Result
            Started  = $started
            Finished = Get-Date
        }
    }

    function Invoke-BackupScript {
        param(
            [Parameter(Mandatory)][string]$SavesRoot,
            [Parameter(Mandatory)][string]$BackupRoot,
            [Parameter(Mandatory)][string]$WorkRoot
        )

        $saves = Assert-SafeTestPath $SavesRoot
        $backup = Assert-SafeTestPath $BackupRoot
        $work = Assert-SafeTestPath $WorkRoot
        $log = Assert-SafeTestPath (Join-Path -Path $work -ChildPath 'backup-saves.log')

        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $script:ScriptPath,
            '-SavesRoot', $saves,
            '-BackupRoot', $backup,
            '-LogPath', $log
        )
        return Invoke-Pwsh -ArgumentList $argList
    }

    function ConvertTo-PSLiteral([string]$Value) {
        return "'" + $Value.Replace("'", "''") + "'"
    }

    function Invoke-HashFaultBackup {
        <#
        .SYNOPSIS
            Runs the real Invoke-SaveBackup in a child pwsh with Get-FileHash
            replaced by a deterministic fault: copy hashes are all-zero, so
            verification fails and the process exits with the result code.
        #>
        param(
            [Parameter(Mandatory)][string]$SavesRoot,
            [Parameter(Mandatory)][string]$BackupRoot,
            [Parameter(Mandatory)][string]$WorkRoot
        )

        $saves = Assert-SafeTestPath $SavesRoot
        $backup = Assert-SafeTestPath $BackupRoot
        $work = Assert-SafeTestPath $WorkRoot
        $log = Assert-SafeTestPath (Join-Path -Path $work -ChildPath 'hash-fault.log')
        $local = Assert-SafeTestPath (Join-Path -Path $work -ChildPath 'absent-local.toml')

        $moduleLiteral = ConvertTo-PSLiteral $script:ModulePath
        $repoLiteral = ConvertTo-PSLiteral $script:RepoRoot
        $savesLiteral = ConvertTo-PSLiteral $saves
        $backupLiteral = ConvertTo-PSLiteral $backup
        $localLiteral = ConvertTo-PSLiteral $local
        $logLiteral = ConvertTo-PSLiteral $log

        $command = @"
`$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Import-Module -Name $moduleLiteral -Force
function Get-FileHash {
    param(
        [string]`$LiteralPath,
        [string]`$Algorithm = 'SHA256'
    )
    if (`$LiteralPath -like '*\BackupTarget\*') {
        return [pscustomobject]@{
            Algorithm = `$Algorithm
            Hash      = ('0' * 64)
            Path      = `$LiteralPath
        }
    }
    Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath `$LiteralPath -Algorithm `$Algorithm
}
`$result = Invoke-SaveBackup -SavesRoot $savesLiteral -BackupRoot $backupLiteral -RepoRoot $repoLiteral -LocalConfigPath $localLiteral -LogPath $logLiteral
[Console]::Out.WriteLine('failure=' + `$result.FailureReason)
exit `$result.ExitCode
"@

        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-Command', $command
        )
        return Invoke-Pwsh -ArgumentList $argList
    }
}

AfterAll {
    Remove-Module -Name SaveBackup -Force -ErrorAction SilentlyContinue
}

Describe 'Save_Backup_Script copy, naming, and manifest' {
    BeforeAll {
        $script:CopyRoot = New-TestDirectory 'copy-case'
        $script:CopySaves = Join-Path -Path $script:CopyRoot -ChildPath 'saves'
        $script:CopyBackupRoot = Join-Path -Path $script:CopyRoot -ChildPath 'backups'
        New-FakeSaveTree -Root $script:CopySaves

        $script:CopyRun = Invoke-BackupScript `
            -SavesRoot $script:CopySaves `
            -BackupRoot $script:CopyBackupRoot `
            -WorkRoot $script:CopyRoot
        $script:CopyBackupDirs = @(
            if (Test-Path -LiteralPath $script:CopyBackupRoot -PathType Container) {
                Get-ChildItem -LiteralPath $script:CopyBackupRoot -Directory -Force
            }
        )
        $script:CopyBackupDir = $script:CopyBackupDirs | Select-Object -First 1
        $script:CopyManifestJson = $null
        $script:CopyManifest = if ($null -ne $script:CopyBackupDir) {
            $manifestPath = Join-Path -Path $script:CopyBackupDir.FullName -ChildPath 'backup-manifest.json'
            if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
                $script:CopyManifestJson = Get-Content -LiteralPath $manifestPath -Raw
                $script:CopyManifestJson | ConvertFrom-Json
            }
            else {
                $null
            }
        }
        else {
            $null
        }
    }

    It 'exits 0 and reports that every hash matched' {
        $script:CopyRun.TimedOut | Should -BeFalse
        $script:CopyRun.ExitCode | Should -Be 0 -Because $script:CopyRun.Stderr
        $script:CopyRun.Stdout | Should -Match 'all SHA-256 hashes matched'
        $script:CopyRun.Stdout | Should -Match 'DONE rc=0'
    }

    It 'creates exactly one NMS-yyyyMMdd-HHmmss backup directory' {
        $script:CopyBackupDirs.Count | Should -Be 1
        $name = $script:CopyBackupDir.Name
        $name | Should -Match '^NMS-\d{8}-\d{6}$'

        $stamp = [datetime]::ParseExact(
            $name.Substring(4),
            'yyyyMMdd-HHmmss',
            [Globalization.CultureInfo]::InvariantCulture
        )
        $stamp | Should -BeGreaterOrEqual $script:CopyRun.Started.AddSeconds(-2)
        $stamp | Should -BeLessOrEqual $script:CopyRun.Finished.AddSeconds(2)
    }

    It 'copies every fake save file byte-for-byte' {
        foreach ($case in $script:CopyCases) {
            $relative = Join-Path -Path $case.Folder -ChildPath $case.Name
            $source = Join-Path -Path $script:CopySaves -ChildPath $relative
            $copy = Join-Path -Path $script:CopyBackupDir.FullName -ChildPath $relative

            Test-Path -LiteralPath $copy -PathType Leaf | Should -BeTrue -Because $relative
            $sourceHex = [Convert]::ToHexString([IO.File]::ReadAllBytes($source))
            $copyHex = [Convert]::ToHexString([IO.File]::ReadAllBytes($copy))
            $copyHex | Should -Be $sourceHex -Because $relative
        }
    }

    It 'writes a schema-1 SHA-256 manifest for the whole tree' {
        $script:CopyManifest | Should -Not -BeNullOrEmpty
        $script:CopyManifest.schema | Should -Be 1
        $script:CopyManifest.algorithm | Should -Be 'SHA256'
        $script:CopyManifest.all_hashes_matched | Should -BeTrue
        $script:CopyManifest.source_root | Should -Be $script:CopySaves
        $script:CopyManifest.backup_dir | Should -Be $script:CopyBackupDir.FullName
        $script:CopyManifestJson | Should -Match '"created_at"\s*:\s*"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z"'
        @($script:CopyManifest.files).Count | Should -Be $script:CopyCases.Count
    }

    It 'records every fake save file with size, SHA-256, and verified=true' {
        foreach ($case in $script:CopyCases) {
            $relative = Join-Path -Path $case.Folder -ChildPath $case.Name
            $record = @($script:CopyManifest.files) | Where-Object { $_.relative_path -eq $relative }
            $record | Should -Not -BeNullOrEmpty -Because $relative
            $record.verified | Should -BeTrue -Because $relative

            $source = Join-Path -Path $script:CopySaves -ChildPath $relative
            $copy = Join-Path -Path $script:CopyBackupDir.FullName -ChildPath $relative
            $expectedHash = (Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash

            $record.size | Should -Be ([IO.FileInfo]::new($source).Length) -Because $relative
            $record.sha256 | Should -Be $expectedHash -Because $relative
            (Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash | Should -Be $expectedHash -Because $relative
        }
    }
}

Describe 'Existing backup preservation' {
    It 'keeps a pre-existing same-second backup and writes a -2 directory' {
        $root = New-TestDirectory 'same-second'
        $saves = Join-Path -Path $root -ChildPath 'saves'
        $backupRoot = Join-Path -Path $root -ChildPath 'backups'
        New-FakeSaveTree -Root $saves
        [void][IO.Directory]::CreateDirectory($backupRoot)

        # Cover every second the child process could stamp, so the collision is
        # deterministic even if the clock ticks between launch and naming.
        $now = Get-Date
        $existingNames = @(for ($i = 0; $i -le 10; $i++) {
                'NMS-' + $now.AddSeconds($i).ToString('yyyyMMdd-HHmmss')
            })
        $existingNames = @($existingNames | Select-Object -Unique)
        foreach ($name in $existingNames) {
            $dir = Join-Path -Path $backupRoot -ChildPath $name
            [void][IO.Directory]::CreateDirectory($dir)
            [IO.File]::WriteAllText((Join-Path -Path $dir -ChildPath 'keep.txt'), $name)
        }

        $result = Invoke-BackupScript -SavesRoot $saves -BackupRoot $backupRoot -WorkRoot $root

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        foreach ($name in $existingNames) {
            $dir = Join-Path -Path $backupRoot -ChildPath $name
            Get-Content -LiteralPath (Join-Path -Path $dir -ChildPath 'keep.txt') -Raw | Should -Be $name
        }

        $created = @(Get-ChildItem -LiteralPath $backupRoot -Directory -Force |
                Where-Object { $_.Name -notin $existingNames })
        $created.Count | Should -Be 1
        $created[0].Name | Should -Match '^NMS-\d{8}-\d{6}-2$'
        $created[0].Name.Substring(0, $created[0].Name.Length - 2) | Should -BeIn $existingNames
    }
}

Describe 'Failure paths' {
    It 'exits non-zero and creates nothing when the saves folder is missing' {
        $root = New-TestDirectory 'missing-saves'
        $saves = Join-Path -Path $root -ChildPath 'saves-do-not-exist'
        $backupRoot = Join-Path -Path $root -ChildPath 'backups'

        $result = Invoke-BackupScript -SavesRoot $saves -BackupRoot $backupRoot -WorkRoot $root

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $result.Stderr | Should -Match 'saves folder not found'
        $result.Stdout | Should -Match 'DONE rc=1'
        Test-Path -LiteralPath $backupRoot | Should -BeFalse
    }

    It 'refuses a backup root inside the saves root' {
        $root = New-TestDirectory 'refused-backup-root'
        $saves = Join-Path -Path $root -ChildPath 'saves'
        $backupRoot = Join-Path -Path $saves -ChildPath 'backups'
        New-FakeSaveTree -Root $saves

        $result = Invoke-BackupScript -SavesRoot $saves -BackupRoot $backupRoot -WorkRoot $root

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $result.Stderr | Should -Match 'inside the saves folder'
        $result.Stdout | Should -Match 'DONE rc=1'
        Test-Path -LiteralPath $backupRoot | Should -BeFalse
    }

    It 'exits non-zero and records a manifest when a copy hash does not match' {
        $root = New-TestDirectory 'hash-mismatch'
        $saves = Join-Path -Path $root -ChildPath 'saves'
        $backupRoot = Join-Path -Path $root -ChildPath 'BackupTarget'
        New-FakeSaveTree -Root $saves

        $result = Invoke-HashFaultBackup -SavesRoot $saves -BackupRoot $backupRoot -WorkRoot $root

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $result.Stdout | Should -Match 'failure=hash verification failed'
        $result.Stdout | Should -Match 'MISMATCH'

        $backupDirs = @(Get-ChildItem -LiteralPath $backupRoot -Directory -Force)
        $backupDirs.Count | Should -Be 1
        $manifest = Get-Content -LiteralPath (Join-Path -Path $backupDirs[0].FullName -ChildPath 'backup-manifest.json') -Raw | ConvertFrom-Json
        $manifest.all_hashes_matched | Should -BeFalse
        @($manifest.files).Count | Should -Be $script:CopyCases.Count
        @($manifest.files | Where-Object { -not $_.verified }).Count | Should -Be $script:CopyCases.Count

        # The copy itself happened; only verification failed.
        foreach ($case in $script:CopyCases) {
            $copy = Join-Path -Path $backupDirs[0].FullName -ChildPath (Join-Path -Path $case.Folder -ChildPath $case.Name)
            Test-Path -LiteralPath $copy -PathType Leaf | Should -BeTrue
        }
    }
}

Describe 'Suite safety guard' {
    It 'never resolved a test path under the real save folder' {
        $script:ResolvedPaths.Count | Should -BeGreaterThan 0
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealSavesRoot | Should -BeFalse -Because "test path '$path' must stay out of the real saves"
        }
    }

    It 'never resolved a test path under the real game folder' {
        if ($null -eq $script:RealGameRoot) {
            Set-ItResult -Skipped -Because '.iss/local.toml has no game_dir on this machine'
            return
        }
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealGameRoot | Should -BeFalse -Because "test path '$path' must stay out of the game install"
        }
    }

    It 'kept every test path under TestDrive' {
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:TestDriveRoot | Should -BeTrue -Because "test path '$path' must stay in TestDrive"
        }
    }
}
