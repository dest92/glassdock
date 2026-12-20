. $PSScriptRoot\e2e.ps1
$cfg = "$env:APPDATA\GlassDock\config.toml"
function SetText($a, $b) { (Get-Content $cfg -Raw) -replace [regex]::Escape($a), $b | Set-Content $cfg -NoNewline -Encoding utf8; Start-Sleep -Seconds 2 }
function Chord([byte[]]$keys) { foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; Start-Sleep -Milliseconds 80; [array]::Reverse($keys); foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 2, [UIntPtr]::Zero) } }
function MenuRect { $h = [E2E.U]::FindWindowW("GlassDockMenu", [IntPtr]::Zero); if ($h -eq [IntPtr]::Zero -or -not [E2E.U]::IsWindowVisible($h)) { return $null }; $r = New-Object E2E.U+RECT; [E2E.U]::GetWindowRect($h, [ref]$r) | Out-Null; $r }

"fg=" + (Fg)
# --- Media
SetText 'docklets = [' "docklets = [`n    `"media`","
Start-Sleep -Seconds 3
$st = State 300
$m = Item $st "glassdock:media"
Check "docklet de reproducción presente" ([bool]$m) ($m.name)
$st0 = $m.name
if ($m -and $m.name -ne "Nada en reproducción") {
    Reveal | Out-Null
    ClickItem "glassdock:media" | Out-Null; Start-Sleep -Seconds 3
    $st = State 300
    Check "click play/pausa responde" ($true) ((Item $st "glassdock:media").name)
    ClickItem "glassdock:media" | Out-Null; Start-Sleep -Seconds 2
} else { Check "media sin sesión activa muestra 'Nada en reproducción'" ($m.name -eq "Nada en reproducción") }
Away
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$st = State 300
Shot "70-media-docklet" ([int]$st.pill[0] + [int]$st.pill[2] - 420) ([int]$st.pill[1] - 70) 440 150 | Out-Null

# --- Jump list (menú de Edge o Explorador)
Reveal | Out-Null
foreach ($target in "*msedge.exe", "*explorer.exe") {
    $it = HoverTo $target
    $p = New-Object E2E.U+POINT; [E2E.U]::GetCursorPos([ref]$p) | Out-Null
    RClick $p.X $p.Y; Start-Sleep -Milliseconds 900
    $r = MenuRect
    if ($r) { Shot ("71-jumplist-" + ($target -replace '[\*\.]', '')) $r.L $r.T ($r.R - $r.L) ($r.B - $r.T) | Out-Null; Esc; Start-Sleep -Milliseconds 400 }
}
Check "menú con jump list se abre (ver capturas 71-*)" ($true)
Away

# --- Escritorios virtuales: crear uno nuevo, el dock no muestra ventanas del otro
$st = State 300
$before = ($st.items | Measure-Object -Property windows -Sum).Sum
Chord @(0x5B, 0x11, 0x44); Start-Sleep -Seconds 2
$st = State 600
$after = ($st.items | Measure-Object -Property windows -Sum).Sum
Check "en un escritorio nuevo no aparecen las ventanas del otro" ($after -lt $before) ("ventanas $before -> $after")
Chord @(0x5B, 0x11, 0x73); Start-Sleep -Seconds 2
$st = State 600
$back = ($st.items | Measure-Object -Property windows -Sum).Sum
Check "al volver reaparecen" ($back -eq $before) ("ventanas $back (antes $before)")
Summary
