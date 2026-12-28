# Measures the actual release binary and its private WebView2 process tree, never a user's running copy.
# From the repository root: pwsh -File apps/rustcloud-tauri/scripts/measure-release.ps1
[CmdletBinding()]
param([ValidateRange(5,60)][int]$SampleSeconds = 12)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..\..')).Path
$target = (Resolve-Path -LiteralPath (Join-Path $root 'target')).Path
$exe = (Resolve-Path -LiteralPath (Join-Path $target 'release\rustcloud-tauri.exe')).Path
$dir = Join-Path $target ('rustcloud-measure-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$launch = Join-Path $dir 'rustcloud-tauri.exe'
$proc = $null
if (-not ('RustCloudMeasureWindow' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class RustCloudMeasureWindow {
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
}
"@
}
function TreeSnapshot([int]$RootId) {
    $todo = [Collections.Generic.Queue[int]]::new()
    $todo.Enqueue($RootId)
    $rows = @{}
    while ($todo.Count) {
        $n = $todo.Dequeue()
        if ($rows.ContainsKey($n)) { continue }
        $ps = Get-Process -Id $n -ErrorAction SilentlyContinue
        if (!$ps) { continue }
        $rows[$n] = @{ cpu = $ps.TotalProcessorTime.TotalSeconds; ws = $ps.WorkingSet64; name = $ps.ProcessName }
        foreach ($child in (Get-CimInstance Win32_Process -Filter "ParentProcessId=$n" -Property ProcessId)) {
            $todo.Enqueue([int]$child.ProcessId)
        }
    }
    return $rows
}
function MeasureTree([int]$RootId, [int]$Cores) {
    $a = TreeSnapshot $RootId
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $SampleSeconds
    $b = TreeSnapshot $RootId
    $clock.Stop()
    if (!$b.ContainsKey($RootId)) { throw 'The measured app exited before the sample finished.' }
    $cpu = 0.0; $ws = [long]0; $web = 0
    foreach ($k in $b.Keys) {
        $ws += $b[$k].ws
        $prev = if ($a.ContainsKey($k)) { $a[$k].cpu } else { 0 }
        $cpu += [Math]::Max(0, $b[$k].cpu - $prev)
        if ($b[$k].name -eq 'msedgewebview2') { $web++ }
    }
    [pscustomobject]@{ working_set_mib=[Math]::Round($ws/1MB,2); root_working_set_mib=[Math]::Round($b[$RootId].ws/1MB,2);
        processes=$b.Count; webview_processes=$web; idle_cpu_percent=[Math]::Round(100*$cpu/$clock.Elapsed.TotalSeconds/$Cores,3);
        elapsed_s=[Math]::Round($clock.Elapsed.TotalSeconds,2) }
}
try {
    Copy-Item -LiteralPath $exe -Destination $launch
    New-Item -ItemType File -Path (Join-Path $dir 'portable.txt') | Out-Null
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $launch; $start.WorkingDirectory = $dir; $start.UseShellExecute = $false
    $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $dir 'webview-profile'
    $proc = [Diagnostics.Process]::Start($start)
    $wait = [Diagnostics.Stopwatch]::StartNew()
    do { Start-Sleep -Milliseconds 300; $proc.Refresh() } until ($proc.HasExited -or $proc.MainWindowHandle -ne 0 -or $wait.Elapsed.TotalSeconds -ge 45)
    if ($proc.HasExited -or $proc.MainWindowHandle -eq 0) { throw 'No release window appeared.' }
    Start-Sleep -Seconds 8
    $cores = [Environment]::ProcessorCount
    $open = MeasureTree $proc.Id $cores
    Write-Verbose ("Open window: title={0} hwnd={1}; metrics={2}" -f $proc.MainWindowTitle,$proc.MainWindowHandle,($open|ConvertTo-Json -Compress))
    if ($open.webview_processes -lt 1) { throw 'Could not verify the live WebView2 process tree.' }
    $proc.Refresh()
    # A tray owner/helper can become Process.MainWindowHandle after the actual GUI goes away.
    # Check the exact original window and validate that its WebView processes are gone.
    $originalWindow = $proc.MainWindowHandle
    if (!$proc.CloseMainWindow()) { throw 'The main window did not accept WM_CLOSE.' }
    $wait.Restart()
    do { Start-Sleep -Seconds 1; $proc.Refresh(); $tree = TreeSnapshot $proc.Id
         $web = @($tree.Values | Where-Object { $_.name -eq 'msedgewebview2' }).Count
    } until ($proc.HasExited -or (-not [RustCloudMeasureWindow]::IsWindowVisible($originalWindow) -and $web -eq 0) -or $wait.Elapsed.TotalSeconds -ge 45)
    if ($proc.HasExited -or [RustCloudMeasureWindow]::IsWindowVisible($originalWindow) -or $web -gt 0) {
        $roles = foreach ($k in $tree.Keys) {
            $role = $tree[$k].name
            if ($role -eq 'msedgewebview2') {
                $line = (Get-CimInstance Win32_Process -Filter "ProcessId=$k" -Property CommandLine).CommandLine
                $role += if ($line -match '--type=([a-z-]+)') { ':'+$Matches[1] } else { ':browser' }
            }
            $role
        }
        throw ("Could not verify eco-tray unload: exited={0}, window={1} '{2}', roles={3}" -f $proc.HasExited,$proc.MainWindowHandle,$proc.MainWindowTitle,($roles -join ','))
    }
    $tray = MeasureTree $proc.Id $cores
    $logs = @(Get-ChildItem -LiteralPath $dir -Filter 'rustcloud-crash.log' -File -Recurse -ErrorAction SilentlyContinue)
    [pscustomobject]@{ exe_bytes=(Get-Item -LiteralPath $exe).Length; logical_processors=$cores;
        fresh_portable_profile=$true; original_window_visible_in_tray=[RustCloudMeasureWindow]::IsWindowVisible($originalWindow); open=$open; eco_tray=$tray; crash_logs=$logs.Count } | ConvertTo-Json -Depth 4
} finally {
    if ($proc) { $proc.Refresh(); if (!$proc.HasExited) { $proc.Kill(); $null=$proc.WaitForExit(5000) }; $proc.Dispose() }
    $created = (Resolve-Path -LiteralPath $dir).Path
    if ((Split-Path -Parent $created) -eq $target -and (Split-Path -Leaf $created) -match '^rustcloud-measure-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $created -Recurse -Force -ErrorAction SilentlyContinue
    }
}
