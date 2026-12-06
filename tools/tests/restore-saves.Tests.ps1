#Requires -Version 7
# Pester 5 tests for the Save_Restore_Script (tools/restore-saves.ps1) and its
# reusable core (tools/lib/SaveRestore.psm1).
# Requirements 16.1-16.4 and 19.1-19.3.
#
# Every path is created under $TestDrive. The suite guard in BeforeAll and the
# final Describe fail if any test path resolves under the real save folder
# (%APPDATA%\HelloGames\NMS), the default backup folder
# (%USERPROFILE%\NMS-Save-Backups), or the game folder recorded in
# .iss/local.toml. The real save, backup, and game folders are never
# enumerated, read, or written. Child processes receive TestDrive-only
# APPDATA/USERPROFILE/TEMP/TMP values and explicit paths for every invocation.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:RestoreScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\restore-saves.ps1'
    $script:BackupScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\backup-saves.ps1'
    $script:BackupModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\SaveBackup.psm1'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path

    # Importing SaveBackup supplies only the read-only local.toml reader used by
    # the suite guard; the game folder itself is never accessed.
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

    # The backup state and the current state contain the same relative paths
    # with different bytes, so a restore must replace every file and a
    # pre-restore backup must contain the pre-restore bytes.
    $script:SaveFiles = @(
        'st_1001\save.hg'
        'st_1001\mf_save.hg'
        'st_1001\accountdata.hg'
        'st_1001\mf_accountdata.hg'
        'st_2002\save.hg'
        'st_2002\mf_save.hg'
        'st_2002\accountdata.hg'
        'st_2002\mf_accountdata.hg'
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
            lands under the real save, default backup, or game folders.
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

    function New-FakeSaveTree {
        param(
            [Parameter(Mandatory)][string]$Root,
            [Parameter(Mandatory)][ValidateSet('backup', 'current')][string]$State
        )

        $safeRoot = Assert-SafeTestPath $Root
        foreach ($relative in $script:SaveFiles) {
            $path = Assert-SafeTestPath (Join-Path -Path $safeRoot -ChildPath $relative)
            [void][IO.Directory]::CreateDirectory((Split-Path -Parent $path))
            $content = "ISS restore test $State payload`r`n$relative`r`n" + ('x' * 64) + "`r`n"
            [IO.File]::WriteAllText($path, $content, [Text.UTF8Encoding]::new($false))
        }
    }

    function Copy-TestTree {
        param(
            [Parameter(Mandatory)][string]$Source,
            [Parameter(Mandatory)][string]$Destination
        )

        $src = Assert-SafeTestPath $Source
        $dst = Assert-SafeTestPath $Destination
        if (-not [IO.Directory]::Exists($src)) { throw "copy source not found: '$src'" }

        [void][IO.Directory]::CreateDirectory($dst)
        foreach ($dir in [IO.Directory]::EnumerateDirectories($src, '*', [IO.SearchOption]::AllDirectories)) {
            $relative = [IO.Path]::GetRelativePath($src, $dir)
            $target = Assert-SafeTestPath (Join-Path -Path $dst -ChildPath $relative)
            [void][IO.Directory]::CreateDirectory($target)
        }
        foreach ($file in [IO.Directory]::EnumerateFiles($src, '*', [IO.SearchOption]::AllDirectories)) {
            $relative = [IO.Path]::GetRelativePath($src, $file)
            $target = Assert-SafeTestPath (Join-Path -Path $dst -ChildPath $relative)
            [void][IO.Directory]::CreateDirectory((Split-Path -Parent $target))
            [IO.File]::Copy($file, $target, $false)
        }
    }

    function Get-TreeStateSnapshot {
        <#
        .SYNOPSIS
            Returns a deterministic path/type/size/SHA-256 snapshot of a tree.
        #>
        param(
            [Parameter(Mandatory)][string]$Root,
            [string[]]$ExcludeRelativePaths = @()
        )

        $full = Assert-SafeTestPath $Root
        if (-not [IO.Directory]::Exists($full)) { return 'ROOT-MISSING' }

        $lines = [System.Collections.Generic.List[string]]::new()
        $lines.Add('ROOT-EXISTS')

        $directories = @(
            [IO.Directory]::EnumerateDirectories($full, '*', [IO.SearchOption]::AllDirectories) |
                ForEach-Object { [IO.Path]::GetRelativePath($full, $_) } | Sort-Object
        )
        foreach ($relative in $directories) {
            $lines.Add('dir|' + $relative)
        }

        $files = @(
            [IO.Directory]::EnumerateFiles($full, '*', [IO.SearchOption]::AllDirectories) |
                ForEach-Object { [IO.Path]::GetRelativePath($full, $_) } | Sort-Object
        )
        foreach ($relative in $files) {
            if ($ExcludeRelativePaths -contains $relative) { continue }
            $path = Join-Path -Path $full -ChildPath $relative
            $length = [IO.FileInfo]::new($path).Length
            $hash = (Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            $lines.Add(('file|{0}|{1}|{2}' -f $relative, $length, $hash))
        }
        return ($lines -join "`n")
    }

    function Invoke-Pwsh {
        <#
        .SYNOPSIS
            Runs 64-bit pwsh with a real argument list, a timeout, optional
            redirected stdin, and a TestDrive-only process environment.
        #>
        param(
            [Parameter(Mandatory)][string[]]$ArgumentList,
            [string]$StdinText = $null,
            [int]$TimeoutMs = 60000
        )

        $psi = [System.Diagnostics.ProcessStartInfo]::new($script:Pwsh)
        foreach ($arg in $ArgumentList) { [void]$psi.ArgumentList.Add($arg) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $true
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
        try {
            if ($null -ne $StdinText) { $p.StandardInput.Write($StdinText) }
        }
        finally {
            $p.StandardInput.Close()
        }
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

    function Invoke-RestoreScript {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [string]$ConfirmPhrase,
            [switch]$UseConfirmSwitch,
            [string]$StdinText
        )

        $backup = Assert-SafeTestPath $Fixture.BackupDir
        $saves = Assert-SafeTestPath $Fixture.Saves
        $preBackup = Assert-SafeTestPath $Fixture.PreBackupRoot
        $log = Assert-SafeTestPath (Join-Path -Path $Fixture.Root -ChildPath 'restore-saves.log')

        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $script:RestoreScriptPath,
            '-BackupDir', $backup,
            '-SavesRoot', $saves,
            '-BackupRoot', $preBackup,
            '-LogPath', $log
        )
        if ($PSBoundParameters.ContainsKey('ConfirmPhrase')) {
            $argList += @('-ConfirmPhrase', $ConfirmPhrase)
        }
        if ($UseConfirmSwitch) { $argList += '-Confirm' }

        $stdin = if ($PSBoundParameters.ContainsKey('StdinText')) { $StdinText } else { $null }
        return Invoke-Pwsh -ArgumentList $argList -StdinText $stdin
    }

    function Copy-BackupFixture {
        <#
        .SYNOPSIS
            Copies the template backup and updates its recorded backup_dir.
        #>
        param([Parameter(Mandatory)][string]$Destination)

        Copy-TestTree -Source $script:BackupTemplateDir -Destination $Destination
        $manifestPath = Assert-SafeTestPath (Join-Path -Path $Destination -ChildPath 'backup-manifest.json')
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
        $manifest.backup_dir = $Destination
        $json = ($manifest | ConvertTo-Json -Depth 5) + [Environment]::NewLine
        [IO.File]::WriteAllText($manifestPath, $json, [Text.UTF8Encoding]::new($false))
    }

    function New-RestoreFixture {
        param([Parameter(Mandatory)][string]$Name)

        $root = New-TestDirectory $Name
        $saves = Join-Path -Path $root -ChildPath 'saves'
        $backupDir = Join-Path -Path $root -ChildPath 'backup\NMS-20260101-000000'
        $preBackupRoot = Join-Path -Path $root -ChildPath 'pre-restore'

        New-FakeSaveTree -Root $saves -State 'current'
        Copy-BackupFixture -Destination $backupDir

        return [pscustomobject]@{
            Root          = $root
            Saves         = $saves
            BackupDir     = $backupDir
            PreBackupRoot = $preBackupRoot
        }
    }

    function Assert-NoChanges {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [Parameter(Mandatory)][object]$Result,
            [Parameter(Mandatory)][string]$BeforeSnapshot,
            [Parameter(Mandatory)][string]$ExpectedDetail
        )

        $Result.TimedOut | Should -BeFalse
        $Result.ExitCode | Should -Be 0 -Because ($Result.Stdout + [Environment]::NewLine + $Result.Stderr)
        $Result.Stdout | Should -Match 'Restore cancelled'
        $Result.Stdout | Should -Match $ExpectedDetail
        $Result.Stdout | Should -Match 'DONE rc=0'
        (Get-TreeStateSnapshot -Root $Fixture.Saves) | Should -Be $BeforeSnapshot
        Test-Path -LiteralPath $Fixture.PreBackupRoot | Should -BeFalse
    }

    function Assert-FailedNoChanges {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [Parameter(Mandatory)][object]$Result,
            [Parameter(Mandatory)][string]$BeforeSnapshot,
            [Parameter(Mandatory)][string]$ExpectedMessage
        )

        $combined = $Result.Stdout + [Environment]::NewLine + $Result.Stderr
        $Result.TimedOut | Should -BeFalse
        $Result.ExitCode | Should -Be 1 -Because $combined
        $Result.Stdout | Should -Match 'Restore FAILED'
        $Result.Stdout | Should -Match 'DONE rc=1'
        $combined | Should -Match $ExpectedMessage
        (Get-TreeStateSnapshot -Root $Fixture.Saves) | Should -Be $BeforeSnapshot
        Test-Path -LiteralPath $Fixture.PreBackupRoot | Should -BeFalse
    }

    function Assert-RestoreSucceeded {
        param(
            [Parameter(Mandatory)][object]$Fixture,
            [Parameter(Mandatory)][object]$Result,
            [Parameter(Mandatory)][string]$BeforeSnapshot
        )

        $combined = $Result.Stdout + [Environment]::NewLine + $Result.Stderr
        $Result.TimedOut | Should -BeFalse
        $Result.ExitCode | Should -Be 0 -Because $combined
        $Result.Stdout | Should -Match 'Pre-restore backup completed successfully\.'
        $Result.Stdout | Should -Match 'Restore verification: all \d+ file\(s\) matched the backup\.'
        $Result.Stdout | Should -Match 'Restore complete: \d+ file\(s\) restored'
        $Result.Stdout | Should -Match 'DONE rc=0'

        $preDirs = @(Get-ChildItem -LiteralPath $Fixture.PreBackupRoot -Directory -Force)
        $preDirs.Count | Should -Be 1
        $preDir = $preDirs[0].FullName
        $preDirs[0].Name | Should -Match '^NMS-\d{8}-\d{6}(-\d+)?$'

        $manifestPath = Join-Path -Path $preDir -ChildPath 'backup-manifest.json'
        Test-Path -LiteralPath $manifestPath -PathType Leaf | Should -BeTrue
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
        $manifest.all_hashes_matched | Should -BeTrue
        $manifest.source_root | Should -Be $Fixture.Saves
        $manifest.backup_dir | Should -Be $preDir
        @($manifest.files).Count | Should -Be $script:SaveFiles.Count

        # The pre-restore backup must contain the bytes that were in the saves
        # before the restore. If it had been taken after any restore write, it
        # would contain the selected backup's bytes instead.
        $preBackupState = Get-TreeStateSnapshot -Root $preDir -ExcludeRelativePaths @('backup-manifest.json')
        $preBackupState | Should -Be $BeforeSnapshot

        # Restore writes only the selected backup's files, so the resulting
        # saves tree must match the source backup apart from its manifest.
        $restoredState = Get-TreeStateSnapshot -Root $Fixture.Saves
        $backupState = Get-TreeStateSnapshot -Root $Fixture.BackupDir -ExcludeRelativePaths @('backup-manifest.json')
        $restoredState | Should -Be $backupState
        $restoredState | Should -Not -Be $BeforeSnapshot

        $preIndex = $Result.Stdout.IndexOf('Pre-restore backup completed successfully.')
        $restoreIndex = $Result.Stdout.IndexOf('Restored 1/')
        $preIndex | Should -BeGreaterOrEqual 0
        $restoreIndex | Should -BeGreaterOrEqual 0
        $preIndex | Should -BeLessThan $restoreIndex
    }

    $script:FakeAppData = New-TestDirectory 'fake-appdata'
    $script:FakeHome = New-TestDirectory 'fake-home'
    $script:FakeTemp = New-TestDirectory 'fake-temp'

    # Build one valid backup with the real backup script, then copy it for each
    # restore case. This keeps the restore tests independent of hand-built
    # manifest assumptions while still using TestDrive only.
    $script:TemplateRoot = New-TestDirectory 'fixture-template'
    $templateSource = Join-Path -Path $script:TemplateRoot -ChildPath 'source-saves'
    $templateBackupRoot = Join-Path -Path $script:TemplateRoot -ChildPath 'backup-root'
    $templateLog = Assert-SafeTestPath (Join-Path -Path $script:TemplateRoot -ChildPath 'template-backup.log')
    New-FakeSaveTree -Root $templateSource -State 'backup'

    $templateArgs = @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', $script:BackupScriptPath,
        '-SavesRoot', (Assert-SafeTestPath $templateSource),
        '-BackupRoot', (Assert-SafeTestPath $templateBackupRoot),
        '-LogPath', $templateLog
    )
    $templateRun = Invoke-Pwsh -ArgumentList $templateArgs
    if ($templateRun.TimedOut -or $templateRun.ExitCode -ne 0) {
        throw "backup fixture creation failed (exit $($templateRun.ExitCode)):`n$($templateRun.Stdout)`n$($templateRun.Stderr)"
    }
    $templateDirs = @(Get-ChildItem -LiteralPath $templateBackupRoot -Directory -Force)
    if ($templateDirs.Count -ne 1) {
        throw "backup fixture creation produced $($templateDirs.Count) backup directories"
    }
    $script:BackupTemplateDir = $templateDirs[0].FullName
}

