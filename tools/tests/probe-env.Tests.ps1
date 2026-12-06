#Requires -Version 7
# Pester 5 tests for probe-environment pin selection, interpreter validation,
# and pyMHF mod_dir configuration (tools/lib/ProbeEnv.psm1).
# Requirements 21.1, 21.2, 21.3, 21.4, 21.7.
#
# Every fixture lives under $TestDrive. PyPI release lookups and Python
# interpreter resolution are injected scriptblocks, so these tests never use
# the network, the real game or saves, or an installed Python.

BeforeAll {
    $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    $script:ModulePath = Join-Path -Path $script:RepoRoot -ChildPath 'tools\lib\ProbeEnv.psm1'
    Import-Module -Name $script:ModulePath -Force

    $script:DefaultNmspy = '187080.0'
    $script:Pymhf = '0.2.5'
    $script:PythonOrg313 = 'C:\Users\tester\AppData\Local\Programs\Python\Python313\python.exe'

    $script:ToolsTomlPath = Join-Path -Path $TestDrive -ChildPath 'tools\tools.toml'
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $script:ToolsTomlPath))
    $toml = @"
schema = 1

[python_probe]
nmspy_default = "$script:DefaultNmspy"
pymhf = "$script:Pymhf"
"@
    [IO.File]::WriteAllText($script:ToolsTomlPath, $toml, [Text.UTF8Encoding]::new($false))

    $script:Repo = Join-Path -Path $TestDrive -ChildPath 'repo'
    $script:Probes = Join-Path -Path $script:Repo -ChildPath 'probes'
    $script:LocalConfig = Join-Path -Path $script:Repo -ChildPath '.iss\local.toml'
    $script:Game = Join-Path -Path $TestDrive -ChildPath "game\No Man's Sky"
    $script:Saves = Join-Path -Path $TestDrive -ChildPath 'saves\HelloGames\NMS'

    function Invoke-DryRun {
        param(
            [AllowNull()][string]$Build,
            [scriptblock]$Lookup,
            [string]$InterpreterPath = $script:PythonOrg313,
            [string]$ProbesRoot = $script:Probes,
            [string]$PyMhfConfigPath = (Join-Path -Path $TestDrive -ChildPath 'appdata\pymhf\nmspy\pymhf.local.toml')
        )
        $resolver = [scriptblock]::Create(
            'param($Launcher) ' + "'" + ($InterpreterPath -replace "'", "''") + "'"
        )
        $params = @{
            RepoRoot           = $script:Repo
            ProbesRoot         = $ProbesRoot
            ToolsTomlPath      = $script:ToolsTomlPath
            LocalConfigPath    = $script:LocalConfig
            PyMhfConfigPath    = $PyMhfConfigPath
            PythonPathResolver = $resolver
            DryRun             = $true
        }
        if (-not [string]::IsNullOrWhiteSpace($Build)) { $params.Build = $Build }
        if ($null -ne $Lookup) { $params.PyPiReleaseLookup = $Lookup }
        return Invoke-ProbeEnvironmentSetup @params
    }
}

AfterAll {
    Remove-Module -Name ProbeEnv -Force -ErrorAction SilentlyContinue
    Remove-Module -Name ToolsInventory -Force -ErrorAction SilentlyContinue
}

Describe 'Resolve-NmspyPin through Invoke-ProbeEnvironmentSetup -DryRun' {
    It 'selects nmspy==186923.0 when PyPI publishes the matching release' {
        $result = Invoke-DryRun -Build '186923' -Lookup {
            param($Version)
            if ($Version -ne '186923.0') { throw "unexpected PyPI candidate '$Version'" }
            $true
        }
        $result.Success | Should -BeTrue
        $result.BuildKnown | Should -BeTrue
        $result.Build | Should -Be '186923'
        $result.NmspyVersion | Should -Be '186923.0'
        $result.PinSource | Should -Be 'pypi-matching-build'
        $result.Warning | Should -BeNullOrEmpty
    }

    It 'warns and uses the tools.toml default when the known build has no release' {
        $result = Invoke-DryRun -Build '186923' -Lookup {
            param($Version)
            if ($Version -ne '186923.0') { throw "unexpected PyPI candidate '$Version'" }
            $false
        }
        $result.BuildKnown | Should -BeTrue
        $result.NmspyVersion | Should -Be $script:DefaultNmspy
        $result.PinSource | Should -Be 'default-no-matching-release'
        $result.Warning | Should -Not -BeNullOrEmpty
        $result.Warning | Should -Match '186923'
        $result.Warning | Should -Match ([regex]::Escape("nmspy==$script:DefaultNmspy"))
        $result.Warning | Should -Match 'may not work'
    }

    It 'uses the tools.toml default without a PyPI lookup when the build is Unknown' {
        $result = Invoke-DryRun -Lookup {
            param($Version)
            throw 'PyPI must not be queried for an Unknown build'
        }
        $result.BuildKnown | Should -BeFalse
        $result.Build | Should -BeNullOrEmpty
        $result.NmspyVersion | Should -Be $script:DefaultNmspy
        $result.PinSource | Should -Be 'default-unknown-build'
        $result.Warning | Should -Match 'Unknown'
        $result.Warning | Should -Match ([regex]::Escape("nmspy==$script:DefaultNmspy"))
        $result.Warning | Should -Match 'may not work'
    }

    It 'uses the pymhf version required by [python_probe] in tools.toml' {
        $pins = Get-ProbePins -Path $script:ToolsTomlPath
        $pins.NmspyDefault | Should -Be $script:DefaultNmspy
        $pins.Pymhf | Should -Be '0.2.5'

        $result = Invoke-DryRun -Build '186923' -Lookup { param($Version) $true }
        $result.PymhfVersion | Should -Be '0.2.5'
    }

    It 'writes no venv, requirements, or pyMHF config during the dry run' {
        $config = Join-Path -Path $TestDrive -ChildPath 'dryrun\pymhf.local.toml'
        $result = Invoke-DryRun -Build '186923' -Lookup { param($Version) $true } -PyMhfConfigPath $config
        $result.DryRun | Should -BeTrue
        Test-Path -LiteralPath $config | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $script:Probes -ChildPath '.venv') | Should -BeFalse
        Test-Path -LiteralPath (Join-Path -Path $script:Probes -ChildPath 'requirements.txt') | Should -BeFalse
    }
}

