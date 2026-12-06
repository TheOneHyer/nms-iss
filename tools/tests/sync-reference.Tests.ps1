#Requires -Version 7
# Pester 5 tests for tools/sync-reference.ps1 and
# tools/lib/ReferenceSync.psm1. Requirements 22.2, 22.6.
#
# Every Git repository, manifest, clone, log, and child-process environment
# lives under $TestDrive. The suite never clones from the network, never
# touches the real reference/ clones, the game, or the saves, and never uses
# real %APPDATA%/%USERPROFILE% paths. Git operations use local temporary
# repositories and a TestDrive-only Git configuration.
#
# The sandbox runs a byte-copy of the real sync script and module. Its only
# script change injects a deterministic Test-ReferenceSearchProbe (the
# external ripgrep lookup), so search_probe success and failure are tested
# without requiring rg.exe. The real Test-ReferenceSearchProbe argument and
# Found logic is covered separately with Invoke-ReferenceProcess mocked.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:RealScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\sync-reference.ps1'
    $script:RealModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\ReferenceSync.psm1'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path

    $gitCommand = Get-Command -Name 'git.exe' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    $script:Git = if ($null -ne $gitCommand) {
        $gitCommand.Source
    }
    else {
        'C:\Program Files\Git\cmd\git.exe'
    }
    if (-not (Test-Path -LiteralPath $script:Git -PathType Leaf)) {
        throw 'git.exe was not found; the reference-sync tests need Git for Windows'
    }
    if (-not (Test-Path -LiteralPath $script:Pwsh -PathType Leaf)) {
        throw "64-bit PowerShell 7 not found at $script:Pwsh"
    }

    Import-Module -Name $script:RealModulePath -Force

    $script:RealModuleHash = (Get-FileHash -LiteralPath $script:RealModulePath -Algorithm SHA256).Hash
    $script:RealScriptText = [IO.File]::ReadAllText($script:RealScriptPath)
    $script:ImportLine = 'Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath ''lib\ReferenceSync.psm1'') -Force'
    $script:EmptyGitConfig = Join-Path -Path $script:TestDriveRoot -ChildPath 'empty.gitconfig'
    [IO.File]::WriteAllText($script:EmptyGitConfig, '', [Text.UTF8Encoding]::new($false))

    $script:SearchProbeStub = @'

