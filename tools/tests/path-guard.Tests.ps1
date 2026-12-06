#Requires -Version 7
# Pester 5 tests for the path-guard PreToolUse script
# (tools/guard/path-guard.ps1). Requirements 18.2, 19.1, 19.2.
#
# Every file, directory, and child-process environment path used by this suite
# lives under $TestDrive. Real save, backup, and game folders are never read,
# enumerated, or written. The vectors contain path strings only; they are
# classified, never accessed.
#
# Cross-check with the Rust classifier (no new product CLI):
#   1. The Rust integration test `every_shared_vector_matches_expected_decision`
#      asserts that iss-logic's `classify` returns each vector's `expected`
#      decision for that vector's roots and name patterns.
#   2. Each vector case below runs path-guard.ps1 against the same vector path,
#      roots, and name patterns and asserts the same `expected` decision.
# Equality is therefore transitive: every vector gives the same decision in
# both implementations. The vector sandboxes copy the real script byte-for-byte
# except for the single `$NamePatterns` configuration line, which is set to the
# vector's patterns; roots come from an isolated .iss/local.toml. A separate
# fidelity test proves that the only difference is that configuration line.

$script:VectorDataPath = Join-Path -Path $PSScriptRoot -ChildPath '..\guard\test-vectors.json'
$script:VectorFile = Get-Content -LiteralPath $script:VectorDataPath -Raw | ConvertFrom-Json
$script:VectorCases = @(
    $script:VectorFile.vectors | ForEach-Object {
        @{
            VectorName   = [string]$_.name
            Path         = [string]$_.path
            Roots        = [string[]]@($_.roots)
            NamePatterns = [string[]]@($_.name_patterns)
            Expected     = [string]$_.expected
        }
    }
)

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:RealScriptPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\guard\path-guard.ps1'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path
    $script:NamePatternLine = '$NamePatterns = @(''HelloGames'', "No Man''s Sky", ''NMS-Save-Backups'')'
    $script:SandboxRoots = [System.Collections.Generic.List[string]]::new()
    $script:RealScriptHash = [Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData([System.IO.File]::ReadAllBytes($script:RealScriptPath)))

    # Real protected roots are used only as suite-guard sentinels. They are
    # never enumerated or accessed. local.toml is read read-only, if present,
    # to learn the game path string for the same guard.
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
    $script:RealGameRoot = $null
    $realLocalToml = Join-Path -Path $script:RepoRoot -ChildPath '.iss\local.toml'
    if (Test-Path -LiteralPath $realLocalToml -PathType Leaf) {
        $localText = [System.IO.File]::ReadAllText($realLocalToml)
        $gameMatch = [regex]::Match($localText, '(?m)^\s*game_dir\s*=\s*"((?:\\.|[^"\\])*)"')
        if ($gameMatch.Success) {
            $script:RealGameRoot = $gameMatch.Groups[1].Value.Replace('\\', '\').Replace('\"', '"')
        }
    }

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
            Fails the suite if a path escapes TestDrive or lands under the real
            save, backup, or game folder.
        #>
        param([Parameter(Mandatory)][string]$Path)

        $full = [IO.Path]::GetFullPath($Path)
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
        $script:SandboxRoots.Add($full)
        return $full
    }

    function ConvertTo-PSLiteral([string]$Value) {
        return "'" + $Value.Replace("'", "''") + "'"
    }

    function ConvertTo-TomlBasicString([string]$Value) {
        return '"' + $Value.Replace('\', '\\').Replace('"', '\"') + '"'
    }

    function New-GuardSandbox {
        <#
        .SYNOPSIS
            Creates an isolated copy of the guard script under TestDrive.
            LocalRoots populate at most the two .iss/local.toml roots. When
            UseVectorNamePatterns is set, only the $NamePatterns line differs
            from the real script.
        #>
        param(
            [string[]]$LocalRoots = @(),
            [string[]]$NamePatterns = @(),
            [switch]$UseVectorNamePatterns
        )

        $root = Assert-SafeTestPath (Join-Path -Path $script:TestDriveRoot -ChildPath ('guard-' + [guid]::NewGuid().ToString('N')))
        $repo = Join-Path -Path $root -ChildPath 'repo'
        $guardDir = Join-Path -Path $repo -ChildPath 'tools\guard'
        $issDir = Join-Path -Path $repo -ChildPath '.iss'
        $appData = Join-Path -Path $root -ChildPath 'fake appdata'
        $userProfile = Join-Path -Path $root -ChildPath 'fake profile'
        $temp = Join-Path -Path $root -ChildPath 'temp'
        foreach ($dir in @($guardDir, $issDir, $appData, $userProfile, $temp)) {
            [void][IO.Directory]::CreateDirectory((Assert-SafeTestPath $dir))
        }

        $scriptPath = Join-Path -Path $guardDir -ChildPath 'path-guard.ps1'
        if ($UseVectorNamePatterns) {
            $content = [System.IO.File]::ReadAllText($script:RealScriptPath)
            $occurrences = ([regex]::Matches($content, [regex]::Escape($script:NamePatternLine))).Count
            if ($occurrences -ne 1) {
                throw "expected exactly one NamePatterns line in '$script:RealScriptPath', found $occurrences"
            }
            $patternLiterals = @($NamePatterns | ForEach-Object { ConvertTo-PSLiteral $_ })
            $replacement = '$NamePatterns = @(' + ($patternLiterals -join ', ') + ')'
            $content = $content.Replace($script:NamePatternLine, $replacement)
            [System.IO.File]::WriteAllText($scriptPath, $content, [System.Text.UTF8Encoding]::new($false))
        }
        else {
            [System.IO.File]::Copy($script:RealScriptPath, $scriptPath, $true)
        }

        $localToml = Join-Path -Path $issDir -ChildPath 'local.toml'
        if ($LocalRoots.Count -gt 0) {
            $lines = [System.Collections.Generic.List[string]]::new()
            $lines.Add('# path-guard test sandbox')
            $lines.Add('game_dir = ' + (ConvertTo-TomlBasicString $LocalRoots[0]))
            if ($LocalRoots.Count -gt 1) {
                $lines.Add('saves_dir = ' + (ConvertTo-TomlBasicString $LocalRoots[1]))
            }
            [System.IO.File]::WriteAllText($localToml, (($lines -join "`r`n") + "`r`n"), [System.Text.UTF8Encoding]::new($false))
        }

        return [pscustomobject]@{
            Root       = $root
            Repo       = $repo
            ScriptPath = $scriptPath
            LocalToml  = $localToml
            AppData    = $appData
            UserProfile = $userProfile
            Temp       = $temp
        }
    }

    function New-HookPayload {
        param(
            [Parameter(Mandatory)][string]$ToolName,
            [Parameter(Mandatory)][System.Collections.IDictionary]$ToolInput
        )

        $payload = [ordered]@{
            tool_name  = $ToolName
            tool_input = $ToolInput
        }
        return ($payload | ConvertTo-Json -Compress -Depth 10)
    }

    function Invoke-Bounded {
        <#
        .SYNOPSIS
            Runs an executable with a real argument list, optional stdin, and a
            timeout. Returns exit code, stdout, stderr, and timeout status.
        #>
        param(
            [Parameter(Mandatory)][string]$Exe,
            [Parameter(Mandatory)][string[]]$ArgList,
            [Parameter(Mandatory)][string]$WorkingDirectory,
            [int]$TimeoutMs = 60000,
            [hashtable]$Environment = @{},
            [AllowEmptyString()][string]$Stdin = ''
        )

        $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($arg in $ArgList) { [void]$psi.ArgumentList.Add($arg) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $true
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
        $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $psi.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
        $psi.WorkingDirectory = $WorkingDirectory
        foreach ($key in $Environment.Keys) { $psi.Environment[$key] = [string]$Environment[$key] }

        $process = [System.Diagnostics.Process]::Start($psi)
        if ($null -eq $process) { throw "failed to start '$Exe'" }
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        $process.StandardInput.Write($Stdin)
        $process.StandardInput.Close()
        if (-not $process.WaitForExit($TimeoutMs)) {
            try { $process.Kill($true) } catch { $null = $_ }
            return [pscustomobject]@{ TimedOut = $true; ExitCode = -1; Stdout = ''; Stderr = '' }
        }
        $process.WaitForExit()
        return [pscustomobject]@{
            TimedOut = $false
            ExitCode = $process.ExitCode
            Stdout   = $outTask.Result
            Stderr   = $errTask.Result
        }
    }

    function Invoke-PathGuard {
        param(
            [Parameter(Mandatory)][pscustomobject]$Sandbox,
            [Parameter(Mandatory)][AllowEmptyString()][string]$Payload,
            [int]$TimeoutMs = 60000
        )

        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $Sandbox.ScriptPath
        )
        $environment = @{
            APPDATA     = $Sandbox.AppData
            USERPROFILE = $Sandbox.UserProfile
            TEMP        = $Sandbox.Temp
            TMP         = $Sandbox.Temp
        }
        return Invoke-Bounded -Exe $script:Pwsh -ArgList $argList -WorkingDirectory $Sandbox.Repo `
            -TimeoutMs $TimeoutMs -Environment $environment -Stdin $Payload
    }

    function Get-GuardDecision {
        <#
        .SYNOPSIS
            Parses guard stdout into allow (no output) or the emitted decision.
        #>
        param([Parameter(Mandatory)][AllowEmptyString()][string]$Stdout)

        $lines = @($Stdout -split "`r?`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne '' })
        if ($lines.Count -eq 0) {
            return [pscustomobject]@{ Decision = 'allow'; Reason = $null; Raw = '' }
        }

        $json = $lines[-1] | ConvertFrom-Json
        $hook = $json.hookSpecificOutput
        if ($null -eq $hook) { throw "unexpected guard output: $($lines[-1])" }
        return [pscustomobject]@{
            Decision = [string]$hook.permissionDecision
            Reason   = [string]$hook.permissionDecisionReason
            Raw      = $lines[-1]
        }
    }

    function Get-CargoPath {
        $cmd = Get-Command -Name 'cargo' -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($null -ne $cmd) { return $cmd.Source }
        $fallback = Join-Path -Path $env:USERPROFILE -ChildPath '.cargo\bin\cargo.exe'
        if (Test-Path -LiteralPath $fallback -PathType Leaf) { return $fallback }
        throw 'cargo was not found on PATH or in .cargo\bin; the Rust classifier cross-check cannot run'
    }

    # Pester runs discovery and execution in different scopes, so reload the
    # vector file for the run-phase assertions. The -ForEach data above is
    # captured at discovery time.
    $vectorPath = Join-Path -Path $PSScriptRoot -ChildPath '..\guard\test-vectors.json'
    $script:VectorCases = @(
        (Get-Content -LiteralPath $vectorPath -Raw | ConvertFrom-Json).vectors | ForEach-Object {
            @{
                VectorName   = [string]$_.name
                Path         = [string]$_.path
                Roots        = [string[]]@($_.roots)
                NamePatterns = [string[]]@($_.name_patterns)
                Expected     = [string]$_.expected
            }
        }
    )

    $script:StandardSandbox = New-GuardSandbox
    $script:ProtectedSave = Join-Path -Path $script:StandardSandbox.AppData -ChildPath 'HelloGames\NMS\st_123\save.hg'
    $script:ProtectedBackup = Join-Path -Path $script:StandardSandbox.UserProfile -ChildPath 'NMS-Save-Backups\NMS-20261128-120000\save.hg'
    $script:UnrelatedRepoPath = Join-Path -Path $script:RepoRoot -ChildPath 'crates\iss-logic\src\path_guard.rs'
}

Describe 'Rust classifier cross-check' {
    It 'accepts every shared vector with the Rust classifier' {
        $cargo = Get-CargoPath
        $argList = @(
            'test', '-p', 'iss-logic', '--test', 'path_guard_props',
            'every_shared_vector_matches_expected_decision', '--', '--exact'
        )
        $result = Invoke-Bounded -Exe $cargo -ArgList $argList -WorkingDirectory $script:RepoRoot -TimeoutMs 600000
        $result.TimedOut | Should -BeFalse -Because 'the Rust vector test must finish within 10 minutes'
        $result.ExitCode | Should -Be 0 -Because ($result.Stdout + "`n" + $result.Stderr)
    }
}

