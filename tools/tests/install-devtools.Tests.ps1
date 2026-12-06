#Requires -Version 7
# Pester 5 tests for the reverse-engineering tool download checksum gate
# (Requirement 23.3, 23.4, 23.7) and the exposed archive extractor.
#
# The tests import the real ReTools module for helper checks. For the
# download/install orchestration they extract the real function definitions
# from tools/install-devtools.ps1 and run them in an isolated child pwsh with
# injected download, extraction, and install-path functions. The installer's
# main body is never run, so these tests never access the network, invoke
# winget, or install a real tool.
#
# Every fixture, harness, download, extraction, and fake install lives under
# $TestDrive. The child harness redirects TEMP/TMP and ISS_DEVTOOLS_ROOT there
# as a second line of defence.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:ModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\ReTools.psm1'
    $script:InstallerPath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\install-devtools.ps1'
    $script:Pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
    $script:TestDriveRoot = (Resolve-Path -LiteralPath $TestDrive).Path

    if (-not (Test-Path -LiteralPath $script:Pwsh -PathType Leaf)) {
        throw "64-bit PowerShell 7 not found at $script:Pwsh"
    }

    Import-Module -Name $script:ModulePath -Force

    $script:ModuleHash = (Get-FileHash -LiteralPath $script:ModulePath -Algorithm SHA256).Hash
    $script:InstallerHash = (Get-FileHash -LiteralPath $script:InstallerPath -Algorithm SHA256).Hash

    function Assert-TestDrivePath {
        param([Parameter(Mandatory)][string]$Path)
        $full = [IO.Path]::GetFullPath($Path)
        $root = $script:TestDriveRoot.TrimEnd('\', '/') + '\'
        if (-not $full.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
            throw "SUITE GUARD: '$full' is outside TestDrive '$script:TestDriveRoot'"
        }
        return $full
    }

    function New-TestFile {
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][byte[]]$Bytes
        )
        [void](Assert-TestDrivePath $Path)
        $parent = Split-Path -Parent $Path
        if (-not (Test-Path -LiteralPath $parent -PathType Container)) {
            [void](New-Item -ItemType Directory -Path $parent -Force)
        }
        [IO.File]::WriteAllBytes($Path, $Bytes)
        return $Path
    }

    function Copy-TestFile {
        param(
            [Parameter(Mandatory)][string]$Source,
            [Parameter(Mandatory)][string]$Destination
        )
        [void](Assert-TestDrivePath $Destination)
        $parent = Split-Path -Parent $Destination
        if (-not (Test-Path -LiteralPath $parent -PathType Container)) {
            [void](New-Item -ItemType Directory -Path $parent -Force)
        }
        [IO.File]::Copy($Source, $Destination, $true)
        return $Destination
    }

    function New-TestZip {
        param(
            [Parameter(Mandatory)][string]$Path,
            [Parameter(Mandatory)][object[]]$Entries
        )
        [void](Assert-TestDrivePath $Path)
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $parent = Split-Path -Parent $Path
        if (-not (Test-Path -LiteralPath $parent -PathType Container)) {
            [void](New-Item -ItemType Directory -Path $parent -Force)
        }
        $archive = [System.IO.Compression.ZipFile]::Open($Path, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($entry in $Entries) {
                $zipEntry = $archive.CreateEntry([string]$entry.Name)
                $hasBytes = $entry -is [System.Collections.IDictionary] -and $entry.Contains('Bytes')
                $bytes = if ($hasBytes) {
                    [byte[]]$entry.Bytes
                }
                else {
                    [Text.Encoding]::UTF8.GetBytes([string]$entry.Content)
                }
                $stream = $zipEntry.Open()
                try { $stream.Write($bytes, 0, $bytes.Length) }
                finally { $stream.Dispose() }
            }
        }
        finally {
            $archive.Dispose()
        }
        return $Path
    }

    function Invoke-Bounded {
        param(
            [Parameter(Mandatory)][string]$Exe,
            [Parameter(Mandatory)][AllowEmptyCollection()][AllowEmptyString()][string[]]$ArgList,
            [int]$TimeoutMs = 30000
        )
        $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($arg in $ArgList) { [void]$psi.ArgumentList.Add($arg) }
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
        $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
        $process = [System.Diagnostics.Process]::Start($psi)
        if ($null -eq $process) { throw "failed to start '$Exe'" }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutMs)) {
            try { $process.Kill($true) } catch { $null = $_ }
            return [pscustomobject]@{ TimedOut = $true; ExitCode = -1; Stdout = ''; Stderr = '' }
        }
        $process.WaitForExit()
        return [pscustomobject]@{
            TimedOut = $false
            ExitCode = $process.ExitCode
            Stdout   = $stdout.Result
            Stderr   = $stderr.Result
        }
    }

    # Extract only the production function bodies under test, not the
    # installer's main body. The child harness supplies test doubles for the
    # download, extraction, and install-path dependencies.
    $tokens = $null
    $parseErrors = $null
    $installerAst = [System.Management.Automation.Language.Parser]::ParseFile(
        $script:InstallerPath, [ref]$tokens, [ref]$parseErrors)
    if ($parseErrors.Count -gt 0) {
        throw "could not parse install-devtools.ps1: $($parseErrors[0].Message)"
    }
    $definitions = @{}
    $functionNodes = $installerAst.FindAll({
            param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst]
        }, $true)
    foreach ($node in $functionNodes) { $definitions[$node.Name] = $node.Extent.Text }

    $script:ExtractedFunctions = @(
        'Get-GitHubReleaseUrl',
        'Get-VerifiedDownload',
        'Find-GhidraProperties',
        'Get-GhidraVersionFromProperties',
        'Install-GhidraFromRelease',
        'Install-X64DbgFromRelease'
    )
    $functionText = foreach ($name in $script:ExtractedFunctions) {
        if (-not $definitions.ContainsKey($name)) {
            throw "install-devtools.ps1 no longer defines $name"
        }
        $definitions[$name]
    }
    $script:FunctionsPath = Join-Path -Path $TestDrive -ChildPath 're-installer-functions.ps1'
    [IO.File]::WriteAllText(
        $script:FunctionsPath,
        (($functionText -join "`n`n") + "`n"),
        [Text.UTF8Encoding]::new($false))

    # The harness dot-sources the extracted production functions and injects
    # all external effects. It exits 1 when an install throws, letting Pester
    # assert the failure path without running the real installer entry point.
    $script:HarnessPath = Join-Path -Path $TestDrive -ChildPath 're-checksum-harness.ps1'
    $harness = @'
#Requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('download', 'ghidra', 'x64dbg')][string]$Mode,
    [Parameter(Mandatory)][string]$WorkRoot,
    [Parameter(Mandatory)][string]$ModulePath,
    [Parameter(Mandatory)][string]$FunctionsPath,
    [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedSha256,
    [Parameter(Mandatory)][string]$FixturePath,
    [Parameter(Mandatory)][string]$Asset
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$script:WorkRoot = $WorkRoot
$script:FixturePath = $FixturePath
[void][IO.Directory]::CreateDirectory($WorkRoot)
$temp = Join-Path -Path $WorkRoot -ChildPath 'temp'
[void][IO.Directory]::CreateDirectory($temp)
$env:TEMP = $temp
$env:TMP = $temp
$env:ISS_DEVTOOLS_ROOT = Join-Path -Path $WorkRoot -ChildPath 'ISS-DevTools-fallback'

Import-Module -Name $ModulePath -Force
$script:RealExpandZipArchive = ${function:Expand-ZipArchive}

function Write-Info {
    param([AllowEmptyString()][string]$Message)
    [Console]::Out.WriteLine($Message)
}

function Invoke-FileDownload {
    param([string]$Url, [string]$Destination)
    [IO.File]::WriteAllText(
        (Join-Path -Path $script:WorkRoot -ChildPath 'download-called.txt'),
        $Url,
        [Text.UTF8Encoding]::new($false))
    [IO.File]::Copy($script:FixturePath, $Destination, $true)
}

function Expand-ZipArchive {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$ZipPath,
        [Parameter(Mandatory)][string]$Destination,
        [switch]$Overwrite
    )
    [IO.File]::WriteAllText(
        (Join-Path -Path $script:WorkRoot -ChildPath 'extract-called.txt'),
        "$ZipPath`n$Destination",
        [Text.UTF8Encoding]::new($false))
    if ($Overwrite) {
        return (& $script:RealExpandZipArchive -ZipPath $ZipPath -Destination $Destination -Overwrite)
    }
    return (& $script:RealExpandZipArchive -ZipPath $ZipPath -Destination $Destination)
}

function Get-ReToolPath {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Tool)
    [IO.File]::WriteAllText(
        (Join-Path -Path $script:WorkRoot -ChildPath "install-path-$Tool.txt"),
        $Tool,
        [Text.UTF8Encoding]::new($false))
    return (Join-Path -Path (Join-Path -Path $script:WorkRoot -ChildPath 'install') -ChildPath $Tool)
}

