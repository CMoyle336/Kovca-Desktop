<#
.SYNOPSIS
  Runs CRM Desktop with an automation script and captures the window each
  time the script prints `MARK <name>`.

.DESCRIPTION
  Input is synthesized inside the app (see apps/desktop/src/automation.rs);
  captures use PrintWindow, so they work while the session is locked or the
  window is covered. Results are synthetic-input verification.

.EXAMPLE
  ./scripts/run-automation.ps1 -Script scripts/automation/signature.txt -OutDir target/shots
#>
param(
    [Parameter(Mandatory)] [string]$Script,
    [string]$OutDir = 'target/shots',
    [string]$DataDir = 'target/demo-run',
    [string]$Org = 'alpha',
    [string]$Binary = 'target/debug/crm-desktop.exe',
    [switch]$Reset,
    [int]$Width = 1440,
    [int]$Height = 900,
    [int]$TimeoutSeconds = 180
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
New-Item -ItemType Directory -Force $OutDir | Out-Null
if ($Reset) { Remove-Item -Recurse -Force $DataDir -ErrorAction SilentlyContinue }

$stdout = Join-Path $OutDir 'stdout.txt'
$stderr = Join-Path $OutDir 'stderr.txt'
$appArgs = @('--data-dir', (Resolve-Path -LiteralPath (New-Item -ItemType Directory -Force $DataDir)).Path,
          '--demo-org', $Org, '--automation', (Resolve-Path $Script).Path)
$process = Start-Process -FilePath $Binary -ArgumentList $appArgs -PassThru `
    -RedirectStandardOutput $stdout -RedirectStandardError $stderr

$seen = 0
$moved = $false
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
while (-not $process.HasExited -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 150
    if (-not $moved) {
        try {
            & "$PSScriptRoot/window-tools.ps1" -Action move -X 100 -Y 80 -Width $Width -Height $Height | Out-Null
            $moved = $true
        } catch { }
    }
    $lines = @(Get-Content $stdout -ErrorAction SilentlyContinue | Where-Object { $_ -like 'MARK *' })
    while ($seen -lt $lines.Count) {
        $name = $lines[$seen].Substring(5).Trim()
        $seen++
        $parts = $name -split '@'
        $index = if ($parts.Count -gt 1) { [int]$parts[1] } else { 0 }
        & "$PSScriptRoot/window-tools.ps1" -Action capture -Index $index -Out (Join-Path $OutDir "$($parts[0]).png")
    }
}
if (-not $process.HasExited) {
    Stop-Process -Id $process.Id
    Write-Host "stopped crm-desktop after the script finished"
}
Get-Content $stderr | Where-Object { $_ -match 'ERROR|panicked' } | Select-Object -First 20
