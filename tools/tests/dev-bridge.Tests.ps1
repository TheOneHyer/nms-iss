#Requires -Version 7
# Pester 5 tests for argument passing through the Windows tool bridge
# (`./dev` shim -> tools/dev.ps1). Requirement 3.3.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:DevPs1 = Join-Path -Path $script:RepoRoot -ChildPath 'tools\dev.ps1'
    $script:DevShim = Join-Path -Path $script:RepoRoot -ChildPath 'dev'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'

    # Literal values; single quotes keep `$env:USERNAME` unexpanded.
    $script:Tricky = [string[]]@(
        'a b',
        "No Man's Sky",
        'x;y&z',
        ';&',
        '$env:USERNAME',
        'say "hi"',
        '"',
        ''
    )

    # Runs an executable with a real argument list (no command string) and a
    # timeout. Returns exit code, stdout, stderr, and whether it timed out.
    function Invoke-Bounded([string]$Exe, [string[]]$ArgList, [int]$TimeoutMs, [string]$WorkingDirectory = '', [hashtable]$Environment = @{}) {
        $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($a in $ArgList) { $psi.ArgumentList.Add($a) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        if (-not [string]::IsNullOrWhiteSpace($WorkingDirectory)) {
            $psi.WorkingDirectory = $WorkingDirectory
        }
        foreach ($key in $Environment.Keys) {
            $psi.Environment[[string]$key] = [string]$Environment[$key]
        }
        $p = [System.Diagnostics.Process]::Start($psi)
        $out = $p.StandardOutput.ReadToEndAsync()
        $err = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit($TimeoutMs)) {
            try { $p.Kill($true) } catch { $null = $_ }
            return [pscustomobject]@{ TimedOut = $true; ExitCode = -1; Stdout = ''; Stderr = '' }
        }
        $p.WaitForExit()
        return [pscustomobject]@{
            TimedOut = $false
            ExitCode = $p.ExitCode
            Stdout   = $out.Result
            Stderr   = $err.Result
        }
    }

    # Parses echo-args output (a JSON array) into a string array.
    function ConvertFrom-EchoArgs([string]$Text) {
        $json = ($Text -split "`r?`n" | Where-Object { $_.Trim().StartsWith('[') } | Select-Object -Last 1)
        if ($null -eq $json) { throw "no JSON array in output: <$Text>" }
        # Enumerate the parsed array; -NoEnumerate would yield one nested Object[].
        $items = @(ConvertFrom-Json -InputObject $json)
        return [string[]]$items
    }

    # Creates a temp repo containing a byte-for-byte copy of the real dev.ps1.
    # Everything the dispatch tests touch lives under $TestDrive.
    function New-DevSandbox([string]$Name) {
        $root = Join-Path -Path $TestDrive -ChildPath $Name
        $tools = Join-Path -Path $root -ChildPath 'tools'
        [void][IO.Directory]::CreateDirectory($tools)
        $devCopy = Join-Path -Path $tools -ChildPath 'dev.ps1'
        Copy-Item -LiteralPath $script:DevPs1 -Destination $devCopy -Force
        Set-Content -LiteralPath (Join-Path -Path $root -ChildPath 'Cargo.toml') -Value '' -Encoding ascii
        $issTools = Join-Path -Path $root -ChildPath 'crates\iss-tools'
        [void][IO.Directory]::CreateDirectory($issTools)
        Set-Content -LiteralPath (Join-Path -Path $issTools -ChildPath 'Cargo.toml') -Value '' -Encoding ascii
        return [pscustomobject]@{
            Root   = $root
            Tools  = $tools
            DevPs1 = $devCopy
            Probes = Join-Path -Path $root -ChildPath 'probes'
        }
    }

    # Stands in for the probe venv interpreter. The exact exit code is read
    # from the same Windows console executable before it is used, so the
    # pass-through assertion does not hard-code an OS-specific value.
    function Add-FakeVenvPython([pscustomobject]$Sandbox) {
        $scriptsDir = Join-Path -Path $Sandbox.Probes -ChildPath '.venv\Scripts'
        [void][IO.Directory]::CreateDirectory($scriptsDir)
        $python = Join-Path -Path $scriptsDir -ChildPath 'python.exe'
        Copy-Item -LiteralPath (Join-Path -Path $env:WINDIR -ChildPath 'System32\find.exe') `
            -Destination $python -Force
        return $python
    }

    function Get-FakePythonExitCode([string]$WorkingDirectory) {
        $find = Join-Path -Path $env:WINDIR -ChildPath 'System32\find.exe'
        $argList = @('-m', 'unittest', 'discover', '-s', 'probes\tests', '-t', 'probes', '-v')
        return (Invoke-Bounded -Exe $find -ArgList $argList -TimeoutMs 60000 `
                -WorkingDirectory $WorkingDirectory).ExitCode
    }

    # Fake cargo on PATH for ci; logs the argument list and exits 0.
    function Add-FakeCargo([pscustomobject]$Sandbox) {
        $bin = Join-Path -Path $Sandbox.Root -ChildPath 'fake-bin'
        [void][IO.Directory]::CreateDirectory($bin)
        $log = Join-Path -Path $Sandbox.Root -ChildPath 'cargo.log'
        $script = @(
            '@echo off'
            ('echo %* >> "{0}"' -f $log)
            'exit /b 0'
        ) -join "`r`n"
        Set-Content -LiteralPath (Join-Path -Path $bin -ChildPath 'cargo.cmd') -Value $script -Encoding ascii
        return [pscustomobject]@{ Bin = $bin; Log = $log }
    }

    # Fake cargo that logs each argument on its own line and exits with the
    # requested code. One line per argument keeps a value containing spaces or
    # an apostrophe provably one argument, unlike a raw %* log. Delayed
    # expansion makes the echoed value safe for cmd metacharacters.
    function Add-FakeCargoArgs([pscustomobject]$Sandbox, [int]$ExitCode = 0) {
        $bin = Join-Path -Path $Sandbox.Root -ChildPath 'fake-bin'
        [void][IO.Directory]::CreateDirectory($bin)
        $log = Join-Path -Path $Sandbox.Root -ChildPath 'cargo-args.log'
        $script = @(
            '@echo off'
            'setlocal DisableDelayedExpansion'
            ('set "log={0}"' -f $log)
            '> "%log%" type nul'
            ':next'
            'if "%~1"=="" goto done'
            'set "arg=%~1"'
            'setlocal EnableDelayedExpansion'
            '>>"%log%" echo(!arg!'
            'endlocal'
            'shift'
            'goto next'
            ':done'
            ('exit /b {0}' -f $ExitCode)
        ) -join "`r`n"
        Set-Content -LiteralPath (Join-Path -Path $bin -ChildPath 'cargo.cmd') -Value $script -Encoding ascii
        return [pscustomobject]@{ Bin = $bin; Log = $log }
    }

    function New-TestScriptsFixture([pscustomobject]$Sandbox) {
        $testsDir = Join-Path -Path $Sandbox.Tools -ChildPath 'tests'
        [void][IO.Directory]::CreateDirectory($testsDir)
        Set-Content -LiteralPath (Join-Path -Path $testsDir -ChildPath 'stub.Tests.ps1') `
            -Value "Describe 'stub' { It 'passes' { `$true | Should -BeTrue } }" -Encoding utf8
    }

    function Write-ProbeEnvStub([pscustomobject]$Sandbox) {
        $stub = @'
[Console]::Out.WriteLine('PROBE_ENV_MARKER')
$scripts = Join-Path -Path (Split-Path -Path $PSScriptRoot -Parent) -ChildPath 'probes\.venv\Scripts'
New-Item -ItemType Directory -Force -Path $scripts | Out-Null
Copy-Item -LiteralPath (Join-Path -Path $env:WINDIR -ChildPath 'System32\find.exe') -Destination (Join-Path -Path $scripts -ChildPath 'python.exe') -Force
exit 0
'@
        Set-Content -LiteralPath (Join-Path -Path $Sandbox.Tools -ChildPath 'setup-probe-env.ps1') `
            -Value $stub -Encoding utf8
    }

    function Invoke-DevTask([pscustomobject]$Sandbox, [string]$Task, [string]$FakeBin = '', [int]$TimeoutMs = 120000, [string[]]$TaskArgs = @()) {
        $environment = @{}
        if (-not [string]::IsNullOrWhiteSpace($FakeBin)) {
            $environment['Path'] = "$FakeBin;$env:Path"
        }
        $argList = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $Sandbox.DevPs1, $Task) + $TaskArgs
        return Invoke-Bounded -Exe $script:Pwsh -ArgList $argList -TimeoutMs $TimeoutMs `
            -WorkingDirectory $Sandbox.Root -Environment $environment
    }

    function Assert-OutputOrder([string]$Text, [string[]]$Markers) {
        $indexes = @()
        foreach ($marker in $Markers) {
            $index = $Text.IndexOf($marker, [StringComparison]::Ordinal)
            $index | Should -BeGreaterOrEqual 0 -Because "output must contain '$marker'"
            $indexes += $index
        }
        for ($i = 1; $i -lt $indexes.Count; $i++) {
            $indexes[$i] | Should -BeGreaterThan $indexes[$i - 1] `
                -Because "'$($Markers[$i])' must follow '$($Markers[$i - 1])'"
        }
    }
}

Describe 'tools/dev.ps1 echo-args' {
    It 'uses 64-bit pwsh 7 at the expected path' {
        Test-Path -LiteralPath $script:Pwsh | Should -BeTrue
    }

    It 'receives every argument byte-for-byte and unexpanded (call operator)' {
        $argList = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $script:DevPs1, 'echo-args') + $script:Tricky
        $out = & $script:Pwsh @argList
        $LASTEXITCODE | Should -Be 0
        $got = ConvertFrom-EchoArgs ($out -join "`n")
        $got.Count | Should -Be $script:Tricky.Count
        for ($i = 0; $i -lt $script:Tricky.Count; $i++) {
            $got[$i] | Should -BeExactly $script:Tricky[$i] -Because "argument $i"
            $gotHex = [System.Convert]::ToHexString([System.Text.Encoding]::UTF8.GetBytes($got[$i]))
            $wantHex = [System.Convert]::ToHexString([System.Text.Encoding]::UTF8.GetBytes($script:Tricky[$i]))
            $gotHex | Should -BeExactly $wantHex -Because "argument $i bytes"
        }
    }

    It 'receives every argument unchanged through ProcessStartInfo.ArgumentList' {
        $argList = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $script:DevPs1, 'echo-args') + $script:Tricky
        $r = Invoke-Bounded $script:Pwsh $argList 60000
        $r.TimedOut | Should -BeFalse
        $r.ExitCode | Should -Be 0 -Because $r.Stderr
        $got = ConvertFrom-EchoArgs $r.Stdout
        $got | Should -HaveCount $script:Tricky.Count
        for ($i = 0; $i -lt $script:Tricky.Count; $i++) {
            $got[$i] | Should -BeExactly $script:Tricky[$i] -Because "argument $i"
        }
    }

    It 'prints an empty JSON array when no arguments follow the task' {
        $out = & $script:Pwsh -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $script:DevPs1 echo-args
        $LASTEXITCODE | Should -Be 0
        ($out -join '').Trim() | Should -Be '[]'
    }
}

