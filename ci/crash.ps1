# Crashes the test build on real Windows and checks what it leaves behind.
param([string]$Exe = "target\crash\release\dmm.exe")
$ErrorActionPreference = "Stop"
$root = Join-Path $env:TEMP "dmm-crash"
Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
$game = "$root\Deadlock\game\citadel"
$data = "$root\data"
New-Item -ItemType Directory -Force $game, $data, "$root\mods", shots | Out-Null
"`"GameInfo`"`r`n{`r`n FileSystem`r`n {`r`n  SearchPaths`r`n  {`r`n   Game citadel`r`n   Game core`r`n  }`r`n }`r`n}" | Set-Content "$game\gameinfo.gi"
@{ game = "$root\Deadlock" } | ConvertTo-Json | Set-Content "$data\state.json" -Encoding ascii
python ci\make_mods.py "$root\mods"
$env:DMM_DATA = $data
$env:DMM_APPDATA = "$root\none"
$env:DMM_API = "http://127.0.0.1:1/none"

Add-Type @"
using System; using System.Runtime.InteropServices;
public class C {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Wait-For($test) { foreach ($i in 1..60) { $v = & $test; if ($v) { return $v }; Start-Sleep -Milliseconds 250 }; return $null }
function Screen { $h = [C]::FindWindow("#32770", "DMM"); if ($h -ne [IntPtr]::Zero) { $h } }
function Window { $h = [C]::FindWindow("dmm-main", "DMM"); if ($h -ne [IntPtr]::Zero) { $h } }
function Copies { @(Get-Process dmm -ErrorAction SilentlyContinue).Count }
# TDM_CLICK_BUTTON: 101 reopen, 102 copy, 103 close
function Press($id) { [void][C]::PostMessage((Screen), 1126, [IntPtr]$id, [IntPtr]0) }
function Log { Get-ChildItem "$data\crashes" | Sort-Object Name | Select-Object -Last 1 | Get-Content -Raw }
function Crash($how, $files) {
  $env:DMM_CRASH = $how
  if ($files) { Start-Process $Exe -ArgumentList $files } else { Start-Process $Exe }
  Check (Wait-For { Screen }) "$how`: the crash screen shows"
  Check (Wait-For { -not (Window) -and (Copies) -eq 1 }) "$how`: the crashed copy is gone"
  Check (-not (Test-Path "$data\running")) "$how`: no second message later"
  Log
}
function Close-Screen { Press 103; Check (Wait-For { (Copies) -eq 0 }) "closing it doesn't reopen DMM" }
function Open-And-Close {
  Remove-Item Env:DMM_CRASH -ErrorAction SilentlyContinue
  $p = Start-Process $Exe -PassThru
  Check (Wait-For { Window }) "DMM opens"
  Start-Sleep 3
  Check (Test-Path "$data\running") "it's marked as running"
  [void][C]::PostMessage((Window), 0x10, [IntPtr]0, [IntPtr]0)
  Check (Wait-For { $p.HasExited }) "DMM closes"
  Check (-not (Test-Path "$data\running")) "the mark is gone after a normal exit"
}

$log = Crash "main"; $log
Check ("$log" -match "Error: test crash" -and "$log" -match "<user>" -and "$log" -notmatch "Some One") "the user name is hidden"
Press 102; Start-Sleep 1
Check ((Get-Clipboard -Raw) -match "Error: test crash") "the details are copied"
Press 101
Check (Wait-For { (Log) -and (Get-ChildItem "$data\crashes").Count -ge 2 }) "Reopen starts DMM, which crashes again here"
Start-Sleep 3
Check ((Get-ChildItem "$data\crashes").Count -eq 2 -and (Copies) -eq 1) "and then waits instead of looping"
Close-Screen

Crash "thread"; Close-Screen

$log = Crash "apply" (Get-ChildItem "$root\mods\*.zip" | ForEach-Object { "`"$($_.FullName)`"" }); $log
Check ("$log" -match "Doing: applying changes" -and "$log" -match "File: pak01_dir.vpk") "it says what it was doing"
Close-Screen
Check ((Get-Content "$data\state.json" -Raw | ConvertFrom-Json).dirty) "the change was cut off halfway"
Open-And-Close
$state = Get-Content "$data\state.json" -Raw | ConvertFrom-Json
Check (-not $state.dirty) "the next start repairs the mods folder"
foreach ($d in $state.deployed) {
  Check ((Get-FileHash "$game\addons\$($d.name)").Hash -eq (Get-FileHash "$data\store\$($d.src)").Hash) "$($d.name) is whole"
}
$extra = @(Get-ChildItem "$game\addons" | Where-Object { $_.Name -notin $state.deployed.name })
Check ($extra.Count -eq 0) "nothing is left over"

# A crash that skips the panic hook.
$env:DMM_CRASH = "abort"
$p = Start-Process $Exe -PassThru
Check (Wait-For { $p.HasExited }) "abort: DMM is gone"
Check (Test-Path "$data\running") "abort: the mark stays for the next start"
Open-And-Close

# Windows shutting down: WM_QUERYENDSESSION, WM_ENDSESSION, then the process ends.
$p = Start-Process $Exe -PassThru
Check (Wait-For { Window }) "DMM opens"; Start-Sleep 2
[void][C]::SendMessage((Window), 0x11, [IntPtr]0, [IntPtr]0)
[void][C]::SendMessage((Window), 0x16, [IntPtr]1, [IntPtr]0)
Stop-Process -Id $p.Id -Force
Check (-not (Test-Path "$data\running")) "shutdown: no message at the next start"
"All crash checks passed"