Describe 'shared test vectors' {
    It 'has vectors with valid expected decisions' {
        $script:VectorCases.Count | Should -BeGreaterThan 0
        foreach ($case in $script:VectorCases) {
            $case.Expected | Should -BeIn @('ask', 'allow') -Because $case.VectorName
        }
    }

    It '<VectorName> gives the Rust classifier decision (<Expected>)' -ForEach $script:VectorCases {
        # The script has two local.toml root slots. No current vector needs
        # more than two for its expected decision; the third root in the
        # "unrelated repository path" vector is not a prefix of that path.
        $sandbox = New-GuardSandbox -LocalRoots $Roots -NamePatterns $NamePatterns -UseVectorNamePatterns
        $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $Path }
        $result = Invoke-PathGuard -Sandbox $sandbox -Payload $payload
        $result.TimedOut | Should -BeFalse -Because 'the guard must finish within 60 s'
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $decision = Get-GuardDecision $result.Stdout
        $decision.Decision | Should -BeExactly $Expected -Because (
            "path=$Path roots=[{0}] name_patterns=[{1}]" -f ($Roots -join '; '), ($NamePatterns -join '; '))
        if ($Expected -eq 'ask') {
            $decision.Reason | Should -Match 'protected root'
        }
    }
}

Describe 'sandbox fidelity' {
    It 'uses a byte-identical copy of the real guard script for non-vector cases' {
        $copyHash = [Convert]::ToHexString(
            [System.Security.Cryptography.SHA256]::HashData([System.IO.File]::ReadAllBytes($script:StandardSandbox.ScriptPath)))
        $copyHash | Should -BeExactly $script:RealScriptHash
    }

    It 'changes only the NamePatterns configuration line in vector sandboxes' {
        $sandbox = New-GuardSandbox -NamePatterns @('HelloGames') -UseVectorNamePatterns
        $original = [System.IO.File]::ReadAllText($script:RealScriptPath)
        $expected = $original.Replace($script:NamePatternLine, '$NamePatterns = @(''HelloGames'')')
        [System.IO.File]::ReadAllText($sandbox.ScriptPath) | Should -BeExactly $expected
    }
}