Describe './dev shim through wsl.exe' {
    It 'passes every argument unchanged from bash to tools/dev.ps1' {
        $wsl = Get-Command -Name 'wsl.exe' -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($null -eq $wsl) {
            Set-ItResult -Skipped -Because 'wsl.exe is not available'
            return
        }

        # Probe for a working default distro; a missing distro or a hung WSL skips.
        $probe = Invoke-Bounded $wsl.Source @('-e', 'true') 30000
        if ($probe.TimedOut) {
            Set-ItResult -Skipped -Because 'wsl.exe did not answer within 30 s'
            return
        }
        if ($probe.ExitCode -ne 0) {
            Set-ItResult -Skipped -Because "WSL has no usable distro (wsl -e true exit $($probe.ExitCode))"
            return
        }

        $conv = Invoke-Bounded $wsl.Source @('-e', 'wslpath', '-u', $script:DevShim) 30000
        $conv.TimedOut | Should -BeFalse
        $conv.ExitCode | Should -Be 0 -Because $conv.Stderr
        $shim = $conv.Stdout.Trim()

        $r = Invoke-Bounded $wsl.Source (@('-e', $shim, 'echo-args') + $script:Tricky) 120000
        $r.TimedOut | Should -BeFalse -Because './dev echo-args through WSL must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because $r.Stderr
        $got = ConvertFrom-EchoArgs $r.Stdout
        $got | Should -HaveCount $script:Tricky.Count
        for ($i = 0; $i -lt $script:Tricky.Count; $i++) {
            $got[$i] | Should -BeExactly $script:Tricky[$i] -Because "argument $i"
        }
    }
}

