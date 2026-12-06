#Requires -Version 7
<#
.SYNOPSIS
    PreToolUse guardrail that asks before a tool call touches NMS saves,
    the game installation, or save backups.

.DESCRIPTION
    Reads the Kiro hook JSON payload from stdin and extracts candidate paths:
    the tokenized `command` for execute_bash/execute_pwsh, and `path`,
    `targetFile`, `sourcePath`, and `destinationPath` for file tools.

    Protected roots are the game and saves paths recorded in .iss/local.toml
    (when present), $env:APPDATA\HelloGames\NMS, and
    $env:USERPROFILE\NMS-Save-Backups. The name patterns HelloGames,
    No Man's Sky, and NMS-Save-Backups also match any path segment, so
    relocated copies stay protected.

    Classification mirrors the iss-logic path_guard classifier: strip
    surrounding quotes, unify separators, lowercase, collapse . and ..
    segments, trim trailing separators, then prefix-match on segment
    boundaries. On a hit the script prints one hookSpecificOutput JSON
    object with permissionDecision "ask". Any internal error also emits
    "ask" (fail-safe).

.PARAMETER DryRun
    Accepted for parity with the other tools scripts. This script is
    read-only, so it behaves identically with or without -DryRun.

.NOTES
    Exit codes: 0 always. A hit or an internal error prints an "ask"
    decision; an unrelated path prints nothing.
#>
[CmdletBinding()]
param(
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..\..')).Path
$LocalConfigPath = Join-Path -Path $RepoRoot -ChildPath '.iss\local.toml'
$NamePatterns = @('HelloGames', "No Man's Sky", 'NMS-Save-Backups')

function Write-AskDecision([string]$Reason) {
    $payload = [ordered]@{
        hookSpecificOutput = [ordered]@{
            permissionDecision       = 'ask'
            permissionDecisionReason = $Reason
        }
    }
    [Console]::Out.WriteLine(($payload | ConvertTo-Json -Compress -Depth 5))
}

function Get-PropertyValue([object]$InputObject, [string]$Name) {
    if ($null -eq $InputObject) { return $null }
    $property = $InputObject.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}

function Get-EnvironmentOrDefault([string]$Name, [string]$Fallback) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrWhiteSpace($value)) { return $Fallback }
    return $value
}