Describe 'sample hook payloads' {
    It 'execute_bash asks for a quoted protected path containing spaces' {
        $command = "Set-Content -LiteralPath $(ConvertTo-PSLiteral $script:ProtectedSave) -Value 'x'"
        $payload = New-HookPayload -ToolName 'execute_bash' -ToolInput @{ command = $command }
        $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $decision = Get-GuardDecision $result.Stdout
        $decision.Decision | Should -BeExactly 'ask'
        $decision.Reason | Should -Match 'protected root'
    }

    It '<Tool> asks for a protected path' -ForEach @(
        @{ Tool = 'fs_write'; Field = 'path' }
        @{ Tool = 'str_replace'; Field = 'path' }
        @{ Tool = 'fs_append'; Field = 'path' }
        @{ Tool = 'delete_file'; Field = 'targetFile' }
    ) {
        $toolInput = @{}
        $toolInput[$Field] = $script:ProtectedSave
        $payload = New-HookPayload -ToolName $Tool -ToolInput $toolInput
        $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $decision = Get-GuardDecision $result.Stdout
        $decision.Decision | Should -BeExactly 'ask'
        $decision.Reason | Should -Match 'protected root'
    }

    It 'gives no output for an unrelated repository path in every sample tool' {
        $quotedRepoPath = ConvertTo-PSLiteral $script:UnrelatedRepoPath
        $payloads = @(
            (New-HookPayload -ToolName 'execute_bash' -ToolInput @{ command = "Get-Content -LiteralPath $quotedRepoPath" })
            (New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $script:UnrelatedRepoPath })
            (New-HookPayload -ToolName 'str_replace' -ToolInput @{ path = $script:UnrelatedRepoPath })
            (New-HookPayload -ToolName 'fs_append' -ToolInput @{ path = $script:UnrelatedRepoPath })
            (New-HookPayload -ToolName 'delete_file' -ToolInput @{ targetFile = $script:UnrelatedRepoPath })
        )
        foreach ($payload in $payloads) {
            $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
            $result.TimedOut | Should -BeFalse
            $result.ExitCode | Should -Be 0 -Because $result.Stderr
            $result.Stdout.Trim() | Should -BeExactly ''
        }
    }
}