AfterAll {
    Remove-Module -Name SaveBackup -Force -ErrorAction SilentlyContinue
}

Describe 'Restore confirmation gating' {
    It 'leaves saves unchanged when no confirmation is supplied' {
        $fixture = New-RestoreFixture 'cancel-no-confirmation'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        $result = Invoke-RestoreScript -Fixture $fixture

        Assert-NoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedDetail 'confirmation is required'
    }

    It 'leaves saves unchanged when -ConfirmPhrase is not RESTORE' {
        $fixture = New-RestoreFixture 'cancel-wrong-phrase'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        $result = Invoke-RestoreScript -Fixture $fixture -ConfirmPhrase 'restore'

        Assert-NoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedDetail 'supplied confirmation phrase did not match'
    }

    It 'leaves saves unchanged when -Confirm reads a phrase other than RESTORE' {
        $fixture = New-RestoreFixture 'cancel-wrong-typed'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        $result = Invoke-RestoreScript -Fixture $fixture -UseConfirmSwitch -StdinText "restore`r`n"

        Assert-NoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedDetail 'typed confirmation did not match'
    }
}

Describe 'Restore confirmed with -ConfirmPhrase RESTORE' {
    BeforeAll {
        $script:PhraseFixture = New-RestoreFixture 'confirmed-phrase'
        $script:PhraseBefore = Get-TreeStateSnapshot -Root $script:PhraseFixture.Saves
        $script:PhraseResult = Invoke-RestoreScript -Fixture $script:PhraseFixture -ConfirmPhrase 'RESTORE'
    }

    It 'backs up the current saves before any write and restores every selected file' {
        Assert-RestoreSucceeded -Fixture $script:PhraseFixture -Result $script:PhraseResult -BeforeSnapshot $script:PhraseBefore
    }
}