function ConvertFrom-TomlBasicString([string]$Value) {
    # The doctor writes Windows paths as TOML basic strings. Only the two
    # escapes a path can contain are decoded: \\ and \".
    return $Value.Replace('\\', '\').Replace('\"', '"')
}

function Get-LocalConfigRoots([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return @() }
    $content = [IO.File]::ReadAllText($Path)
    $roots = [System.Collections.Generic.List[string]]::new()
    foreach ($key in @('game_dir', 'saves_dir')) {
        $pattern = '(?m)^\s*' + [regex]::Escape($key) + '\s*=\s*"((?:\\.|[^"\\])*)"'
        $match = [regex]::Match($content, $pattern)
        if ($match.Success) {
            $roots.Add((ConvertFrom-TomlBasicString $match.Groups[1].Value))
        }
    }
    return @($roots)
}

function ConvertTo-NormalizedPath([string]$Value) {
    if ($null -eq $Value) { return '' }
    $text = $Value.Trim()

    # Strip matching surrounding quotes. The tokenizer keeps quotes so a
    # quoted path with spaces stays one candidate; normalization removes them.
    while ($text.Length -ge 2) {
        $first = $text[0]
        $last = $text[$text.Length - 1]
        $doubleQuoted = $first -eq '"' -and $last -eq '"'
        $singleQuoted = $first -eq "'" -and $last -eq "'"
        if (-not ($doubleQuoted -or $singleQuoted)) { break }
        $text = $text.Substring(1, $text.Length - 2).Trim()
    }

    $text = $text.Replace('/', '\').ToLowerInvariant()
    $segments = $text.Split('\')
    $stack = [System.Collections.Generic.List[string]]::new()

    foreach ($segment in $segments) {
        if ([string]::IsNullOrEmpty($segment) -or $segment -eq '.') { continue }
        if ($segment -eq '..') {
            $canPop = $stack.Count -gt 0 -and $stack[$stack.Count - 1] -ne '..'
            $atDriveRoot = $stack.Count -eq 1 -and $stack[0] -match '^[a-z]:$'
            if ($canPop -and -not $atDriveRoot) {
                $stack.RemoveAt($stack.Count - 1)
            }
            elseif (-not $canPop) {
                # Preserve leading .. for relative paths. For absolute paths
                # the drive root is the top, handled by $atDriveRoot above.
                $stack.Add('..')
            }
            continue
        }
        $stack.Add($segment)
    }

    return ($stack -join '\')
}

function Test-PathUnderRoot([string]$NormalizedPath, [string]$NormalizedRoot) {
    if ([string]::IsNullOrEmpty($NormalizedPath)) { return $false }
    if ([string]::IsNullOrEmpty($NormalizedRoot)) { return $false }
    if ($NormalizedPath -eq $NormalizedRoot) { return $true }
    return $NormalizedPath.StartsWith($NormalizedRoot + '\', [StringComparison]::Ordinal)
}

function Test-NamePatternMatch([string]$NormalizedPath, [string]$Pattern) {
    $normalizedPattern = ConvertTo-NormalizedPath $Pattern
    if ([string]::IsNullOrEmpty($normalizedPattern)) { return $false }

    $pathSegments = @($NormalizedPath.Split('\'))
    $patternSegments = @($normalizedPattern.Split('\'))
    if ($patternSegments.Count -gt $pathSegments.Count) { return $false }

    for ($start = 0; $start -le $pathSegments.Count - $patternSegments.Count; $start++) {
        $matched = $true
        for ($offset = 0; $offset -lt $patternSegments.Count; $offset++) {
            if ($pathSegments[$start + $offset] -ne $patternSegments[$offset]) {
                $matched = $false
                break
            }
        }
        if ($matched) { return $true }
    }
    return $false
}

function Get-ProtectedRoots {
    $rawRoots = [System.Collections.Generic.List[string]]::new()
    foreach ($root in (Get-LocalConfigRoots $LocalConfigPath)) { $rawRoots.Add($root) }

    $appData = Get-EnvironmentOrDefault 'APPDATA' (Join-Path -Path $HOME -ChildPath 'AppData\Roaming')
    $rawRoots.Add((Join-Path -Path $appData -ChildPath 'HelloGames\NMS'))

    $userProfile = Get-EnvironmentOrDefault 'USERPROFILE' $HOME
    $rawRoots.Add((Join-Path -Path $userProfile -ChildPath 'NMS-Save-Backups'))

    $normalizedRoots = [System.Collections.Generic.List[string]]::new()
    foreach ($rawRoot in $rawRoots) {
        $normalized = ConvertTo-NormalizedPath $rawRoot
        if (-not [string]::IsNullOrEmpty($normalized) -and -not $normalizedRoots.Contains($normalized)) {
            $normalizedRoots.Add($normalized)
        }
    }
    return @($normalizedRoots)
}

function Split-CommandTokens([string]$Command) {
    $tokens = [System.Collections.Generic.List[string]]::new()
    $current = [System.Text.StringBuilder]::new()
    $quote = [char]0
    $inToken = $false

    for ($index = 0; $index -lt $Command.Length; $index++) {
        $char = $Command[$index]

        if ($quote -ne [char]0) {
            if ($char -eq $quote) {
                $nextIsQuote = $index + 1 -lt $Command.Length -and $Command[$index + 1] -eq $quote
                if ($quote -eq "'" -and $nextIsQuote) {
                    # PowerShell escapes a literal apostrophe inside a
                    # single-quoted string by doubling it.
                    [void]$current.Append($char)
                    $index++
                    continue
                }
                $quote = [char]0
            }
            [void]$current.Append($char)
            continue
        }

        if ($char -eq '"' -or $char -eq "'") {
            $quote = $char
            $inToken = $true
            [void]$current.Append($char)
            continue
        }

        $isSeparator = [char]::IsWhiteSpace($char) -or
            $char -eq ';' -or $char -eq '|' -or $char -eq '&' -or
            $char -eq '<' -or $char -eq '>'
        if ($isSeparator) {
            if ($inToken) {
                $tokens.Add($current.ToString())
                [void]$current.Clear()
                $inToken = $false
            }
            continue
        }

        $inToken = $true
        [void]$current.Append($char)
    }

    if ($inToken) { $tokens.Add($current.ToString()) }
    return @($tokens)
}

function Get-CandidatePaths([object]$Payload) {
    $candidates = [System.Collections.Generic.List[string]]::new()

    $toolInput = Get-PropertyValue $Payload 'tool_input'
    if ($null -eq $toolInput) { $toolInput = Get-PropertyValue $Payload 'toolInput' }
    if ($null -eq $toolInput) { $toolInput = Get-PropertyValue $Payload 'input' }
    if ($null -eq $toolInput) { $toolInput = $Payload }

    $toolName = Get-PropertyValue $Payload 'tool_name'
    if ($null -eq $toolName) { $toolName = Get-PropertyValue $Payload 'toolName' }
    if ($null -eq $toolName) { $toolName = Get-PropertyValue $Payload 'tool' }

    $command = Get-PropertyValue $toolInput 'command'
    $isShellTool = ($toolName -is [string]) -and
        (($toolName -ieq 'execute_bash') -or ($toolName -ieq 'execute_pwsh'))
    if (-not $isShellTool -and [string]::IsNullOrEmpty([string]$toolName)) {
        $isShellTool = $command -is [string]
    }
    if ($isShellTool -and $command -is [string]) {
        foreach ($token in (Split-CommandTokens $command)) {
            if (-not [string]::IsNullOrEmpty($token)) { $candidates.Add($token) }
        }
    }

    foreach ($field in @('path', 'targetFile', 'sourcePath', 'destinationPath')) {
        $value = Get-PropertyValue $toolInput $field
        if ($value -is [string] -and -not [string]::IsNullOrEmpty($value)) {
            $candidates.Add($value)
        }
    }

    return @($candidates)
}

try {
    $rawPayload = [Console]::In.ReadToEnd()
    if ([string]::IsNullOrWhiteSpace($rawPayload)) { throw 'empty hook payload on stdin' }

    $payload = $rawPayload | ConvertFrom-Json
    $protectedRoots = @(Get-ProtectedRoots)
    $candidates = @(Get-CandidatePaths $payload)

    foreach ($candidate in $candidates) {
        $normalizedPath = ConvertTo-NormalizedPath $candidate
        if ([string]::IsNullOrEmpty($normalizedPath)) { continue }

        foreach ($root in $protectedRoots) {
            if (Test-PathUnderRoot $normalizedPath $root) {
                Write-AskDecision ("{0} is under protected root {1}" -f $candidate, $root)
                exit 0
            }
        }

        foreach ($pattern in $NamePatterns) {
            if (Test-NamePatternMatch $normalizedPath $pattern) {
                Write-AskDecision ("{0} is under protected root {1}" -f $candidate, $pattern)
                exit 0
            }
        }
    }

    exit 0
}
catch {
    # Fail-safe: never silently allow a matched call when classification fails.
    Write-AskDecision ("path-guard error: {0}" -f $_.Exception.Message)
    exit 0
}