# Test-only injection: replaces the external ripgrep lookup. Probes starting
# with FOUND simulate a match; every other probe simulates a miss.
function Test-ReferenceSearchProbe {
    param(
        [string]$RgPath,
        [string]$RepoRoot,
        [string]$ClonePath,
        [string]$SearchProbe,
        [int]$TimeoutSeconds = 120
    )
    $found = $SearchProbe.StartsWith('FOUND', [StringComparison]::Ordinal)
    $exitCode = 1
    $output = ''
    $errorText = 'injected miss'
    if ($found) {
        $exitCode = 0
        $output = 'injected match'
        $errorText = ''
    }
    return [pscustomobject]@{
        Found    = $found
        ExitCode = $exitCode
        Output   = $output
        Error    = $errorText
    }
}
'@

    # Real protected roots are only suite-guard sentinels; they are never
    # enumerated or accessed.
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
        param([Parameter(Mandatory)][string]$Path)
        $full = [IO.Path]::GetFullPath($Path)
        if (Test-PathUnder -Path $full -Root $script:RealSavesRoot) {
            throw "SUITE GUARD: '$full' is under the real save folder '$script:RealSavesRoot'"
        }
        if (Test-PathUnder -Path $full -Root $script:RealBackupRoot) {
            throw "SUITE GUARD: '$full' is under the real backup folder '$script:RealBackupRoot'"
        }
        if (-not (Test-PathUnder -Path $full -Root $script:TestDriveRoot)) {
            throw "SUITE GUARD: '$full' is outside TestDrive '$script:TestDriveRoot'"
        }
        $script:ResolvedPaths.Add($full)
        return $full
    }

    function Invoke-Bounded {
        <#
        .SYNOPSIS
            Runs an executable with an argument array, a timeout, and a
            hermetic environment. Returns exit code, stdout, stderr, timeout.
        #>
        param(
            [Parameter(Mandatory)][string]$Exe,
            [Parameter(Mandatory)][string[]]$ArgList,
            [Parameter(Mandatory)][string]$WorkingDirectory,
            [int]$TimeoutMs = 60000,
            [hashtable]$Environment = @{}
        )
        $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($arg in $ArgList) { [void]$psi.ArgumentList.Add($arg) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
        $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
        $psi.WorkingDirectory = $WorkingDirectory
        $baseEnvironment = @{
            GIT_TERMINAL_PROMPT = '0'
            GCM_INTERACTIVE     = 'never'
            GIT_OPTIONAL_LOCKS  = '0'
            GIT_CONFIG_NOSYSTEM = '1'
            GIT_CONFIG_GLOBAL   = $script:EmptyGitConfig
            HOME                = $script:TestDriveRoot
        }
        foreach ($key in $baseEnvironment.Keys) { $psi.Environment[$key] = [string]$baseEnvironment[$key] }
        foreach ($key in $Environment.Keys) { $psi.Environment[$key] = [string]$Environment[$key] }

        $process = [System.Diagnostics.Process]::Start($psi)
        if ($null -eq $process) { throw "failed to start '$Exe'" }
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutMs)) {
            try { $process.Kill($true) } catch { $null = $_ }
            return [pscustomobject]@{ TimedOut = $true; ExitCode = -1; Stdout = ''; Stderr = '' }
        }
        $process.WaitForExit()
        return [pscustomobject]@{
            TimedOut = $false
            ExitCode = $process.ExitCode
            Stdout   = $out.Result
            Stderr   = $err.Result
        }
    }

    function Invoke-TestGit {
        param(
            [Parameter(Mandatory)][string]$WorkingDirectory,
            [Parameter(Mandatory)][string[]]$ArgumentList,
            [int]$TimeoutMs = 60000
        )
        $result = Invoke-Bounded -Exe $script:Git -ArgList $ArgumentList -WorkingDirectory $WorkingDirectory -TimeoutMs $TimeoutMs
        if ($result.TimedOut) { throw "git timed out: git $($ArgumentList -join ' ')" }
        if ($result.ExitCode -ne 0) {
            throw "git $($ArgumentList -join ' ') failed (exit $($result.ExitCode)): $($result.Stderr)"
        }
        return $result
    }

    function New-RemoteRepository {
        <#
        .SYNOPSIS
            Creates a local Git repository with one commit per payload and
            returns the commit SHAs in order.
        #>
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][string[]]$Payloads
        )
        $safePath = Assert-SafeTestPath $Path
        [void][IO.Directory]::CreateDirectory($safePath)
        Invoke-TestGit $safePath @('init', '-b', 'main') | Out-Null
        Invoke-TestGit $safePath @('config', 'user.name', 'ISS Test') | Out-Null
        Invoke-TestGit $safePath @('config', 'user.email', 'iss-test@example.invalid') | Out-Null

        $commits = [System.Collections.Generic.List[string]]::new()
        for ($i = 0; $i -lt $Payloads.Count; $i++) {
            $null = Add-RemoteCommit -RepoPath $safePath -Payload $Payloads[$i] -Label "commit-$i"
            $head = Invoke-TestGit $safePath @('rev-parse', 'HEAD')
            $commits.Add($head.Stdout.Trim())
        }
        return [pscustomobject]@{ Path = $safePath; Commits = $commits.ToArray() }
    }

    function Add-RemoteCommit {
        param(
            [Parameter(Mandatory)][string]$RepoPath,
            [Parameter(Mandatory)][string]$Payload,
            [Parameter(Mandatory)][string]$Label
        )
        [IO.File]::WriteAllText(
            (Join-Path -Path $RepoPath -ChildPath 'payload.txt'),
            $Payload + "`r`n",
            [Text.UTF8Encoding]::new($false))
        $srcDir = Join-Path -Path $RepoPath -ChildPath 'src'
        [void][IO.Directory]::CreateDirectory($srcDir)
        [IO.File]::WriteAllText(
            (Join-Path -Path $srcDir -ChildPath 'data.txt'),
            "$Label`r`n",
            [Text.UTF8Encoding]::new($false))
        Invoke-TestGit $RepoPath @('add', '--all') | Out-Null
        Invoke-TestGit $RepoPath @('commit', '-m', $Label) | Out-Null
        $head = Invoke-TestGit $RepoPath @('rev-parse', 'HEAD')
        return $head.Stdout.Trim()
    }

    function ConvertTo-TomlBasicString([string]$Value) {
        return '"' + $Value.Replace('\', '\\').Replace('"', '\"') + '"'
    }

    function Write-TestManifest {
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][hashtable[]]$Repositories
        )
        $safePath = Assert-SafeTestPath $Path
        [void][IO.Directory]::CreateDirectory((Split-Path -Parent $safePath))
        $lines = [System.Collections.Generic.List[string]]::new()
        $lines.Add('# Test manifest; comments must survive pin updates.')
        $lines.Add('schema = 1')
        foreach ($repo in $Repositories) {
            $pinComment = if ($repo.ContainsKey('PinComment')) { '  # ' + [string]$repo.PinComment } else { '' }
            $lines.Add('')
            $lines.Add("[repo.$($repo.Id)]")
            $lines.Add('name = ' + (ConvertTo-TomlBasicString ([string]$repo.Name)))
            $lines.Add('url = ' + (ConvertTo-TomlBasicString ([string]$repo.Url)))
            $lines.Add('path = ' + (ConvertTo-TomlBasicString ([string]$repo.Path)))
            $lines.Add('pinned_commit = "' + [string]$repo.PinnedCommit + '"' + $pinComment)
            $lines.Add('license = "MIT"')
            $lines.Add('search_probe = ' + (ConvertTo-TomlBasicString ([string]$repo.SearchProbe)))
        }
        [IO.File]::WriteAllText($safePath, (($lines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
    }

    function New-SyncSandbox {
        <#
        .SYNOPSIS
            Creates a TestDrive repo with a copy of the real sync script and
            module. The script copy has the external ripgrep lookup replaced
            by the deterministic Test-ReferenceSearchProbe stub.
        #>
        param(
            [Parameter(Mandatory)][string]$Name,
            [switch]$WithoutSearchStub
        )
        $root = Assert-SafeTestPath (Join-Path -Path $script:TestDriveRoot -ChildPath ('sync-' + $Name + '-' + [guid]::NewGuid().ToString('N')))
        $repo = Join-Path -Path $root -ChildPath 'repo'
        $tools = Join-Path -Path $repo -ChildPath 'tools'
        $lib = Join-Path -Path $tools -ChildPath 'lib'
        $reference = Join-Path -Path $repo -ChildPath 'reference'
        $work = Join-Path -Path $root -ChildPath 'work'
        $temp = Join-Path -Path $root -ChildPath 'temp'
        $homeDir = Join-Path -Path $root -ChildPath 'home'
        $appData = Join-Path -Path $root -ChildPath 'appdata'
        foreach ($dir in @($lib, $reference, $work, $temp, $homeDir, $appData)) {
            [void][IO.Directory]::CreateDirectory((Assert-SafeTestPath $dir))
        }

        $moduleCopy = Join-Path -Path $lib -ChildPath 'ReferenceSync.psm1'
        [IO.File]::Copy($script:RealModulePath, $moduleCopy, $true)

        $scriptCopy = Join-Path -Path $tools -ChildPath 'sync-reference.ps1'
        if ($WithoutSearchStub) {
            [IO.File]::Copy($script:RealScriptPath, $scriptCopy, $true)
        }
        else {
            $occurrences = ([regex]::Matches($script:RealScriptText, [regex]::Escape($script:ImportLine))).Count
            if ($occurrences -ne 1) {
                throw "expected exactly one module import line in '$script:RealScriptPath', found $occurrences"
            }
            $content = $script:RealScriptText.Replace(
                $script:ImportLine,
                $script:ImportLine + $script:SearchProbeStub)
            [IO.File]::WriteAllText($scriptCopy, $content, [Text.UTF8Encoding]::new($false))
        }

        return [pscustomobject]@{
            Root       = $root
            Repo       = $repo
            Reference  = $reference
            Work       = $work
            Temp       = $temp
            Home       = $homeDir
            AppData    = $appData
            ScriptPath = $scriptCopy
            ModulePath = $moduleCopy
            Manifest   = Join-Path -Path $reference -ChildPath 'manifest.toml'
        }
    }

    function Invoke-SyncScript {
        param(
            [Parameter(Mandatory)][pscustomobject]$Sandbox,
            [string]$Manifest = '',
            [string[]]$ExtraArgs = @(),
            [int]$TimeoutMs = 180000
        )
        $manifestPath = if ([string]::IsNullOrWhiteSpace($Manifest)) { $Sandbox.Manifest } else { $Manifest }
        $log = Assert-SafeTestPath (Join-Path -Path $Sandbox.Work -ChildPath 'sync-reference.log')
        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $Sandbox.ScriptPath,
            '-Manifest', $manifestPath,
            '-GitPath', $script:Git,
            '-RgPath', $Sandbox.ScriptPath,
            '-TimeoutSeconds', '120',
            '-LogPath', $log
        ) + $ExtraArgs
        $environment = @{
            APPDATA     = $Sandbox.AppData
            USERPROFILE = $Sandbox.Home
            TEMP        = $Sandbox.Temp
            TMP         = $Sandbox.Temp
            HOME        = $Sandbox.Home
        }
        return Invoke-Bounded -Exe $script:Pwsh -ArgList $argList `
            -WorkingDirectory $Sandbox.Repo -TimeoutMs $TimeoutMs -Environment $environment
    }

    function Get-CloneHead {
        param([Parameter(Mandatory)][string]$ClonePath)
        return (Invoke-TestGit $ClonePath @('rev-parse', 'HEAD')).Stdout.Trim()
    }

    function Get-RepoStatus {
        param(
            [Parameter(Mandatory)][string]$RepoPath,
            [string[]]$ExtraArgs = @()
        )
        return (Invoke-TestGit $RepoPath (@('status', '--porcelain') + $ExtraArgs)).Stdout
    }
}

AfterAll {
    Remove-Module -Name ReferenceSync -Force -ErrorAction SilentlyContinue
}

Describe 'sandbox fidelity' {
    It 'copies the real module byte-for-byte' {
        $sandbox = New-SyncSandbox -Name 'fidelity'
        (Get-FileHash -LiteralPath $sandbox.ModulePath -Algorithm SHA256).Hash |
            Should -Be $script:RealModuleHash
    }

    It 'changes only the module import line in the script copy' {
        $sandbox = New-SyncSandbox -Name 'fidelity-script'
        $expected = $script:RealScriptText.Replace(
            $script:ImportLine,
            $script:ImportLine + $script:SearchProbeStub)
        [IO.File]::ReadAllText($sandbox.ScriptPath) | Should -BeExactly $expected
    }

    It 'can copy the script without the search-probe injection' {
        $sandbox = New-SyncSandbox -Name 'fidelity-plain' -WithoutSearchStub
        [IO.File]::ReadAllText($sandbox.ScriptPath) | Should -BeExactly $script:RealScriptText
    }
}

Describe 'manifest parsing and clone-path safety' {
    It 'reads every repository in file order' {
        $sandbox = New-SyncSandbox -Name 'manifest-parse'
        $pinA = '1' * 40
        $pinB = '2' * 40
        Write-TestManifest -Path $sandbox.Manifest -Repositories @(
            @{ Id = 'alpha'; Name = 'Alpha'; Url = 'C:\remotes\alpha'; Path = 'reference/Alpha'; PinnedCommit = $pinA; SearchProbe = 'alpha-probe' }
            @{ Id = 'beta'; Name = 'Beta'; Url = 'C:\remotes\beta'; Path = 'reference/Beta'; PinnedCommit = $pinB; SearchProbe = 'beta-probe' }
        )

        $manifest = Read-ReferenceManifest -Path $sandbox.Manifest
        $manifest.Schema | Should -Be 1
        @($manifest.Repositories).Count | Should -Be 2
        @($manifest.Repositories).Id | Should -Be @('alpha', 'beta')
        $manifest.Repositories[1].SearchProbe | Should -Be 'beta-probe'
        $manifest.Repositories[1].PinnedCommit | Should -Be $pinB
    }

    It 'rejects a pinned_commit that is not a full SHA' {
        $sandbox = New-SyncSandbox -Name 'manifest-bad-pin'
        Write-TestManifest -Path $sandbox.Manifest -Repositories @(
            @{ Id = 'alpha'; Name = 'Alpha'; Url = 'C:\remotes\alpha'; Path = 'reference/Alpha'; PinnedCommit = 'abc123'; SearchProbe = 'alpha' }
        )
        { Read-ReferenceManifest -Path $sandbox.Manifest } |
            Should -Throw '*40-character commit SHA*'
    }

    It 'rejects the repository root, its parents, and .git as clone paths' -ForEach @(
        @{ Relative = '.'; Pattern = 'repository root or one of its parents' }
        @{ Relative = '..'; Pattern = 'repository root or one of its parents' }
        @{ Relative = '.git'; Pattern = "inside the repository's .git directory" }
        @{ Relative = '.git\objects'; Pattern = "inside the repository's .git directory" }
    ) {
        $sandbox = New-SyncSandbox -Name 'path-reject'
        $clonePath = [IO.Path]::GetFullPath((Join-Path -Path $sandbox.Repo -ChildPath $Relative))
        { Assert-ReferenceClonePath -RepoRoot $sandbox.Repo -ClonePath $clonePath } |
            Should -Throw "*$Pattern*"
    }

    It 'allows a normal reference clone path and a look-alike sibling' {
        $sandbox = New-SyncSandbox -Name 'path-allow'
        $normal = Join-Path -Path $sandbox.Repo -ChildPath 'reference\NMS.rs'
        $sibling = Join-Path -Path $sandbox.Repo -ChildPath 'reference-lookalike\NMS.rs'
        { Assert-ReferenceClonePath -RepoRoot $sandbox.Repo -ClonePath $normal } | Should -Not -Throw
        { Assert-ReferenceClonePath -RepoRoot $sandbox.Repo -ClonePath $sibling } | Should -Not -Throw
    }

    It 'exits non-zero before any Git step when the manifest clone path is the repo root' {
        $sandbox = New-SyncSandbox -Name 'path-end-to-end'
        $remote = New-RemoteRepository -Path (Join-Path -Path $sandbox.Root -ChildPath 'remote repo') -Payloads @('payload')
        Write-TestManifest -Path $sandbox.Manifest -Repositories @(
            @{
                Id           = 'unsafe'
                Name         = 'Unsafe'
                Url          = $remote.Path
                Path         = '.'
                PinnedCommit = $remote.Commits[0]
                SearchProbe  = 'FOUND-unsafe'
            }
        )

        $result = Invoke-SyncScript -Sandbox $sandbox
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $result.Stderr | Should -Match 'refusing clone path'
        $result.Stdout | Should -Match 'DONE rc=1'
        Test-Path -LiteralPath (Join-Path -Path $sandbox.Repo -ChildPath '.git') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $sandbox.Repo -ChildPath 'payload.txt') | Should -BeFalse
    }
}

Describe 'clone at the pinned commit' {
    BeforeAll {
        $script:CloneSandbox = New-SyncSandbox -Name 'clone-pin'
        $script:CloneRemote = New-RemoteRepository `
            -Path (Join-Path -Path $script:CloneSandbox.Root -ChildPath 'remotes with space\NMS.rs') `
            -Payloads @('first payload', 'second payload')
        $script:ClonePath = Join-Path -Path $script:CloneSandbox.Repo -ChildPath 'reference\NMS Test'
        Write-TestManifest -Path $script:CloneSandbox.Manifest -Repositories @(
            @{
                Id           = 'testref'
                Name         = 'Test Ref'
                Url          = $script:CloneRemote.Path
                Path         = 'reference/NMS Test'
                PinnedCommit = $script:CloneRemote.Commits[0]
                SearchProbe  = 'FOUND-test-ref'
            }
        )
        $script:CloneManifestBefore = [IO.File]::ReadAllText($script:CloneSandbox.Manifest)
        $script:CloneRun = Invoke-SyncScript -Sandbox $script:CloneSandbox
    }

    It 'exits 0 and reports clone, verification, and completion' {
        $script:CloneRun.TimedOut | Should -BeFalse
        $script:CloneRun.ExitCode | Should -Be 0 -Because $script:CloneRun.Stderr
        $script:CloneRun.Stdout | Should -Match 'Cloning Test Ref'
        $script:CloneRun.Stdout | Should -Match 'Verified Test Ref: FOUND-test-ref'
        $script:CloneRun.Stdout | Should -Match 'Reference sync complete: 1 repository'
        $script:CloneRun.Stdout | Should -Match 'DONE rc=0'
    }

    It 'checks out the pinned commit, not the remote tip' {
        Test-Path -LiteralPath (Join-Path -Path $script:ClonePath -ChildPath '.git') | Should -BeTrue
        Get-CloneHead -ClonePath $script:ClonePath | Should -Be $script:CloneRemote.Commits[0]
        Get-CloneHead -ClonePath $script:ClonePath | Should -Not -Be $script:CloneRemote.Commits[1]
        [IO.File]::ReadAllText((Join-Path -Path $script:ClonePath -ChildPath 'payload.txt')).Trim() |
            Should -Be 'first payload'
    }

    It 'leaves a clean detached checkout at the manifest pin' {
        Get-RepoStatus -RepoPath $script:ClonePath | Should -BeExactly ''
        $branch = (Invoke-TestGit $script:ClonePath @('rev-parse', '--abbrev-ref', 'HEAD')).Stdout.Trim()
        $branch | Should -Be 'HEAD'
    }

    It 'records the same origin URL as the manifest' {
        $origin = (Invoke-TestGit $script:ClonePath @('remote', 'get-url', 'origin')).Stdout.Trim()
        [IO.Path]::GetFullPath($origin) | Should -Be ([IO.Path]::GetFullPath($script:CloneRemote.Path))
    }

    It 'does not rewrite an already-current manifest' {
        [IO.File]::ReadAllText($script:CloneSandbox.Manifest) | Should -BeExactly $script:CloneManifestBefore
        $script:CloneRun.Stdout | Should -Not -Match 'Recorded Test Ref pinned_commit'
    }
}

Describe 'rerun is idempotent and fetches back to the pin' {
    BeforeAll {
        $script:RerunSandbox = New-SyncSandbox -Name 'rerun'
        $script:RerunRemote = New-RemoteRepository `
            -Path (Join-Path -Path $script:RerunSandbox.Root -ChildPath 'remote\NMS.py') `
            -Payloads @('v1', 'v2')
        $script:RerunClone = Join-Path -Path $script:RerunSandbox.Repo -ChildPath 'reference\NMS.py'
        $script:RerunRepo = @{
            Id           = 'nmspy'
            Name         = 'NMS.py'
            Url          = $script:RerunRemote.Path
            Path         = 'reference/NMS.py'
            PinnedCommit = $script:RerunRemote.Commits[0]
            SearchProbe  = 'FOUND-nmspy'
            PinComment   = 'main @ test'
        }
        Write-TestManifest -Path $script:RerunSandbox.Manifest -Repositories @($script:RerunRepo)

        $script:FirstRun = Invoke-SyncScript -Sandbox $script:RerunSandbox
        $script:ManifestAfterFirst = [IO.File]::ReadAllText($script:RerunSandbox.Manifest)
        $script:SecondRun = Invoke-SyncScript -Sandbox $script:RerunSandbox
        $script:ManifestAfterSecond = [IO.File]::ReadAllText($script:RerunSandbox.Manifest)

        # Simulate local drift to another commit, then let the script restore it.
        Invoke-TestGit $script:RerunClone @('checkout', '--detach', $script:RerunRemote.Commits[1]) | Out-Null
        $script:DriftRun = Invoke-SyncScript -Sandbox $script:RerunSandbox
        $script:HeadAfterDrift = Get-CloneHead -ClonePath $script:RerunClone
        $script:PayloadAfterDrift = [IO.File]::ReadAllText((Join-Path -Path $script:RerunClone -ChildPath 'payload.txt')).Trim()

        # Advance the remote and move the manifest pin: the rerun must fetch.
        $script:RerunThirdCommit = Add-RemoteCommit -RepoPath $script:RerunRemote.Path -Payload 'v3' -Label 'commit-2'
        $script:RerunRepo.PinnedCommit = $script:RerunThirdCommit
        Write-TestManifest -Path $script:RerunSandbox.Manifest -Repositories @($script:RerunRepo)
        $script:FetchRun = Invoke-SyncScript -Sandbox $script:RerunSandbox
    }

    It 'succeeds on every run' {
        foreach ($run in @($script:FirstRun, $script:SecondRun, $script:DriftRun, $script:FetchRun)) {
            $run.TimedOut | Should -BeFalse
            $run.ExitCode | Should -Be 0 -Because $run.Stderr
            $run.Stdout | Should -Match 'DONE rc=0'
        }
    }

    It 'clones once, then fetches without re-cloning' {
        $script:FirstRun.Stdout | Should -Match 'Cloning NMS.py'
        $script:SecondRun.Stdout | Should -Not -Match 'Cloning NMS.py'
        $script:SecondRun.Stdout | Should -Match 'Fetching NMS.py'
        @(Get-ChildItem -LiteralPath (Join-Path -Path $script:RerunSandbox.Repo -ChildPath 'reference') -Directory -Force).Count |
            Should -Be 1
    }

    It 'leaves the manifest untouched when the pin is unchanged' {
        $script:ManifestAfterSecond | Should -BeExactly $script:ManifestAfterFirst
        $script:SecondRun.Stdout | Should -Not -Match 'Recorded NMS.py pinned_commit'
    }

    It 'restores a clone that drifted to another commit' {
        $script:DriftRun.Stdout | Should -Match 'Fetching NMS.py'
        $script:HeadAfterDrift | Should -Be $script:RerunRemote.Commits[0]
        $script:PayloadAfterDrift | Should -Be 'v1'
    }

    It 'fetches a newly published commit after the manifest pin advances' {
        $script:FetchRun.Stdout | Should -Match 'Fetching NMS.py'
        $script:FetchRun.Stdout | Should -Match 'Verified NMS.py: FOUND-nmspy'
        Get-CloneHead -ClonePath $script:RerunClone | Should -Be $script:RerunThirdCommit
        [IO.File]::ReadAllText((Join-Path -Path $script:RerunClone -ChildPath 'payload.txt')).Trim() |
            Should -Be 'v3'
        Get-RepoStatus -RepoPath $script:RerunClone | Should -BeExactly ''
    }
}

Describe 'manifest pin refresh' {
    It 'updates only the selected pin, preserves comments, and is idempotent' {
        $sandbox = New-SyncSandbox -Name 'pin-direct'
        $pinA = '1' * 40
        $pinB = '2' * 40
        $newPin = 'a' * 40
        Write-TestManifest -Path $sandbox.Manifest -Repositories @(
            @{ Id = 'alpha'; Name = 'Alpha'; Url = 'C:\remotes\alpha'; Path = 'reference/Alpha'; PinnedCommit = $pinA; SearchProbe = 'alpha'; PinComment = 'keep-alpha' }
            @{ Id = 'beta'; Name = 'Beta'; Url = 'C:\remotes\beta'; Path = 'reference/Beta'; PinnedCommit = $pinB; SearchProbe = 'beta'; PinComment = 'keep-beta' }
        )
        $before = [IO.File]::ReadAllText($sandbox.Manifest)

        Set-ReferenceManifestPin -Path $sandbox.Manifest -RepositoryId 'alpha' -Commit $newPin |
            Should -BeTrue
        $after = [IO.File]::ReadAllText($sandbox.Manifest)
        $after | Should -Match ('pinned_commit = "' + $newPin + '"  # keep-alpha')
        $after | Should -Match ('pinned_commit = "' + $pinB + '"  # keep-beta')
        $after | Should -Match '^# Test manifest; comments must survive pin updates\.'
        $after.Replace($newPin, $pinA) | Should -BeExactly $before

        Set-ReferenceManifestPin -Path $sandbox.Manifest -RepositoryId 'alpha' -Commit $newPin |
            Should -BeFalse
        [IO.File]::ReadAllText($sandbox.Manifest) | Should -BeExactly $after

        Set-ReferenceManifestPin -Path $sandbox.Manifest -RepositoryId 'alpha' -Commit $pinA -DryRun |
            Should -BeTrue
        [IO.File]::ReadAllText($sandbox.Manifest) | Should -BeExactly $after
    }

    It 'uses a pin refreshed in the manifest and preserves its comment' {
        $sandbox = New-SyncSandbox -Name 'pin-refreshed'
        $remote = New-RemoteRepository -Path (Join-Path -Path $sandbox.Root -ChildPath 'remote') -Payloads @('v1', 'v2')
        $manifestRepo = @{
            Id           = 'testref'
            Name         = 'Test Ref'
            Url          = $remote.Path
            Path         = 'reference/TestRef'
            PinnedCommit = $remote.Commits[0]
            SearchProbe  = 'FOUND-test'
            PinComment   = 'pinned comment'
        }
        Write-TestManifest -Path $sandbox.Manifest -Repositories @($manifestRepo)

        # Refresh the pin outside the sync, then let the script consume it.
        Set-ReferenceManifestPin -Path $sandbox.Manifest -RepositoryId 'testref' -Commit $remote.Commits[1] |
            Should -BeTrue
        $refreshed = [IO.File]::ReadAllText($sandbox.Manifest)
        $refreshed | Should -Match ('pinned_commit = "' + $remote.Commits[1] + '"  # pinned comment')

        $result = Invoke-SyncScript -Sandbox $sandbox
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        Get-CloneHead -ClonePath (Join-Path -Path $sandbox.Repo -ChildPath 'reference\TestRef') |
            Should -Be $remote.Commits[1]
        [IO.File]::ReadAllText((Join-Path -Path $sandbox.Repo -ChildPath 'reference\TestRef\payload.txt')).Trim() |
            Should -Be 'v2'
        [IO.File]::ReadAllText($sandbox.Manifest) | Should -BeExactly $refreshed
        $result.Stdout | Should -Not -Match 'Recorded Test Ref pinned_commit'
    }
}

Describe 'search_probe verification' {
    It 'fails the sync when the probe is not found' {
        $sandbox = New-SyncSandbox -Name 'probe-miss'
        $remote = New-RemoteRepository -Path (Join-Path -Path $sandbox.Root -ChildPath 'remote') -Payloads @('payload')
        Write-TestManifest -Path $sandbox.Manifest -Repositories @(
            @{
                Id           = 'testref'
                Name         = 'Test Ref'
                Url          = $remote.Path
                Path         = 'reference/TestRef'
                PinnedCommit = $remote.Commits[0]
                SearchProbe  = 'MISSING-needle'
            }
        )

        $result = Invoke-SyncScript -Sandbox $sandbox
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $result.Stderr | Should -Match "search_probe 'MISSING-needle' was not found"
        $result.Stderr | Should -Match 'injected miss'
        $result.Stdout | Should -Match 'Reference sync FAILED'
        $result.Stdout | Should -Match 'DONE rc=1'

        # The clone and checkout happen before verification; the failed probe
        # must not hide that state.
        Get-CloneHead -ClonePath (Join-Path -Path $sandbox.Repo -ChildPath 'reference\TestRef') |
            Should -Be $remote.Commits[0]
    }

    Context 'real Test-ReferenceSearchProbe with the process call mocked' {
        BeforeAll {
            $script:ProbeRepoRoot = Join-Path -Path $script:TestDriveRoot -ChildPath 'probe-repo'
            $script:ProbeInside = Join-Path -Path $script:ProbeRepoRoot -ChildPath 'reference\NMS.rs'
            $script:ProbeOutside = Join-Path -Path $script:TestDriveRoot -ChildPath 'outside\NMS.rs'
            [void][IO.Directory]::CreateDirectory($script:ProbeRepoRoot)
        }

        It 'returns Found for exit 0 with non-empty output and scopes the glob to an in-repo clone' {
            $global:CapturedProbeArgs = $null
            Mock -ModuleName ReferenceSync -CommandName Invoke-ReferenceProcess -MockWith {
                param($FilePath, $WorkingDirectory, $ArgumentList, $TimeoutSeconds, $Environment)
                $global:CapturedProbeArgs = [string[]]$ArgumentList
                [pscustomobject]@{ ExitCode = 0; StdOut = "reference/NMS.rs/file.txt`n"; StdErr = '' }
            }

            $result = Test-ReferenceSearchProbe -RgPath 'rg.exe' -RepoRoot $script:ProbeRepoRoot `
                -ClonePath $script:ProbeInside -SearchProbe 'svn.hellogames.dev'
            $result.Found | Should -BeTrue
            $result.ExitCode | Should -Be 0
            $global:CapturedProbeArgs | Should -Be @(
                '--fixed-strings',
                '--files-with-matches',
                '--glob',
                'reference/NMS.rs/**',
                '--',
                'svn.hellogames.dev'
            )
        }

        It 'passes the clone path for a clone outside the repo' {
            $global:CapturedProbeArgs = $null
            Mock -ModuleName ReferenceSync -CommandName Invoke-ReferenceProcess -MockWith {
                param($FilePath, $WorkingDirectory, $ArgumentList, $TimeoutSeconds, $Environment)
                $global:CapturedProbeArgs = [string[]]$ArgumentList
                [pscustomobject]@{ ExitCode = 0; StdOut = 'match'; StdErr = '' }
            }

            $result = Test-ReferenceSearchProbe -RgPath 'rg.exe' -RepoRoot $script:ProbeRepoRoot `
                -ClonePath $script:ProbeOutside -SearchProbe 'needle'
            $result.Found | Should -BeTrue
            $global:CapturedProbeArgs | Should -Be @(
                '--fixed-strings',
                '--files-with-matches',
                '--',
                'needle',
                $script:ProbeOutside
            )
        }

        It 'returns Found=false for a non-zero rg exit' {
            Mock -ModuleName ReferenceSync -CommandName Invoke-ReferenceProcess -MockWith {
                param($FilePath, $WorkingDirectory, $ArgumentList, $TimeoutSeconds, $Environment)
                [pscustomobject]@{ ExitCode = 1; StdOut = ''; StdErr = '' }
            }
            $result = Test-ReferenceSearchProbe -RgPath 'rg.exe' -RepoRoot $script:ProbeRepoRoot `
                -ClonePath $script:ProbeInside -SearchProbe 'needle'
            $result.Found | Should -BeFalse
            $result.ExitCode | Should -Be 1
        }

        It 'returns Found=false for exit 0 with empty output' {
            Mock -ModuleName ReferenceSync -CommandName Invoke-ReferenceProcess -MockWith {
                param($FilePath, $WorkingDirectory, $ArgumentList, $TimeoutSeconds, $Environment)
                [pscustomobject]@{ ExitCode = 0; StdOut = "`n  `n"; StdErr = '' }
            }
            $result = Test-ReferenceSearchProbe -RgPath 'rg.exe' -RepoRoot $script:ProbeRepoRoot `
                -ClonePath $script:ProbeInside -SearchProbe 'needle'
            $result.Found | Should -BeFalse
        }
    }
}