Describe 'tools/dev.ps1 test-probes' {
    It 'runs the probe suite with the venv python and passes its exit code through' {
        $sandbox = New-DevSandbox 'test-probes-run'
        [void](Add-FakeVenvPython $sandbox)
        $expected = Get-FakePythonExitCode $sandbox.Root

        $r = Invoke-DevTask $sandbox 'test-probes'

        $r.TimedOut | Should -BeFalse -Because 'test-probes must finish within 120 s'
        $r.ExitCode | Should -Be $expected -Because ($r.Stdout + "`n" + $r.Stderr)
    }

    It 'exits 4 with a message when the probe venv is missing' {
        $sandbox = New-DevSandbox 'test-probes-no-venv'

        $r = Invoke-DevTask $sandbox 'test-probes'

        $r.TimedOut | Should -BeFalse
        $r.ExitCode | Should -Be 4
        $r.Stderr | Should -Match 'probe virtual environment missing'
        $r.Stderr | Should -Match 'probe-env'
    }
}

Describe 'tools/dev.ps1 iss-tools dispatch' {
    It 'dispatches <Task> with its arguments' -ForEach @(
        @{
            Task      = 're-lint'
            Arguments = @('--coverage', '--build', '187408')
            Expected  = 'run -q -p iss-tools -- re-lint --coverage --build 187408'
        }
        @{
            Task      = 'sigscan'
            Arguments = @('--format', 'json')
            Expected  = 'run -q -p iss-tools -- sigscan --format json'
        }
        @{
            Task      = 'probe-check'
            Arguments = @('session.jsonl', '--format', 'json')
            Expected  = 'run -q -p iss-tools -- probe-check session.jsonl --format json'
        }
    ) {
        $case = $_
        $sandbox = New-DevSandbox ("iss-tools-" + $case.Task)
        $cargo = Add-FakeCargo $sandbox

        $r = Invoke-DevTask $sandbox $case.Task $cargo.Bin 120000 $case.Arguments

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because ($r.Stdout + "`n" + $r.Stderr)
        $lines = @(Get-Content -LiteralPath $cargo.Log)
        $lines | Should -HaveCount 1
        $lines[0].TrimEnd() | Should -BeExactly $case.Expected
    }
}