. $FunctionsPath

$script:ReReleases = @{
    ghidra = @{ Tag = 'test'; Asset = $Asset; Sha256 = $ExpectedSha256 }
    x64dbg = @{ Tag = 'test'; Asset = $Asset; Sha256 = $ExpectedSha256 }
}

try {
    switch ($Mode) {
        'download' {
            $path = Get-VerifiedDownload 'https://example.invalid/re-tool' $Asset $ExpectedSha256
            [Console]::Out.WriteLine("VERIFIED_PATH=$path")
            exit 0
        }
        'ghidra' {
            $tool = @{
                min     = '12.2'
                source  = 'github:NationalSecurityAgency/ghidra'
                purpose = 'Ghidra'
            }
            $ok = Install-GhidraFromRelease $tool
            if (-not $ok) { exit 2 }
            exit 0
        }
        'x64dbg' {
            $tool = @{
                min     = '2026-05-27'
                source  = 'github:x64dbg/x64dbg'
                purpose = 'x64dbg'
            }
            $ok = Install-X64DbgFromRelease $tool
            if (-not $ok) { exit 2 }
            exit 0
        }
    }
}
catch {
    [Console]::Error.WriteLine("INSTALL_FAILED: $($_.Exception.Message)")
    exit 1
}
'@
    [IO.File]::WriteAllText($script:HarnessPath, $harness, [Text.UTF8Encoding]::new($false))

    function Invoke-ReHarness {
        param(
            [Parameter(Mandatory)][ValidateSet('download', 'ghidra', 'x64dbg')][string]$Mode,
            [Parameter(Mandatory)][string]$WorkName,
            [Parameter(Mandatory)][string]$FixturePath,
            [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedSha256,
            [Parameter(Mandatory)][string]$Asset
        )
        $workRoot = Assert-TestDrivePath (Join-Path -Path $script:TestDriveRoot -ChildPath $WorkName)
        $argList = @(
            '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', $script:HarnessPath,
            '-Mode', $Mode,
            '-WorkRoot', $workRoot,
            '-ModulePath', $script:ModulePath,
            '-FunctionsPath', $script:FunctionsPath,
            '-ExpectedSha256', $ExpectedSha256,
            '-FixturePath', $FixturePath,
            '-Asset', $Asset
        )
        $result = Invoke-Bounded -Exe $script:Pwsh -ArgList $argList
        return [pscustomobject]@{
            TimedOut = $result.TimedOut
            ExitCode = $result.ExitCode
            Stdout   = $result.Stdout
            Stderr   = $result.Stderr
            WorkRoot = $workRoot
        }
    }

    $script:PayloadBytes = [byte[]](0..255)
    $script:PayloadPath = New-TestFile -Path (Join-Path -Path $TestDrive -ChildPath 'payloads\re-tool.bin') -Bytes $script:PayloadBytes
    $script:PayloadHash = Get-FileSha256 -Path $script:PayloadPath
    $script:WrongHash = if ($script:PayloadHash -eq ('0' * 64)) { '1' * 64 } else { '0' * 64 }
}

AfterAll {
    Remove-Module -Name ReTools -Force -ErrorAction SilentlyContinue
}