Describe 'Python interpreter path validation' {
    It 'rejects <Name>' -ForEach @(
        @{
            Name           = 'a WindowsApps interpreter'
            InterpreterPath = 'C:\Users\tester\AppData\Local\Microsoft\WindowsApps\python.exe'
            Problem        = 'WindowsApps'
        }
        @{
            Name           = 'a uv-managed interpreter'
            InterpreterPath = 'C:\Users\tester\AppData\Roaming\uv\python\cpython-3.13.1-windows-x86_64-none\python.exe'
            Problem        = 'uv-managed'
        }
    ) {
        Test-PythonInterpreterPath -Path $InterpreterPath | Should -BeFalse
        Get-PythonInterpreterProblem -Path $InterpreterPath | Should -Match $Problem
    }

    It 'accepts the python.org Python 3.13 interpreter' {
        Test-PythonInterpreterPath -Path $script:PythonOrg313 | Should -BeTrue
        Get-PythonInterpreterProblem -Path $script:PythonOrg313 | Should -BeNullOrEmpty
    }

    It 'resolves an accepted interpreter through the injected path resolver' {
        $resolved = Resolve-Python313 -PythonLauncherPath 'C:\Tools\py.exe' -PythonPathResolver {
            param($Launcher)
            if ($Launcher -ne 'C:\Tools\py.exe') { throw "unexpected launcher '$Launcher'" }
            'C:\Users\tester\AppData\Local\Programs\Python\Python313\python.exe'
        } -WorkingDirectory $script:Repo
        $resolved | Should -Be $script:PythonOrg313
    }

    It 'fails resolution for <Name>' -ForEach @(
        @{
            Name           = 'WindowsApps'
            InterpreterPath = 'C:\Users\tester\AppData\Local\Microsoft\WindowsApps\python.exe'
        }
        @{
            Name           = 'uv-managed'
            InterpreterPath = 'C:\Users\tester\AppData\Roaming\uv\python\cpython-3.13.1-windows-x86_64-none\python.exe'
        }
    ) {
        $resolver = [scriptblock]::Create(
            'param($Launcher) ' + "'" + ($InterpreterPath -replace "'", "''") + "'"
        )
        { Resolve-Python313 -PythonPathResolver $resolver -WorkingDirectory $script:Repo } |
            Should -Throw '*is not acceptable*'
    }
}

Describe 'pyMHF local configuration' {
    It 'writes [pymhf.local_config] with mod_dir set to the repository probes folder' {
        $config = Join-Path -Path $TestDrive -ChildPath 'config-ok\pymhf.local.toml'
        $result = Write-PyMhfLocalConfig -Path $config -ModDir $script:Probes -BasePath $script:Repo `
            -GameDirectory $script:Game -SavesDirectory $script:Saves

        Test-Path -LiteralPath $config -PathType Leaf | Should -BeTrue
        $result.ModDir | Should -Be $script:Probes
        $result.Path | Should -Be $config
        $result.Content | Should -Match '^\[pymhf\.local_config\]'
        $expectedEscaped = $script:Probes.Replace('\', '\\')
        $result.Content | Should -Be "[pymhf.local_config]`nmod_dir = `"$expectedEscaped`"`n"
        [IO.File]::ReadAllText($config) | Should -Be $result.Content
        $result.ModDir | Should -Not -BeLike "$($script:Game)*"
        $result.Path | Should -Not -BeLike "$($script:Game)*"
    }

    It 'refuses a mod_dir inside the game folder' {
        $config = Join-Path -Path $TestDrive -ChildPath 'config-game-mod\pymhf.local.toml'
        $insideGame = Join-Path -Path $script:Game -ChildPath 'Binaries\probes'
        { Write-PyMhfLocalConfig -Path $config -ModDir $insideGame -BasePath $script:Repo `
                -GameDirectory $script:Game -SavesDirectory $script:Saves } |
            Should -Throw '*inside protected folder*'
        Test-Path -LiteralPath $config | Should -BeFalse
    }

    It 'refuses a mod_dir in a folder named No Man''s Sky even without a game_dir' {
        $config = Join-Path -Path $TestDrive -ChildPath 'config-named-game\pymhf.local.toml'
        $namedGame = Join-Path -Path $TestDrive -ChildPath "elsewhere\No Man's Sky\probes"
        { Write-PyMhfLocalConfig -Path $config -ModDir $namedGame -BasePath $script:Repo } |
            Should -Throw '*must not be inside the game folder*'
        Test-Path -LiteralPath $config | Should -BeFalse
    }

    It 'refuses a config file inside the game folder' {
        $gameConfig = Join-Path -Path $script:Game -ChildPath 'pymhf.local.toml'
        { Write-PyMhfLocalConfig -Path $gameConfig -ModDir $script:Probes -BasePath $script:Repo `
                -GameDirectory $script:Game -SavesDirectory $script:Saves } |
            Should -Throw '*refusing pyMHF config*'
        Test-Path -LiteralPath $gameConfig | Should -BeFalse
    }
}