Describe 'fail-safe and local.toml handling' {
    It 'asks on malformed JSON instead of failing open' {
        $payload = '{"tool_name":"fs_write","tool_input":{"path":'
        $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $decision = Get-GuardDecision $result.Stdout
        $decision.Decision | Should -BeExactly 'ask'
        $decision.Reason | Should -Match 'path-guard error'
    }

    It 'still asks for protected saves and backup paths when local.toml is missing' {
        Test-Path -LiteralPath $script:StandardSandbox.LocalToml | Should -BeFalse
        foreach ($path in @($script:ProtectedSave, $script:ProtectedBackup)) {
            $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $path }
            $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
            $result.TimedOut | Should -BeFalse
            $result.ExitCode | Should -Be 0 -Because $result.Stderr
            (Get-GuardDecision $result.Stdout).Decision | Should -BeExactly 'ask' -Because $path
        }
    }

    It 'asks for a path under a local.toml root that has no protected name segment' {
        $protectedRoot = Join-Path -Path $script:TestDriveRoot -ChildPath 'protected root'
        $sandbox = New-GuardSandbox -LocalRoots @($protectedRoot)
        $protectedPath = Join-Path -Path $protectedRoot -ChildPath 'nested\file.txt'
        $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $protectedPath }
        $result = Invoke-PathGuard -Sandbox $sandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        (Get-GuardDecision $result.Stdout).Decision | Should -BeExactly 'ask'
    }

    It 'allows a look-alike sibling of a local.toml root' {
        $protectedRoot = Join-Path -Path $script:TestDriveRoot -ChildPath 'protected root'
        $sandbox = New-GuardSandbox -LocalRoots @($protectedRoot)
        $siblingPath = Join-Path -Path ($protectedRoot + 'X') -ChildPath 'file.txt'
        $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $siblingPath }
        $result = Invoke-PathGuard -Sandbox $sandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $result.Stdout.Trim() | Should -BeExactly ''
    }
}

