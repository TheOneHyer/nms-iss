#Requires -Version 7
<#
.SYNOPSIS
    Clones or updates the read-only reference repositories to their pins.

.DESCRIPTION
    Reads reference/manifest.toml (or -Manifest), clones each repository with
    Git for Windows into its manifest path, checks out the recorded pinned
    commit, and records the actual HEAD back into the manifest. A second run
    fetches and checks out the same commit without error.

    Verification runs rg --fixed-strings <search_probe> from the repository
    root. For clones inside the repo it uses a --glob scoped to the clone, so
    .ignore and .gitignore apply exactly as they do for workspace search.

    Clones are reference material: the script never edits their working files
    after checkout and never makes them writable. .gitignore keeps them out of
    Git history; only the manifest and reference/README.md are committed.

.PARAMETER Manifest
    Manifest file to read. Relative paths resolve from the repository root.
    Default: reference/manifest.toml.

.PARAMETER GitPath
    Git for Windows executable. Default: git.exe from PATH, then the standard
    Git for Windows install location.

.PARAMETER RgPath
    ripgrep executable used for verification. Default: rg.exe from PATH, then
    the Kiro-bundled ripgrep that backs workspace search.

.PARAMETER TimeoutSeconds
    Timeout for each Git or ripgrep invocation. Default: 600.

.PARAMETER DryRun
    Reports the clone/fetch/checkout/write plan. Creates no directory, runs no
    Git command, and writes no manifest or log.

.PARAMETER LogPath
    Progress log file (appended). Default: $env:TEMP\iss-sync-reference.log.
    Ignored with -DryRun.

.EXAMPLE
    pwsh -NoProfile -File tools/sync-reference.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/sync-reference.ps1 -Manifest 'D:\Temp\refs.toml' -DryRun

.NOTES
    Exit codes: 0 = all clones at their pinned commits and every search_probe
    found (or -DryRun plan); 1 = manifest, Git, checkout, or verification
    failure. The last output line is always DONE rc=<n>.