Describe 'ReTools SHA-256 verification' {
    It 'accepts a matching SHA-256 case-insensitively and keeps the download' {
        $path = Copy-TestFile -Source $script:PayloadPath -Destination (Join-Path -Path $TestDrive -ChildPath 'accepted\tool.bin')

        Test-FileSha256 -Path $path -ExpectedSha256 $script:PayloadHash.ToUpperInvariant() | Should -BeTrue
        $result = Confirm-DownloadedFile -Path $path -ExpectedSha256 $script:PayloadHash.ToUpperInvariant()

        $result.Verified | Should -BeTrue
        $result.Deleted | Should -BeFalse
        $result.Expected | Should -Be $script:PayloadHash
        $result.Actual | Should -Be $script:PayloadHash
        Test-Path -LiteralPath $path -PathType Leaf | Should -BeTrue
        Get-FileSha256 -Path $path | Should -Be $script:PayloadHash
    }

    It 'rejects a wrong expected SHA-256, reports both hashes, and deletes the download' {
        $path = Copy-TestFile -Source $script:PayloadPath -Destination (Join-Path -Path $TestDrive -ChildPath 'mismatch\tool.bin')

        $result = Confirm-DownloadedFile -Path $path -ExpectedSha256 $script:WrongHash

        $result.Verified | Should -BeFalse
        $result.Deleted | Should -BeTrue
        $result.Expected | Should -Be $script:WrongHash
        $result.Actual | Should -Be $script:PayloadHash
        Test-Path -LiteralPath $path | Should -BeFalse
    }

    It 'fails closed when the expected checksum is <Name>' -ForEach @(
        @{ Name = 'missing'; Expected = '' }
        @{ Name = 'whitespace'; Expected = '   ' }
        @{ Name = 'short hex'; Expected = 'a' * 63 }
        @{ Name = 'non-hex'; Expected = 'g' * 64 }
        @{ Name = 'overlong'; Expected = 'a' * 65 }
    ) {
        $path = Copy-TestFile -Source $script:PayloadPath -Destination (Join-Path -Path $TestDrive -ChildPath "invalid-$Name\tool.bin")

        Test-FileSha256 -Path $path -ExpectedSha256 $Expected | Should -BeFalse
        $result = Confirm-DownloadedFile -Path $path -ExpectedSha256 $Expected

        $result.Verified | Should -BeFalse
        $result.Deleted | Should -BeTrue
        Test-Path -LiteralPath $path | Should -BeFalse
    }

    It 'fails without deleting anything when the downloaded file is absent' {
        $path = Join-Path -Path $TestDrive -ChildPath 'absent\tool.bin'

        $result = Confirm-DownloadedFile -Path $path -ExpectedSha256 $script:PayloadHash

        $result.Verified | Should -BeFalse
        $result.Deleted | Should -BeFalse
        $result.Actual | Should -BeNullOrEmpty
        Test-Path -LiteralPath $path | Should -BeFalse
    }
}