Describe 'production name patterns and look-alikes' {
    It 'asks for relocated protected segments: <Relative>' -ForEach @(
        @{ Relative = 'relocated\HelloGames\NMS\st_1\save.hg' }
        @{ Relative = "games\No Man's Sky\Binaries\NMS.exe" }
        @{ Relative = 'backups\NMS-Save-Backups\NMS-20261128-120000\save.hg' }
    ) {
        $path = Join-Path -Path $script:TestDriveRoot -ChildPath $Relative
        $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $path }
        $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        (Get-GuardDecision $result.Stdout).Decision | Should -BeExactly 'ask'
    }

    It 'allows look-alike segments: <Relative>' -ForEach @(
        @{ Relative = 'relocated\HelloGamesX\NMS\st_1\save.hg' }
        @{ Relative = "games\No Man's Sky Backup\file.txt" }
        @{ Relative = 'backups\NMS-Save-Backups-Old\NMS-20261128-120000\save.hg' }
    ) {
        $path = Join-Path -Path $script:TestDriveRoot -ChildPath $Relative
        $payload = New-HookPayload -ToolName 'fs_write' -ToolInput @{ path = $path }
        $result = Invoke-PathGuard -Sandbox $script:StandardSandbox -Payload $payload
        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because $result.Stderr
        $result.Stdout.Trim() | Should -BeExactly ''
    }
}

Describe 'Isolation' {
    It 'created every sandbox under TestDrive and outside real protected roots' {
        $script:SandboxRoots.Count | Should -BeGreaterThan 0
        foreach ($path in $script:SandboxRoots) {
            Test-PathUnder -Path $path -Root $script:TestDriveRoot | Should -BeTrue -Because $path
            Test-PathUnder -Path $path -Root $script:RealSavesRoot | Should -BeFalse -Because $path
            Test-PathUnder -Path $path -Root $script:RealBackupRoot | Should -BeFalse -Because $path
            if ($null -ne $script:RealGameRoot) {
                Test-PathUnder -Path $path -Root $script:RealGameRoot | Should -BeFalse -Because $path
            }
        }
    }

    It 'left the real guard script unchanged' {
        $hash = [Convert]::ToHexString(
            [System.Security.Cryptography.SHA256]::HashData([System.IO.File]::ReadAllBytes($script:RealScriptPath)))
        $hash | Should -BeExactly $script:RealScriptHash
    }
}
