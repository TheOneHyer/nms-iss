<#
.SYNOPSIS
    Reading, updating, and rendering the tools inventory (tools/tools.toml).

.DESCRIPTION
    tools/tools.toml uses a deliberately flat TOML subset: top-level keys,
    `[table]` / `[a.b]` headers, and `key = value` lines whose value is a basic
    quoted string or an integer, with optional `#` comments. This module reads
    and edits exactly that subset without any external dependency.

    Edits are line-based so comments, ordering, and formatting survive.

    Exported functions:
      Read-ToolsInventory       parse a tools.toml file into ordered tables
      ConvertFrom-ToolsToml     parse tools.toml text
      Set-ToolsTomlValue        set one key in one table (text in, text out)
      Set-ToolRecordedVersion   set [tool.<name>].recorded in a file
      ConvertTo-ToolsMarkdown   render the docs/tools.md text from parsed tables
      Update-ToolsMarkdown      read a tools.toml and write docs/tools.md
      Get-VersionFromText       first dotted version number in a text
      Compare-ToolVersion       compare two version strings numerically
#>

Set-StrictMode -Version Latest

function ConvertFrom-TomlBasicString([string]$Inner) {
    $sb = [System.Text.StringBuilder]::new()
    $i = 0
    while ($i -lt $Inner.Length) {
        $c = $Inner[$i]
        if ($c -eq '\' -and $i + 1 -lt $Inner.Length) {
            $n = $Inner[$i + 1]
            switch ($n) {
                '\' { [void]$sb.Append('\') }
                '"' { [void]$sb.Append('"') }
                'n' { [void]$sb.Append("`n") }
                't' { [void]$sb.Append("`t") }
                'r' { [void]$sb.Append("`r") }
                default { [void]$sb.Append($c); [void]$sb.Append($n) }
            }
            $i += 2
            continue
        }
        [void]$sb.Append($c)
        $i++
    }
    return $sb.ToString()
}

function ConvertTo-TomlBasicString([string]$Value) {
    $escaped = $Value.Replace('\', '\\').Replace('"', '\"')
    return '"' + $escaped + '"'
}

# Matches: key = "basic string" [# comment]  |  key = 123 [# comment]
$script:KeyValuePattern = '^\s*(?<key>[A-Za-z0-9_\-]+)\s*=\s*(?:"(?<str>(?:[^"\\]|\\.)*)"|(?<int>-?\d+))\s*(?:#.*)?$'
$script:HeaderPattern = '^\s*\[(?<name>[A-Za-z0-9_\-\.]+)\]\s*(?:#.*)?$'

function ConvertFrom-ToolsToml {
    <#
    .SYNOPSIS
        Parses tools.toml text. Returns an ordered dictionary: table name ('' for
        top-level keys) -> ordered dictionary of key -> value.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Text)

    $tables = [ordered]@{}
    $tables[''] = [ordered]@{}
    $current = ''
    $lineNo = 0
    foreach ($line in ($Text -split "`r?`n")) {
        $lineNo++
        $trim = $line.Trim()
        if ($trim -eq '' -or $trim.StartsWith('#')) { continue }
        $h = [regex]::Match($line, $script:HeaderPattern)
        if ($h.Success) {
            $current = $h.Groups['name'].Value
            if (-not $tables.Contains($current)) { $tables[$current] = [ordered]@{} }
            continue
        }
        $kv = [regex]::Match($line, $script:KeyValuePattern)
        if ($kv.Success) {
            $key = $kv.Groups['key'].Value
            if ($kv.Groups['str'].Success) {
                $tables[$current][$key] = ConvertFrom-TomlBasicString $kv.Groups['str'].Value
            }
            else {
                $tables[$current][$key] = [int64]$kv.Groups['int'].Value
            }
            continue
        }
        throw "tools.toml line ${lineNo}: unsupported syntax: $line"
    }
    return $tables
}

function Read-ToolsInventory {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Path)
    $text = [System.IO.File]::ReadAllText($Path)
    return ConvertFrom-ToolsToml -Text $text
}

