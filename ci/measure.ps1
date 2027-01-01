# Measures the release build on real Windows against a throwaway game folder.
param([string]$Exe = "target\release\dmm.exe")
$ErrorActionPreference = "Stop"
$root = Join-Path $env:TEMP "dmm-ci"
Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
$game = "$root\Deadlock\game\citadel"
New-Item -ItemType Directory -Force $game, "$root\data", "$root\mods", shots | Out-Null
"`"GameInfo`"`r`n{`r`n FileSystem`r`n {`r`n  SearchPaths`r`n  {`r`n   Game citadel`r`n   Game core`r`n  }`r`n }`r`n}" | Set-Content "$game\gameinfo.gi"
@{ game = "$root\Deadlock" } | ConvertTo-Json | Set-Content "$root\data\state.json" -Encoding ascii
python ci\make_mods.py "$root\mods"
$env:DMM_DATA = "$root\data"
$env:DMM_APPDATA = "$root\none"
$env:DMM_API = "http://127.0.0.1:8765/apiv11"
$mock = Start-Process python -ArgumentList "ci\mock_gamebanana.py" -PassThru -WindowStyle Hidden

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
}
"@
function Shot($h, $name) {
  $r = New-Object W+RECT; [void][W]::GetWindowRect($h, [ref]$r)
  $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
  [void][W]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
  $bmp.Save("shots\$name.png"); $bmp.Dispose()
}
function Click($h, $x, $y) {
  $s = [W]::GetDpiForWindow($h) / 96.0
  $l = [IntPtr]([int]($y * $s) * 65536 + [int]($x * $s))
  [void][W]::PostMessage($h, 0x201, [IntPtr]1, $l); [void][W]::PostMessage($h, 0x202, [IntPtr]0, $l)
  Start-Sleep -Seconds 2
}

# Startup: process creation to first paint, reported by the app itself.
$paints = @()
$steps = @()
foreach ($i in 1..8) {
  $env:DMM_TIMING = "$root\timing.txt"
  Start-Process $Exe -Wait
  $steps += (Get-Content "$root\timing.txt" | Select-String "steps=").ToString()
  $paints += [double]((Get-Content "$root\timing.txt" | Select-String "first_paint_ms").ToString().Split("=")[1])
}
Remove-Item Env:DMM_TIMING

function Memory($p, $label) {
  $p.Refresh()
  "{0}: working set {1:N1} MB, private {2:N1} MB" -f $label, ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB)
}
$p = Start-Process $Exe -ArgumentList (Get-ChildItem "$root\mods\*.zip" | ForEach-Object { "`"$($_.FullName)`"" }) -PassThru
Start-Sleep -Seconds 6
$h = $p.MainWindowHandle
$report = @()
$report += "exe size: {0:N2} MB" -f ((Get-Item $Exe).Length / 1MB)
$report += "first paint ms (first run, then warm): " + ($paints -join ", ")
$report += "median first paint ms: " + ($paints | Sort-Object)[4]
$report += $steps
$report += Memory $p "library"
Shot $h "1-mods"
Click $h 94 19;  Shot $h "2-heroes"
Click $h 160 19; Start-Sleep 3; $report += Memory $p "browse with thumbnails"; Shot $h "3-browse"
Click $h 300 100; $report += Memory $p "mod detail"; Shot $h "4-detail"
Click $h 241 19; Shot $h "5-performance"
$p.CloseMainWindow() | Out-Null
Stop-Process -Id $mock.Id
$report += "game folder: " + ((Get-ChildItem "$game\addons" | ForEach-Object Name) -join " ")
$report += "gameinfo has mods line: " + [bool](Select-String -Path "$game\gameinfo.gi" -Pattern "citadel/addons")
$report | Tee-Object shots\report.txt