Describe 'tools/dev.ps1 companion dispatch' {
    It 'dispatches companion to cargo run -q -p iss-companion --' {
        $sandbox = New-DevSandbox 'companion-dispatch'
        $cargo = Add-FakeCargoArgs $sandbox

        $r = Invoke-DevTask $sandbox 'companion' $cargo.Bin

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because ($r.Stdout + "`n" + $r.Stderr)
        $lines = @(Get-Content -LiteralPath $cargo.Log)
        $lines | Should -Be @('run', '-q', '-p', 'iss-companion', '--')
    }

    It 'forwards <Option> as <Cli> with a path containing spaces and an apostrophe as one argument' -ForEach @(
        @{
            Option = '-Session'
            Cli    = '--session'
            Value  = '20261206T150000Z-3fa2'
        }
        @{
            Option = '-OutputRoot'
            Cli    = '--output-root'
            Value  = "O'Brien Output"
        }
        @{
            Option = '-Checklists'
            Cli    = '--checklists'
            Value  = "O'Brien Checklists"
        }
        @{
            Option = '-RepoRoot'
            Cli    = '--repo-root'
            Value  = "O'Brien Repo"
        }
    ) {
        $case = $_
        $sandbox = New-DevSandbox ('companion-forward-' + $case.Cli.TrimStart('-'))
        $cargo = Add-FakeCargoArgs $sandbox
        # Path options resolve beneath TestDrive; the session option is an id.
        $value = if ($case.Option -eq '-Session') {
            $case.Value
        }
        else {
            Join-Path -Path $TestDrive -ChildPath $case.Value
        }

        $r = Invoke-DevTask $sandbox 'companion' $cargo.Bin 120000 @($case.Option, $value)

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because ($r.Stdout + "`n" + $r.Stderr)
        $lines = @(Get-Content -LiteralPath $cargo.Log)
        $lines | Should -Be @('run', '-q', '-p', 'iss-companion', '--', $case.Cli, $value)
    }

    It 'forwards all four launcher options in order before pass-through arguments' {
        $sandbox = New-DevSandbox 'companion-forward-all'
        $cargo = Add-FakeCargoArgs $sandbox
        $session = '20261206T150000Z-3fa2'
        $outputRoot = Join-Path -Path $TestDrive -ChildPath "O'Brien Output"
        $checklists = Join-Path -Path $TestDrive -ChildPath "O'Brien Checklists"
        $repoRoot = Join-Path -Path $TestDrive -ChildPath "O'Brien Repo"
        $taskArgs = @(
            '-Session', $session,
            '-OutputRoot', $outputRoot,
            '-Checklists', $checklists,
            '-RepoRoot', $repoRoot,
            '--headless',
            'C:\Fixtures\O''Brien\session file.json',
            '$env:USERNAME'
        )

        $r = Invoke-DevTask $sandbox 'companion' $cargo.Bin 120000 $taskArgs

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because ($r.Stdout + "`n" + $r.Stderr)
        $lines = @(Get-Content -LiteralPath $cargo.Log)
        $lines | Should -Be @(
            'run', '-q', '-p', 'iss-companion', '--',
            '--session', $session,
            '--output-root', $outputRoot,
            '--checklists', $checklists,
            '--repo-root', $repoRoot,
            '--headless',
            'C:\Fixtures\O''Brien\session file.json',
            '$env:USERNAME'
        )
    }

    It 'returns the non-zero cargo exit code' {
        $sandbox = New-DevSandbox 'companion-cargo-failure'
        $cargo = Add-FakeCargoArgs $sandbox 37

        $r = Invoke-DevTask $sandbox 'companion' $cargo.Bin

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 37 -Because ($r.Stdout + "`n" + $r.Stderr)
        $r.Stderr | Should -Match "step 'iss-companion' failed \(exit 37\)"
        Test-Path -LiteralPath $cargo.Log | Should -BeTrue -Because 'cargo must have been invoked'
    }

    It 'returns the dispatcher unavailable exit code when Cargo.toml is missing' {
        $sandbox = New-DevSandbox 'companion-no-manifest'
        $cargo = Add-FakeCargoArgs $sandbox
        Remove-Item -LiteralPath (Join-Path -Path $sandbox.Root -ChildPath 'Cargo.toml') -Force

        $r = Invoke-DevTask $sandbox 'companion' $cargo.Bin

        $r.TimedOut | Should -BeFalse -Because 'the dispatch must finish within 120 s'
        $r.ExitCode | Should -Be 3 -Because ($r.Stdout + "`n" + $r.Stderr)
        $r.Stderr | Should -Match "task 'companion' not available yet"
    }
}

