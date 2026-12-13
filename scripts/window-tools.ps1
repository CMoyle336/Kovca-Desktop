<#
.SYNOPSIS
  Developer helper for verifying the running desktop app on Windows: find the
  CRM Desktop window, move it to a known place, and capture it to a PNG.

.EXAMPLE
  ./scripts/window-tools.ps1 -Action list
  ./scripts/window-tools.ps1 -Action move -X 200 -Y 150 -Width 1440 -Height 900
  ./scripts/window-tools.ps1 -Action capture -Out docs/screenshots/today.png
#>
param(
    [ValidateSet('list', 'move', 'capture', 'focus')]
    [string]$Action = 'list',
    [string]$ProcessName = 'crm-desktop',
    [int]$Index = 0,
    [int]$X = 160,
    [int]$Y = 120,
    [int]$Width = 1440,
    [int]$Height = 900,
    [string]$Out = 'screenshot.png'
)

$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class CrmWin {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    public static List<IntPtr> WindowsFor(uint[] pids) {
        var result = new List<IntPtr>();
        var set = new HashSet<uint>(pids);
        EnumWindows((h, l) => {
            uint pid;
            GetWindowThreadProcessId(h, out pid);
            if (set.Contains(pid) && IsWindowVisible(h)) {
                RECT r;
                GetWindowRect(h, out r);
                if (r.Right - r.Left > 50 && r.Bottom - r.Top > 50) result.Add(h);
            }
            return true;
        }, IntPtr.Zero);
        return result;
    }

    public static string Title(IntPtr h) {
        var sb = new StringBuilder(512);
        GetWindowText(h, sb, 512);
        return sb.ToString();
    }
}
"@

$pids = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
if ($pids.Count -eq 0) { throw "No running process named $ProcessName" }
$windows = [CrmWin]::WindowsFor($pids)
if ($windows.Count -eq 0) { throw "No visible windows for $ProcessName" }

switch ($Action) {
    'list' {
        $i = 0
        foreach ($h in $windows) {
            $r = New-Object CrmWin+RECT
            [void][CrmWin]::GetWindowRect($h, [ref]$r)
            "{0}: '{1}' at ({2},{3}) {4}x{5} dpi={6}" -f $i, [CrmWin]::Title($h), $r.Left, $r.Top, ($r.Right - $r.Left), ($r.Bottom - $r.Top), [CrmWin]::GetDpiForWindow($h)
            $i++
        }
    }
    'move' {
        $h = $windows[$Index]
        [void][CrmWin]::ShowWindow($h, 9)
        [void][CrmWin]::SetWindowPos($h, [IntPtr]::Zero, $X, $Y, $Width, $Height, 0x0040)
        [void][CrmWin]::SetForegroundWindow($h)
        "moved '{0}'" -f [CrmWin]::Title($h)
    }
    'focus' {
        $h = $windows[$Index]
        [void][CrmWin]::ShowWindow($h, 9)
        [void][CrmWin]::SetForegroundWindow($h)
        "focused '{0}'" -f [CrmWin]::Title($h)
    }
    'capture' {
        $h = $windows[$Index]
        $r = New-Object CrmWin+RECT
        [void][CrmWin]::GetWindowRect($h, [ref]$r)
        $w = $r.Right - $r.Left
        $hgt = $r.Bottom - $r.Top
        $bmp = New-Object System.Drawing.Bitmap $w, $hgt
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $g.GetHdc()
        # PW_RENDERFULLCONTENT captures DirectX/DirectComposition content.
        [void][CrmWin]::PrintWindow($h, $hdc, 2)
        $g.ReleaseHdc($hdc)
        $g.Dispose()
        $dir = Split-Path -Parent $Out
        if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Force $dir | Out-Null }
        $bmp.Save((Resolve-Path -LiteralPath (Split-Path -Parent (Join-Path (Get-Location) $Out))).Path + '\' + (Split-Path -Leaf $Out), [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
        "captured '{0}' {1}x{2} -> {3}" -f [CrmWin]::Title($h), $w, $hgt, $Out
    }
}
