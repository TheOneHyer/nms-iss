#Requires -Version 7
# Pester 5 tests for the tools inventory and docs/tools.md generation
# (tools/lib/ToolsInventory.psm1). Requirements 2.1, 2.3.
#
# Every file these tests write lives under $TestDrive. The real tools/tools.toml
# and docs/tools.md are only read, and the last Describe checks they are unchanged.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:ModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\ToolsInventory.psm1'
    $script:RealToml = Join-Path -Path $script:RepoRoot -ChildPath 'tools\tools.toml'
    $script:RealMd = Join-Path -Path $script:RepoRoot -ChildPath 'docs\tools.md'
    Import-Module -Name $script:ModulePath -Force

    $script:RealTomlHash = (Get-FileHash -LiteralPath $script:RealToml -Algorithm SHA256).Hash
    $script:RealMdHash = if (Test-Path -LiteralPath $script:RealMd) {
        (Get-FileHash -LiteralPath $script:RealMd -Algorithm SHA256).Hash
    }
    else { $null }

    # Sample inventory. `beta` has an empty `recorded`.
    $script:SampleToml = @'
# sample inventory
schema = 1

[tool.alpha]
purpose = "First sample tool"
min = "1.2"
recorded = "1.2.3"
source = "winget:Vendor.Alpha"
first_spec = "project-foundation"

[tool.beta]
purpose = "Second sample tool, not recorded yet"
min = "0.18"
recorded = ""
source = "crates.io:beta-crate"
first_spec = "project-foundation"

[tool.gamma]
purpose = "Third sample tool"
min = "2026-05-27"
recorded = "2026-05-27"
source = "github:owner/gamma"
first_spec = "later-spec"

[python_probe]
nmspy_default = "187080.0"
pymhf = "0.2.5"
'@

    $script:SampleTomlPath = Join-Path -Path $TestDrive -ChildPath 'tools.toml'
    [System.IO.File]::WriteAllText($script:SampleTomlPath, $script:SampleToml, [System.Text.UTF8Encoding]::new($false))

    function Get-TableRows([string]$Markdown) {
        return @($Markdown -split "`n" | Where-Object { $_.StartsWith('| ') })
    }
}

AfterAll {
    Remove-Module -Name ToolsInventory -Force -ErrorAction SilentlyContinue
}

Describe 'ConvertTo-ToolsMarkdown with a temp tools.toml' {
    BeforeAll {
        $script:Inventory = Read-ToolsInventory -Path $script:SampleTomlPath
        $script:Md = ConvertTo-ToolsMarkdown -Inventory $script:Inventory
    }

    It 'parses every [tool.*] table and the top-level schema key' {
        @($script:Inventory.Keys | Where-Object { $_ -like 'tool.*' }) |
            Should -Be @('tool.alpha', 'tool.beta', 'tool.gamma')
        $script:Inventory[''].schema | Should -Be 1
    }

    It 'writes the table header' {
        $script:Md | Should -Match ([regex]::Escape('| Tool | Purpose | Min | Recorded | Official source | First spec |'))
    }

    It 'renders the row for <Name> with its recorded version' -ForEach @(
        @{ Name = 'alpha'; Row = '| alpha | First sample tool | 1.2 | 1.2.3 | winget `Vendor.Alpha` | project-foundation |' }
        @{ Name = 'gamma'; Row = '| gamma | Third sample tool | 2026-05-27 | 2026-05-27 | GitHub releases (https://github.com/owner/gamma/releases) | later-spec |' }
    ) {
        $script:Md -split "`n" | Should -Contain $Row
    }

    It 'renders a tool with an empty recorded value as an empty cell' {
        $row = '| beta | Second sample tool, not recorded yet | 0.18 |  | crates.io `beta-crate` (https://crates.io/crates/beta-crate) | project-foundation |'
        $script:Md -split "`n" | Should -Contain $row
    }

    It 'renders exactly one row per tool, in file order' {
        $toolRows = @(Get-TableRows $script:Md | Where-Object { $_ -match '^\| (alpha|beta|gamma) \|' })
        $toolRows | Should -HaveCount 3
        $toolRows[0] | Should -BeLike '| alpha |*'
        $toolRows[1] | Should -BeLike '| beta |*'
        $toolRows[2] | Should -BeLike '| gamma |*'
    }

    It 'lists the [python_probe] pins' {
        $lines = $script:Md -split "`n"
        $lines | Should -Contain '## Python probe pins'
        $lines | Should -Contain '| nmspy_default | 187080.0 |'
        $lines | Should -Contain '| pymhf | 0.2.5 |'
    }

    It 'shows a recorded version written by Set-ToolRecordedVersion' {
        $copy = Join-Path -Path $TestDrive -ChildPath 'recorded.toml'
        Copy-Item -LiteralPath $script:SampleTomlPath -Destination $copy
        Set-ToolRecordedVersion -Path $copy -Tool 'beta' -Version '0.22.2' -Confirm:$false
        $md = ConvertTo-ToolsMarkdown -Inventory (Read-ToolsInventory -Path $copy)
        $md -split "`n" | Should -Contain '| beta | Second sample tool, not recorded yet | 0.18 | 0.22.2 | crates.io `beta-crate` (https://crates.io/crates/beta-crate) | project-foundation |'
    }
}