function Set-ToolsTomlValue {
    <#
    .SYNOPSIS
        Returns $Text with `<Key> = "<Value>"` set inside table [<Table>]. Replaces
        an existing line for the key, or inserts one after the table's last
        key line. Throws if the table does not exist.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Text,
        [Parameter(Mandatory)][string]$Table,
        [Parameter(Mandatory)][string]$Key,
        [Parameter(Mandatory)][AllowEmptyString()][string]$Value
    )
    # Always emit LF: .gitattributes sets eol=lf, so CRLF input is normalized.
    $newline = "`n"
    $lines = [System.Collections.Generic.List[string]]::new()
    foreach ($l in ($Text -split "`r?`n")) { $lines.Add($l) }

    $start = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $h = [regex]::Match($lines[$i], $script:HeaderPattern)
        if ($h.Success -and $h.Groups['name'].Value -eq $Table) { $start = $i; break }
    }
    if ($start -lt 0) { throw "table [$Table] not found" }

    $end = $lines.Count
    for ($i = $start + 1; $i -lt $lines.Count; $i++) {
        if ([regex]::IsMatch($lines[$i], $script:HeaderPattern)) { $end = $i; break }
    }

    # Note: PowerShell variable names are case-insensitive; keep this name distinct from $newline.
    $keyLine = "$Key = $(ConvertTo-TomlBasicString $Value)"
    $lastKey = $start
    for ($i = $start + 1; $i -lt $end; $i++) {
        $kv = [regex]::Match($lines[$i], $script:KeyValuePattern)
        if ($kv.Success) {
            $lastKey = $i
            if ($kv.Groups['key'].Value -eq $Key) {
                $lines[$i] = $keyLine
                return ($lines -join $newline)
            }
        }
    }
    $lines.Insert($lastKey + 1, $keyLine)
    return ($lines -join $newline)
}

function Set-ToolRecordedVersion {
    [CmdletBinding(SupportsShouldProcess)]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Tool,
        [Parameter(Mandatory)][AllowEmptyString()][string]$Version
    )
    $text = [System.IO.File]::ReadAllText($Path)
    $updated = Set-ToolsTomlValue -Text $text -Table "tool.$Tool" -Key 'recorded' -Value $Version
    if ($updated -ne $text -and $PSCmdlet.ShouldProcess($Path, "record $Tool = $Version")) {
        # LF-only, UTF-8 without BOM (matches .gitattributes eol=lf).
        [System.IO.File]::WriteAllText($Path, $updated, [System.Text.UTF8Encoding]::new($false))
    }
}

function Format-MdCell([AllowNull()][object]$Value) {
    if ($null -eq $Value) { return '' }
    return ([string]$Value).Replace('|', '\|').Replace("`r", ' ').Replace("`n", ' ')
}

function Format-SourceCell([string]$Source) {
    if ([string]::IsNullOrWhiteSpace($Source)) { return '' }
    $idx = $Source.IndexOf(':')
    if ($idx -lt 0) { return '`' + (Format-MdCell $Source) + '`' }
    $channel = $Source.Substring(0, $idx)
    $id = $Source.Substring($idx + 1)
    $cell = switch ($channel) {
        'winget' { "winget ``$id``" }
        'rustup' { "rustup ``$id`` (https://rustup.rs)" }
        'psgallery' { "PowerShell Gallery ``$id`` (https://www.powershellgallery.com/packages/$id)" }
        'crates.io' { "crates.io ``$id`` (https://crates.io/crates/$id)" }
        'github' { "GitHub releases (https://github.com/$id/releases)" }
        default { "``$Source``" }
    }
    return (Format-MdCell $cell)
}