Describe 'download and install orchestration' {
    BeforeAll {
        $script:GhidraAsset = 'ghidra_12.2_PUBLIC_20261016.zip'
        $script:X64DbgAsset = 'snapshot_2026-05-27_12-11.zip'

        $script:GhidraZip = New-TestZip -Path (Join-Path -Path $TestDrive -ChildPath 'archives\ghidra-fixture.zip') -Entries @(
            @{ Name = 'Ghidra/application.properties'; Content = "application.version=12.2`n" }
            @{ Name = 'Ghidra/support/analyzeHeadless.bat'; Content = '@echo off' }
        )
        $script:GhidraZipHash = Get-FileSha256 -Path $script:GhidraZip

        $script:X64DbgZip = New-TestZip -Path (Join-Path -Path $TestDrive -ChildPath 'archives\x64dbg-fixture.zip') -Entries @(
            @{ Name = 'x64dbg.exe'; Content = 'not a real executable; never run' }
            @{ Name = 'x64/x64dbg.exe'; Content = 'not a real executable; never run' }
        )
        $script:X64DbgZipHash = Get-FileSha256 -Path $script:X64DbgZip
    }

    It 'returns success and keeps a verified download in download-only mode' {
        $result = Invoke-ReHarness -Mode download -WorkName 'download-match' `
            -FixturePath $script:PayloadPath -ExpectedSha256 $script:PayloadHash.ToUpperInvariant() -Asset 're-tool.bin'

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because ($result.Stdout + $result.Stderr)
        $result.Stdout | Should -Match 'VERIFIED_PATH='
        $downloaded = Join-Path -Path $result.WorkRoot -ChildPath 'temp\iss-re-tool.bin'
        Test-Path -LiteralPath $downloaded -PathType Leaf | Should -BeTrue
        Get-FileSha256 -Path $downloaded | Should -Be $script:PayloadHash
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeFalse
    }

    It 'exits non-zero and discards the download in download-only mode on mismatch' {
        $result = Invoke-ReHarness -Mode download -WorkName 'download-mismatch' `
            -FixturePath $script:PayloadPath -ExpectedSha256 $script:WrongHash -Asset 're-tool.bin'

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $combined = $result.Stdout + "`n" + $result.Stderr
        $combined | Should -Match 'INSTALL_FAILED: SHA-256 mismatch'
        $combined | Should -Match ([regex]::Escape($script:WrongHash))
        $combined | Should -Match ([regex]::Escape($script:PayloadHash))
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'temp\iss-re-tool.bin') | Should -BeFalse
    }

    It 'stops <Mode> before extraction or install after a checksum mismatch' -ForEach @(
        @{ Mode = 'ghidra'; Work = 'ghidra-mismatch'; Asset = 'ghidra_12.2_PUBLIC_20261016.zip' }
        @{ Mode = 'x64dbg'; Work = 'x64dbg-mismatch'; Asset = 'snapshot_2026-05-27_12-11.zip' }
    ) {
        $result = Invoke-ReHarness -Mode $Mode -WorkName $Work -FixturePath $script:PayloadPath `
            -ExpectedSha256 $script:WrongHash -Asset $Asset

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $combined = $result.Stdout + "`n" + $result.Stderr
        $combined | Should -Match 'INSTALL_FAILED: SHA-256 mismatch'
        $combined | Should -Match 'download deleted'

        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'download-called.txt') | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'install') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath "temp\iss-$Asset") | Should -BeFalse
        @(Get-ChildItem -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'temp') `
            -Directory -Filter 'iss-*' -ErrorAction SilentlyContinue) | Should -HaveCount 0
    }

    It 'stops before extraction when the expected checksum is <Name>' -ForEach @(
        @{ Name = 'missing'; Expected = ''; Work = 'missing-checksum' }
        @{ Name = 'whitespace'; Expected = '   '; Work = 'whitespace-checksum' }
        @{ Name = 'malformed'; Expected = 'not-a-sha256'; Work = 'malformed-checksum' }
    ) {
        $result = Invoke-ReHarness -Mode ghidra -WorkName $Work -FixturePath $script:PayloadPath `
            -ExpectedSha256 $Expected -Asset $script:GhidraAsset

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        $combined = $result.Stdout + "`n" + $result.Stderr
        $combined | Should -Match 'INSTALL_FAILED: SHA-256 mismatch'

        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'download-called.txt') | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'install') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath "temp\iss-$script:GhidraAsset") | Should -BeFalse
    }

    It 'accepts a matching Ghidra hash and reaches extraction and the fake install root' {
        $result = Invoke-ReHarness -Mode ghidra -WorkName 'ghidra-match' `
            -FixturePath $script:GhidraZip -ExpectedSha256 $script:GhidraZipHash.ToUpperInvariant() -Asset $script:GhidraAsset

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because ($result.Stdout + $result.Stderr)
        $result.Stdout | Should -Match 'SHA-256 verified'
        $result.Stdout | Should -Match 'Ghidra 12.2 installed'
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'install-path-ghidra.txt') | Should -BeTrue
        $installedProperties = Join-Path -Path $result.WorkRoot -ChildPath 'install\ghidra\Ghidra\application.properties'
        Test-Path -LiteralPath $installedProperties -PathType Leaf | Should -BeTrue
        [IO.File]::ReadAllText($installedProperties) | Should -Match 'application\.version=12\.2'
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath "temp\iss-$script:GhidraAsset") | Should -BeFalse
    }

    It 'accepts a matching x64dbg hash and reaches extraction and the fake install root' {
        $result = Invoke-ReHarness -Mode x64dbg -WorkName 'x64dbg-match' `
            -FixturePath $script:X64DbgZip -ExpectedSha256 $script:X64DbgZipHash -Asset $script:X64DbgAsset

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 0 -Because ($result.Stdout + $result.Stderr)
        $result.Stdout | Should -Match 'SHA-256 verified'
        $result.Stdout | Should -Match 'x64dbg 2026-05-27 installed'
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeTrue
        $marker = Join-Path -Path $result.WorkRoot -ChildPath 'install\x64dbg\iss-version.txt'
        Test-Path -LiteralPath $marker -PathType Leaf | Should -BeTrue
        $markerLines = [IO.File]::ReadAllLines($marker)
        $markerLines[0] | Should -Be '2026-05-27'
        $markerLines | Should -Contain "asset=$script:X64DbgAsset"
        $markerLines | Should -Contain "sha256=$script:X64DbgZipHash"
    }

    It 'cleans the download and staging area when a verified archive cannot be extracted' {
        $badZip = New-TestFile -Path (Join-Path -Path $TestDrive -ChildPath 'archives\not-a-zip.zip') `
            -Bytes ([Text.Encoding]::ASCII.GetBytes('this is not a zip archive'))
        $badZipHash = Get-FileSha256 -Path $badZip
        $result = Invoke-ReHarness -Mode ghidra -WorkName 'bad-archive-cleanup' `
            -FixturePath $badZip -ExpectedSha256 $badZipHash -Asset $script:GhidraAsset

        $result.TimedOut | Should -BeFalse
        $result.ExitCode | Should -Be 1
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'extract-called.txt') | Should -BeTrue
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'install') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath "temp\iss-$script:GhidraAsset") | Should -BeFalse
        @(Get-ChildItem -LiteralPath (Join-Path -Path $result.WorkRoot -ChildPath 'temp') `
            -Directory -Filter 'iss-ghidra-*' -ErrorAction SilentlyContinue) | Should -HaveCount 0
    }
}

Describe 'Expand-ZipArchive extraction safety' {
    It 'extracts a valid archive' {
        $zip = New-TestZip -Path (Join-Path -Path $TestDrive -ChildPath 'zip-valid\valid.zip') -Entries @(
            @{ Name = 'tool/data/readme.txt'; Content = 'ok' }
        )
        $destination = Join-Path -Path $TestDrive -ChildPath 'zip-valid\out'

        $resolved = Expand-ZipArchive -ZipPath $zip -Destination $destination

        $resolved | Should -Be (Resolve-Path -LiteralPath $destination).Path
        [IO.File]::ReadAllText((Join-Path -Path $destination -ChildPath 'tool\data\readme.txt')) | Should -Be 'ok'
    }

    It 'rejects an unsafe archive entry: <Case>' -ForEach @(
        @{ Case = 'parent traversal'; Entry = '../escaped-parent.txt'; Outside = 'escaped-parent.txt' }
        @{ Case = 'nested traversal'; Entry = 'sub/../../escaped-nested.txt'; Outside = 'escaped-nested.txt' }
        @{ Case = 'backslash traversal'; Entry = '..\escaped-backslash.txt'; Outside = 'escaped-backslash.txt' }
    ) {
        $caseDir = Join-Path -Path $TestDrive -ChildPath "zip-unsafe-$($Case -replace ' ', '-')"
        $zip = New-TestZip -Path (Join-Path -Path $caseDir -ChildPath 'unsafe.zip') -Entries @(
            @{ Name = 'safe.txt'; Content = 'would be extracted before the bad entry' }
            @{ Name = $Entry; Content = 'must not escape' }
        )
        $destination = Join-Path -Path $caseDir -ChildPath 'out'
        $outside = Join-Path -Path $TestDrive -ChildPath $Outside

        { Expand-ZipArchive -ZipPath $zip -Destination $destination } | Should -Throw
        Test-Path -LiteralPath $outside | Should -BeFalse
        Test-Path -LiteralPath $destination | Should -BeFalse
    }

    It 'rejects an absolute archive entry that points outside the destination' {
        $outside = Join-Path -Path $TestDrive -ChildPath 'escaped-absolute.txt'
        $caseDir = Join-Path -Path $TestDrive -ChildPath 'zip-unsafe-absolute'
        $zip = New-TestZip -Path (Join-Path -Path $caseDir -ChildPath 'unsafe.zip') -Entries @(
            @{ Name = $outside.Replace('\', '/'); Content = 'must not escape' }
        )
        $destination = Join-Path -Path $caseDir -ChildPath 'out'

        { Expand-ZipArchive -ZipPath $zip -Destination $destination } | Should -Throw
        Test-Path -LiteralPath $outside | Should -BeFalse
        Test-Path -LiteralPath $destination | Should -BeFalse
    }

    It 'does not leave a destination or partial files when the archive is malformed' {
        $badZip = New-TestFile -Path (Join-Path -Path $TestDrive -ChildPath 'zip-bad\bad.zip') `
            -Bytes ([Text.Encoding]::ASCII.GetBytes('not a zip'))
        $destination = Join-Path -Path $TestDrive -ChildPath 'zip-bad\out'

        { Expand-ZipArchive -ZipPath $badZip -Destination $destination } | Should -Throw
        Test-Path -LiteralPath $destination | Should -BeFalse
    }
}

Describe 'Isolation' {
    It 'left the real installer and RE module unchanged' {
        (Get-FileHash -LiteralPath $script:InstallerPath -Algorithm SHA256).Hash | Should -Be $script:InstallerHash
        (Get-FileHash -LiteralPath $script:ModulePath -Algorithm SHA256).Hash | Should -Be $script:ModuleHash
    }

    It 'used only TestDrive for harness work roots' {
        $harness = [IO.File]::ReadAllText($script:HarnessPath)
        $harness | Should -Match 'ISS_DEVTOOLS_ROOT'
        $harness | Should -Match '\$env:TEMP = \$temp'
        $harness | Should -Match '\$env:TMP = \$temp'
    }
}