Describe 'Update-ToolsMarkdown' {
    It 'writes the rendered markdown to the given output path' {
        $out = Join-Path -Path $TestDrive -ChildPath 'out\docs\tools.md'
        $returned = Update-ToolsMarkdown -TomlPath $script:SampleTomlPath -OutPath $out -Confirm:$false
        Test-Path -LiteralPath $out | Should -BeTrue
        $written = [System.IO.File]::ReadAllText($out)
        $written | Should -BeExactly $returned
        $written | Should -BeExactly (ConvertTo-ToolsMarkdown -Inventory (Read-ToolsInventory -Path $script:SampleTomlPath))
        $written -split "`n" | Should -Contain '| alpha | First sample tool | 1.2 | 1.2.3 | winget `Vendor.Alpha` | project-foundation |'
    }

    It 'writes nothing with -WhatIf' {
        $out = Join-Path -Path $TestDrive -ChildPath 'whatif\tools.md'
        $null = Update-ToolsMarkdown -TomlPath $script:SampleTomlPath -OutPath $out -WhatIf
        Test-Path -LiteralPath $out | Should -BeFalse
    }
}

Describe 'The real tools/tools.toml (read-only)' {
    BeforeAll {
        $script:RealInventory = Read-ToolsInventory -Path $script:RealToml
        $script:RealRendered = ConvertTo-ToolsMarkdown -Inventory $script:RealInventory
        # Count [tool.*] headers from the raw text, independent of the parser.
        $script:RealToolNames = @([regex]::Matches(
                [System.IO.File]::ReadAllText($script:RealToml),
                '(?m)^\s*\[tool\.(?<n>[A-Za-z0-9_\-]+)\]') | ForEach-Object { $_.Groups['n'].Value })
    }

    It 'contains at least one [tool.*] table' {
        $script:RealToolNames.Count | Should -BeGreaterThan 0
    }

    It 'yields a row for every [tool.*] table' {
        $rows = Get-TableRows $script:RealRendered
        foreach ($name in $script:RealToolNames) {
            $t = $script:RealInventory["tool.$name"]
            $recorded = if ($t.Contains('recorded')) { [string]$t['recorded'] } else { '' }
            $prefix = '| {0} | {1} | {2} | {3} |' -f $name, $t['purpose'], $t['min'], $recorded
            @($rows | Where-Object { $_.StartsWith($prefix) }) | Should -HaveCount 1 -Because "tool '$name'"
        }
    }

    It 'has the python_probe pins' {
        $script:RealInventory.Contains('python_probe') | Should -BeTrue
        $script:RealInventory['python_probe'].Contains('nmspy_default') | Should -BeTrue
        $script:RealInventory['python_probe'].Contains('pymhf') | Should -BeTrue
    }
}

Describe 'Isolation' {
    It 'left the real tools/tools.toml and docs/tools.md unchanged' {
        (Get-FileHash -LiteralPath $script:RealToml -Algorithm SHA256).Hash | Should -Be $script:RealTomlHash
        if ($null -ne $script:RealMdHash) {
            (Get-FileHash -LiteralPath $script:RealMd -Algorithm SHA256).Hash | Should -Be $script:RealMdHash
        }
    }
}
