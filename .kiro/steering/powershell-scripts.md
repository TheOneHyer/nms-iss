---
inclusion: fileMatch
fileMatchPattern: ["tools/**/*.ps1", "tools/**/*.psm1"]
---

# PowerShell scripts under tools/

## Header

Start every script with:

```powershell
#Requires -Version 7
[CmdletBinding()]
param(
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
```

- Resolve every path from `$PSScriptRoot` or `$RepoRoot`. Never rely on the current directory.
- Adjust the `'..'` depth to the script's location.

## Callers

Every script must work the same way from both callers:

- the agent's PowerShell 7 session, as a child process (`C:\PROGRA~1\PowerShell\7\pwsh.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File tools\<script>.ps1 ...`, see `shell-environment.md`), and
- a human in WSL through the `./dev` shim, which calls `tools/dev.ps1` with Windows paths.

Never rely on the caller's current directory, PATH order, loaded modules, or session state (`$ErrorActionPreference`, strict mode, variables). Set what the script needs in its own header.

## Non-interactive

- No `Read-Host`, no prompts, no `Pause`.
- Pass `-Confirm:$false` to cmdlets that would otherwise ask.
- End with an explicit `exit <code>`. Document the codes in the script's comment-based help, for example:

```powershell
<#
.NOTES
Exit codes: 0 = success, 1 = failure, 2 = user step required.
#>
```

## External processes

- Launch a child pwsh by its full 64-bit path (`C:\Program Files\PowerShell\7\pwsh.exe`, or `(Get-Process -Id $PID).Path` from inside a 64-bit pwsh), never `pwsh` by name. A 32-bit build at `C:\Program Files (x86)\PowerShell\7` may come first on PATH.
- Pass arguments as an array and check `$LASTEXITCODE`:

    ```powershell
    $argList = @('build', '--release')
    & $exe @argList
    if ($LASTEXITCODE -ne 0) { throw "$exe failed with exit code $LASTEXITCODE" }
    ```

- Time-bound anything that might hang, and fall back to a `USER STEP:` line:

    ```powershell
    $p = Start-Process -FilePath $exe -ArgumentList $argList -PassThru -NoNewWindow
    if (-not $p.WaitForExit(60000)) {
        $p | Stop-Process -Force
        Write-Output "USER STEP: run '$exe $($argList -join ' ')' manually and re-run this script."
        exit 2
    }
    if ($p.ExitCode -ne 0) { exit $p.ExitCode }
    ```

    `Start-Job` with `Wait-Job -Timeout` is also acceptable.

    `Start-Process -ArgumentList` joins the array with spaces and does not quote elements. Quote any element that can contain spaces or apostrophes yourself, or call the program with `& $exe @argList` and bound it with `Start-Job` instead.

## Output

- Write results to stdout as plain text with `Write-Output`. Do not put results only in `Write-Host`.
- Do not use `Format-Table` or `Format-List` for output another tool reads. Emit one value per line or JSON (`ConvertTo-Json`).
- Use UTF-8 for files you write: `Set-Content -Encoding utf8` / `Out-File -Encoding utf8`.

## State changes

- Anything that changes state (installs, file writes outside build output, registry, environment) needs a `-DryRun` or detect-only switch that reports what would change and changes nothing.

## Libraries

- Put reusable functions in `tools/lib/*.psm1` so Pester tests can `Import-Module` them. Keep entry scripts thin.

## Long-running scripts

The agent runs long scripts as background jobs and polls a log (see `shell-environment.md`, "Long commands"). Scripts that can run longer than a few seconds must:

- print progress lines as they go (and log them to a file when a path is passed as a parameter or a default under `$env:TEMP` applies), and
- print a final marker line `DONE rc=<n>` as the last output before `exit <n>`.

## Validate

Check syntax without running the script, from the agent's PowerShell session:

```powershell
Set-Location -LiteralPath 'C:\Repos\NMS Mods\ISS - Inventory Search and Sort'; C:\PROGRA~1\PowerShell\7\pwsh.exe -NoLogo -NoProfile -NonInteractive -Command '$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path "tools/<script>.ps1").Path,[ref]$null,[ref]$e); if ($e) { $e | ForEach-Object { $_.ToString() }; exit 1 }; "parse ok"'; Write-Output "rc=$LASTEXITCODE"
```

Run scripts only through `tools\dev.ps1` or a child pwsh at the full 64-bit path, never bare `pwsh`/`pwsh.exe`.