Describe 'no unexpected tracked clone content' {
    BeforeAll {
        $script:TrackedSandbox = New-SyncSandbox -Name 'tracked'
        $script:TrackedRemote = New-RemoteRepository `
            -Path (Join-Path -Path $script:TrackedSandbox.Root -ChildPath 'remote') `
            -Payloads @('payload')
        $script:TrackedCloneRelative = 'reference/NMS.rs'
        $script:TrackedClone = Join-Path -Path $script:TrackedSandbox.Repo -ChildPath 'reference\NMS.rs'

        [IO.File]::WriteAllText(
            (Join-Path -Path $script:TrackedSandbox.Repo -ChildPath '.gitignore'),
            "/reference/*`n!/reference/manifest.toml`n!/reference/README.md`n",
            [Text.UTF8Encoding]::new($false))
        [IO.File]::WriteAllText(
            (Join-Path -Path $script:TrackedSandbox.Repo -ChildPath '.ignore'),
            "!/reference/*`n",
            [Text.UTF8Encoding]::new($false))
        [IO.File]::WriteAllText(
            (Join-Path -Path $script:TrackedSandbox.Reference -ChildPath 'README.md'),
            "# Reference clones`n",
            [Text.UTF8Encoding]::new($false))
        Write-TestManifest -Path $script:TrackedSandbox.Manifest -Repositories @(
            @{
                Id           = 'nmsrs'
                Name         = 'NMS.rs'
                Url          = $script:TrackedRemote.Path
                Path         = $script:TrackedCloneRelative
                PinnedCommit = $script:TrackedRemote.Commits[0]
                SearchProbe  = 'FOUND-nmsrs'
            }
        )

        Invoke-TestGit $script:TrackedSandbox.Repo @('init', '-b', 'main') | Out-Null
        Invoke-TestGit $script:TrackedSandbox.Repo @('config', 'user.name', 'ISS Test') | Out-Null
        Invoke-TestGit $script:TrackedSandbox.Repo @('config', 'user.email', 'iss-test@example.invalid') | Out-Null
        Invoke-TestGit $script:TrackedSandbox.Repo @('add', '.gitignore', '.ignore', 'tools', 'reference/manifest.toml', 'reference/README.md') | Out-Null
        Invoke-TestGit $script:TrackedSandbox.Repo @('commit', '-m', 'baseline') | Out-Null

        $script:TrackedRun = Invoke-SyncScript -Sandbox $script:TrackedSandbox
    }

    It 'syncs successfully into the ignored reference folder' {
        $script:TrackedRun.TimedOut | Should -BeFalse
        $script:TrackedRun.ExitCode | Should -Be 0 -Because $script:TrackedRun.Stderr
        Get-CloneHead -ClonePath $script:TrackedClone | Should -Be $script:TrackedRemote.Commits[0]
    }

    It 'leaves the outer repository clean' {
        Get-RepoStatus -RepoPath $script:TrackedSandbox.Repo -ExtraArgs @('--untracked-files=all') |
            Should -BeExactly ''
    }

    It 'tracks only the baseline files, not clone files or a gitlink' {
        $tracked = @((Invoke-TestGit $script:TrackedSandbox.Repo @('ls-files')).Stdout -split "`r?`n" |
                Where-Object { $_ -ne '' })
        $tracked | Should -Contain '.gitignore'
        $tracked | Should -Contain 'reference/manifest.toml'
        $tracked | Should -Contain 'reference/README.md'
        @($tracked | Where-Object { $_ -like 'reference/NMS.rs*' }) | Should -Be @()
        @($tracked | Where-Object { $_ -like '*/payload.txt' }) | Should -Be @()
    }

    It 'ignores the clone through the repo .gitignore rules' {
        $result = Invoke-Bounded -Exe $script:Git `
            -ArgList @('check-ignore', '-q', '--', $script:TrackedCloneRelative) `
            -WorkingDirectory $script:TrackedSandbox.Repo
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because 'the clone directory must be ignored by /reference/*'
    }
}

Describe 'Isolation' {
    It 'created every sandbox path under TestDrive and outside real protected roots' {
        $script:ResolvedPaths.Count | Should -BeGreaterThan 0
        foreach ($path in $script:ResolvedPaths) {
            Test-PathUnder -Path $path -Root $script:TestDriveRoot | Should -BeTrue -Because $path
            Test-PathUnder -Path $path -Root $script:RealSavesRoot | Should -BeFalse -Because $path
            Test-PathUnder -Path $path -Root $script:RealBackupRoot | Should -BeFalse -Because $path
        }
    }
}