Describe 'tools/dev.ps1 check re-lint wiring' {
    It 'runs iss-tools re-lint after the artifact scan' {
        $sandbox = New-DevSandbox 'check-re-lint'
        $cargo = Add-FakeCargo $sandbox

        $r = Invoke-DevTask $sandbox 'check' $cargo.Bin

        $r.TimedOut | Should -BeFalse -Because 'check must finish within 120 s'
        $r.ExitCode | Should -Be 0 -Because ($r.Stdout + "`n" + $r.Stderr)
        Assert-OutputOrder $r.Stdout @('==> winhttp artifact scan', '==> iss-tools re-lint')
        $lines = @(Get-Content -LiteralPath $cargo.Log)
        $lines[-2].TrimEnd() | Should -BeExactly 'run -q -p iss-tools -- scan-artifacts target'
        $lines[-1].TrimEnd() | Should -BeExactly 'run -q -p iss-tools -- re-lint'
    }
}

Describe 'tools/dev.ps1 ci probe wiring' {
    It 'runs probe-env when probes\.venv is missing, then test-probes after test-scripts' {
        $sandbox = New-DevSandbox 'ci-no-venv'
        $cargo = Add-FakeCargo $sandbox
        New-TestScriptsFixture $sandbox
        Write-ProbeEnvStub $sandbox
        $expected = Get-FakePythonExitCode $sandbox.Root

        $r = Invoke-DevTask $sandbox 'ci' $cargo.Bin 300000

        $r.TimedOut | Should -BeFalse -Because 'ci must finish within 5 min'
        $r.ExitCode | Should -Be $expected -Because ($r.Stdout + "`n" + $r.Stderr)
        Assert-OutputOrder $r.Stdout @('==> Pester', 'PROBE_ENV_MARKER', '==> probe tests')
    }

    It 'skips probe-env and runs test-probes when probes\.venv already exists' {
        $sandbox = New-DevSandbox 'ci-with-venv'
        $cargo = Add-FakeCargo $sandbox
        New-TestScriptsFixture $sandbox
        Write-ProbeEnvStub $sandbox
        [void](Add-FakeVenvPython $sandbox)
        $expected = Get-FakePythonExitCode $sandbox.Root

        $r = Invoke-DevTask $sandbox 'ci' $cargo.Bin 300000

        $r.TimedOut | Should -BeFalse -Because 'ci must finish within 5 min'
        $r.ExitCode | Should -Be $expected -Because ($r.Stdout + "`n" + $r.Stderr)
        $r.Stdout.Contains('PROBE_ENV_MARKER') | Should -BeFalse `
            -Because 'probe-env must not run when the venv already exists'
        Assert-OutputOrder $r.Stdout @('==> Pester', '==> probe tests')
    }
}