#>
[CmdletBinding()]
param(
    [string]$Manifest = '',
    [string]$GitPath = '',
    [string]$RgPath = '',
    [int]$TimeoutSeconds = 600,
    [switch]$DryRun,
    [string]$LogPath = (Join-Path -Path ([IO.Path]::GetTempPath()) -ChildPath 'iss-sync-reference.log')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')).Path

Import-Module -Name (Join-Path -Path $PSScriptRoot -ChildPath 'lib\ReferenceSync.psm1') -Force

function Write-Info([AllowEmptyString()][string]$Message) {
    [Console]::Out.WriteLine($Message)
    if ($DryRun -or [string]::IsNullOrWhiteSpace($LogPath)) { return }
    try {
        [IO.File]::AppendAllText($LogPath, $Message + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    }
    catch {
        # Logging is best-effort; a log failure must not fail a completed sync.
        $null = $_
    }
}

function Exit-Script([int]$Code) {
    Write-Info "DONE rc=$Code"
    exit $Code
}

function Resolve-GitPath([string]$Requested) {
    if (-not [string]::IsNullOrWhiteSpace($Requested)) {
        if (-not (Test-Path -LiteralPath $Requested -PathType Leaf)) {
            throw "git executable not found: $Requested"
        }
        return (Resolve-Path -LiteralPath $Requested).Path
    }
    $cmd = Get-Command -Name 'git.exe' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($null -ne $cmd) { return $cmd.Source }
    $fallback = Join-Path -Path $env:ProgramFiles -ChildPath 'Git\cmd\git.exe'
    if (Test-Path -LiteralPath $fallback -PathType Leaf) { return $fallback }
    throw 'git.exe not found on PATH or in the standard Git for Windows location'
}

function Format-GitFailure([string]$Action, [object]$Result) {
    $detail = ([string]$Result.StdErr).Trim()
    if ([string]::IsNullOrWhiteSpace($detail)) { $detail = ([string]$Result.StdOut).Trim() }
    if ([string]::IsNullOrWhiteSpace($detail)) { $detail = 'no output' }
    return "$Action failed (exit $($Result.ExitCode)): $detail"
}

function Invoke-GitStep([string]$WorkingDirectory, [string[]]$ArgumentList) {
    return Invoke-ReferenceGit -GitPath $script:git -WorkingDirectory $WorkingDirectory -ArgumentList $ArgumentList -TimeoutSeconds $script:TimeoutSeconds
}

try {
    $manifestPath = $Manifest
    if ([string]::IsNullOrWhiteSpace($manifestPath)) {
        $manifestPath = Join-Path -Path $RepoRoot -ChildPath 'reference\manifest.toml'
    }
    elseif (-not [IO.Path]::IsPathRooted($manifestPath)) {
        $manifestPath = Join-Path -Path $RepoRoot -ChildPath $manifestPath
    }
    $manifestPath = [IO.Path]::GetFullPath($manifestPath)

    $referenceManifest = Read-ReferenceManifest -Path $manifestPath
    $git = $null
    $rg = $null

    foreach ($repo in $referenceManifest.Repositories) {
        $clonePath = Resolve-ReferenceClonePath -RepoRoot $RepoRoot -Path $repo.Path
        Assert-ReferenceClonePath -RepoRoot $RepoRoot -ClonePath $clonePath

        if ($DryRun) {
            $action = if (Test-Path -LiteralPath $clonePath) { 'fetch and check out' } else { 'clone' }
            Write-Info ("DRY RUN: would {0} {1} from {2} into '{3}', check out {4}, and verify search_probe '{5}'." -f
                $action, $repo.Name, $repo.Url, $clonePath, $repo.PinnedCommit, $repo.SearchProbe)
            continue
        }

        if ($null -eq $git) { $git = Resolve-GitPath $GitPath }
        if ($null -eq $rg) {
            $rg = if ([string]::IsNullOrWhiteSpace($RgPath)) { Find-Ripgrep } else { $RgPath }
            if ([string]::IsNullOrWhiteSpace($rg) -or -not (Test-Path -LiteralPath $rg -PathType Leaf)) {
                throw 'rg.exe not found; install ripgrep, add it to PATH, or pass -RgPath. Kiro''s bundled ripgrep was not found.'
            }
        }

        if (Test-Path -LiteralPath $clonePath) {
            if (-not (Test-Path -LiteralPath (Join-Path -Path $clonePath -ChildPath '.git'))) {
                throw "clone path '$clonePath' exists but is not a Git working tree"
            }

            $remote = Invoke-GitStep $clonePath @('remote', 'get-url', 'origin')
            if ($remote.ExitCode -ne 0) { throw (Format-GitFailure "reading origin for '$($repo.Name)'" $remote) }
            if (([string]$remote.StdOut).Trim() -ne $repo.Url) {
                $setUrl = Invoke-GitStep $clonePath @('remote', 'set-url', 'origin', $repo.Url)
                if ($setUrl.ExitCode -ne 0) { throw (Format-GitFailure "setting origin for '$($repo.Name)'" $setUrl) }
            }

            Write-Info "Fetching $($repo.Name) in '$clonePath'"
            $fetch = Invoke-GitStep $clonePath @('fetch', '--tags', 'origin')
            if ($fetch.ExitCode -ne 0) { throw (Format-GitFailure "fetching '$($repo.Name)'" $fetch) }
        }
        else {
            $parent = Split-Path -Parent $clonePath
            if (-not (Test-Path -LiteralPath $parent)) {
                [void](New-Item -ItemType Directory -Path $parent -Force -Confirm:$false)
            }
            Write-Info "Cloning $($repo.Name) from $($repo.Url)"
            $clone = Invoke-GitStep $RepoRoot @('clone', '--', $repo.Url, $clonePath)
            if ($clone.ExitCode -ne 0) { throw (Format-GitFailure "cloning '$($repo.Name)'" $clone) }
        }

        $checkout = Invoke-GitStep $clonePath @('checkout', '--detach', $repo.PinnedCommit)
        if ($checkout.ExitCode -ne 0) { throw (Format-GitFailure "checking out $($repo.PinnedCommit) for '$($repo.Name)'" $checkout) }

        $head = Invoke-GitStep $clonePath @('rev-parse', 'HEAD')
        if ($head.ExitCode -ne 0) { throw (Format-GitFailure "reading HEAD for '$($repo.Name)'" $head) }
        $actualCommit = ([string]$head.StdOut).Trim().ToLowerInvariant()
        if ($actualCommit -ne $repo.PinnedCommit) {
            throw "'$($repo.Name)' HEAD is $actualCommit, expected $($repo.PinnedCommit)"
        }

        if (Set-ReferenceManifestPin -Path $manifestPath -RepositoryId $repo.Id -Commit $actualCommit -DryRun:$DryRun) {
            Write-Info "Recorded $($repo.Name) pinned_commit $actualCommit"
        }

        $verifyArgs = @{
            RgPath       = $rg
            RepoRoot     = $RepoRoot
            ClonePath    = $clonePath
            SearchProbe  = $repo.SearchProbe
            TimeoutSeconds = [Math]::Min($TimeoutSeconds, 120)
        }
        $verification = Test-ReferenceSearchProbe @verifyArgs
        if (-not $verification.Found) {
            $detail = ([string]$verification.Error).Trim()
            if ([string]::IsNullOrWhiteSpace($detail)) { $detail = "rg exit $($verification.ExitCode)"
            }
            throw "search_probe '$($repo.SearchProbe)' was not found in '$clonePath' through workspace search ($detail)"
        }
        Write-Info ("Verified {0}: {1} (pinned_commit {2})" -f $repo.Name, $repo.SearchProbe, $actualCommit)
    }

    if ($DryRun) {
        Write-Info "DRY RUN: no clone, fetch, checkout, or manifest write performed."
    }
    else {
        Write-Info ("Reference sync complete: {0} repository(ies) at their pinned commits." -f @($referenceManifest.Repositories).Count)
    }
    Exit-Script 0
}
catch {
    $reason = $_.Exception.Message
    [Console]::Error.WriteLine("sync-reference: $reason")
    Write-Info "Reference sync FAILED: $reason"
    Exit-Script 1
}
