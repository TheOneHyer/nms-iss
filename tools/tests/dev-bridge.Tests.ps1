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
    function Invoke-Bounded([string]$Exe, [string[]]$ArgList, [int]$TimeoutMs) {
        $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($a in $ArgList) { $psi.ArgumentList.Add($a) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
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