function ConvertTo-ToolsMarkdown {
    <#
    .SYNOPSIS
        Renders docs/tools.md from the output of ConvertFrom-ToolsToml.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][System.Collections.IDictionary]$Inventory)

    $nl = "`n"
    $sb = [System.Text.StringBuilder]::new()
    [void]$sb.Append('# Tools inventory' + $nl + $nl)
    [void]$sb.Append('<!-- Generated from tools/tools.toml by tools/install-devtools.ps1. Do not edit by hand. -->' + $nl + $nl)
    [void]$sb.Append('Every developer tool ISS needs, with its purpose, the minimum version the doctor accepts, ' +
        'the version recorded on the developer machine, and its official first-party source. ' +
        'An empty "Recorded" cell means the installer has not recorded that tool yet.' + $nl + $nl)
    [void]$sb.Append('| Tool | Purpose | Min | Recorded | Official source | First spec |' + $nl)
    [void]$sb.Append('|------|---------|-----|----------|-----------------|------------|' + $nl)
    foreach ($name in $Inventory.Keys) {
        if (-not ([string]$name).StartsWith('tool.')) { continue }
        $t = $Inventory[$name]
        $tool = ([string]$name).Substring(5)
        $get = { param($k) if ($t.Contains($k)) { $t[$k] } else { '' } }
        $row = '| {0} | {1} | {2} | {3} | {4} | {5} |' -f `
            (Format-MdCell $tool), (Format-MdCell (& $get 'purpose')), (Format-MdCell (& $get 'min')),
            (Format-MdCell (& $get 'recorded')), (Format-SourceCell ([string](& $get 'source'))),
            (Format-MdCell (& $get 'first_spec'))
        [void]$sb.Append($row + $nl)
    }
    if ($Inventory.Contains('python_probe')) {
        $p = $Inventory['python_probe']
        [void]$sb.Append($nl + '## Python probe pins' + $nl + $nl)
        [void]$sb.Append('| Key | Value |' + $nl + '|-----|-------|' + $nl)
        foreach ($k in $p.Keys) {
            [void]$sb.Append(('| {0} | {1} |' -f (Format-MdCell $k), (Format-MdCell $p[$k])) + $nl)
        }
    }
    return $sb.ToString()
}

function Update-ToolsMarkdown {
    [CmdletBinding(SupportsShouldProcess)]
    param(
        [Parameter(Mandatory)][string]$TomlPath,
        [Parameter(Mandatory)][string]$OutPath
    )
    $md = ConvertTo-ToolsMarkdown -Inventory (Read-ToolsInventory -Path $TomlPath)
    if ($PSCmdlet.ShouldProcess($OutPath, 'write tools inventory markdown')) {
        $dir = Split-Path -Parent $OutPath
        if ($dir -and -not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Path $dir) }
        # LF-only, UTF-8 without BOM (matches .gitattributes eol=lf).
        $md = $md.Replace("`r`n", "`n")
        [System.IO.File]::WriteAllText($OutPath, $md, [System.Text.UTF8Encoding]::new($false))
    }
    return $md
}

function Get-VersionFromText {
    <# Returns the first dotted numeric version (e.g. 2.53.0) in $Text, or $null. #>
    param([AllowNull()][string]$Text)
    if ([string]::IsNullOrEmpty($Text)) { return $null }
    $m = [regex]::Match($Text, '\d+(?:\.\d+)+')
    if ($m.Success) { return $m.Value }
    return $null
}

function Compare-ToolVersion {
    <#
    .SYNOPSIS
        Compares two version strings by their numeric components (any non-digit
        separates components, so 1.100.1, 2.53.0.windows.2, and 2026-05-27 all
        work). Missing trailing components count as 0. Returns -1, 0, or 1.
    #>
    param([Parameter(Mandatory)][string]$A, [Parameter(Mandatory)][string]$B)
    $pa = @([regex]::Matches($A, '\d+') | ForEach-Object { [decimal]$_.Value })
    $pb = @([regex]::Matches($B, '\d+') | ForEach-Object { [decimal]$_.Value })
    $n = [Math]::Max($pa.Count, $pb.Count)
    for ($i = 0; $i -lt $n; $i++) {
        $x = if ($i -lt $pa.Count) { $pa[$i] } else { 0 }
        $y = if ($i -lt $pb.Count) { $pb[$i] } else { 0 }
        if ($x -lt $y) { return -1 }
        if ($x -gt $y) { return 1 }
    }
    return 0
}

Export-ModuleMember -Function ConvertFrom-ToolsToml, Read-ToolsInventory, Set-ToolsTomlValue,
    Set-ToolRecordedVersion, ConvertTo-ToolsMarkdown, Update-ToolsMarkdown,
    Get-VersionFromText, Compare-ToolVersion