Describe 'Restore confirmed with -Confirm and typed RESTORE' {
    BeforeAll {
        $script:TypedFixture = New-RestoreFixture 'confirmed-typed'
        $script:TypedBefore = Get-TreeStateSnapshot -Root $script:TypedFixture.Saves
        $script:TypedResult = Invoke-RestoreScript -Fixture $script:TypedFixture -UseConfirmSwitch -StdinText "RESTORE`r`n"
    }

    It 'accepts the typed phrase and performs the same verified restore' {
        Assert-RestoreSucceeded -Fixture $script:TypedFixture -Result $script:TypedResult -BeforeSnapshot $script:TypedBefore
    }
}

Describe 'Restore failure paths' {
    It 'exits non-zero and changes nothing when a backup file is corrupted' {
        $fixture = New-RestoreFixture 'corrupt-backup-file'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        # Keep the file size unchanged so the manifest's size check passes and
        # the SHA-256 check is the failure that stops the restore.
        $victim = Assert-SafeTestPath (Join-Path -Path $fixture.BackupDir -ChildPath 'st_1001\save.hg')
        $bytes = [IO.File]::ReadAllBytes($victim)
        $bytes[0] = $bytes[0] -bxor 0xFF
        [IO.File]::WriteAllBytes($victim, $bytes)

        $result = Invoke-RestoreScript -Fixture $fixture -ConfirmPhrase 'RESTORE'

        Assert-FailedNoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedMessage 'backup SHA-256 mismatch'
    }

    It 'exits non-zero and changes nothing when the backup manifest is corrupt' {
        $fixture = New-RestoreFixture 'corrupt-backup-manifest'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        $manifestPath = Assert-SafeTestPath (Join-Path -Path $fixture.BackupDir -ChildPath 'backup-manifest.json')
        [IO.File]::WriteAllText($manifestPath, '{ "schema": 1, "files": [ not json', [Text.UTF8Encoding]::new($false))

        $result = Invoke-RestoreScript -Fixture $fixture -ConfirmPhrase 'RESTORE'

        Assert-FailedNoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedMessage 'not readable JSON'
    }

    It 'exits non-zero and changes nothing when the pre-restore backup fails' {
        $fixture = New-RestoreFixture 'failing-pre-backup'
        $before = Get-TreeStateSnapshot -Root $fixture.Saves

        # A pre-backup destination inside the saves folder is a real,
        # deterministic backup-script failure. The restore must stop before it
        # writes a single restored file.
        $fixture.PreBackupRoot = Assert-SafeTestPath (Join-Path -Path $fixture.Saves -ChildPath 'pre-restore-backups')

        $result = Invoke-RestoreScript -Fixture $fixture -ConfirmPhrase 'RESTORE'

        Assert-FailedNoChanges -Fixture $fixture -Result $result -BeforeSnapshot $before -ExpectedMessage 'pre-restore backup failed'
        (Get-TreeStateSnapshot -Root $fixture.Saves) | Should -Be $before
        Test-Path -LiteralPath $fixture.PreBackupRoot | Should -BeFalse
    }
}

Describe 'Suite safety guard' {
    It 'never resolved a test path under the real save folder' {
        $script:ResolvedPaths.Count | Should -BeGreaterThan 0
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealSavesRoot | Should -BeFalse -Because "test path '$path' must stay out of the real saves"
        }
    }

    It 'never resolved a test path under the real backup folder' {
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:RealBackupRoot | Should -BeFalse -Because "test path '$path' must stay out of the real backups"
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