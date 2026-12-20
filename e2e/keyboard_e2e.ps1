. $PSScriptRoot\e2e.ps1
function Chord([byte[]]$keys) { foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }; Start-Sleep -Milliseconds 100; [array]::Reverse($keys); foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 } }
function DockTitle { $h = [E2E.U]::FindWindowW("GlassDock", [IntPtr]::Zero); $s = New-Object Text.StringBuilder 256; [E2E.U]::GetWindowText($h, $s, 256) | Out-Null; $s.ToString() }
function MenuUp { $h = [E2E.U]::FindWindowW("GlassDockMenu", [IntPtr]::Zero); $h -ne [IntPtr]::Zero -and [E2E.U]::IsWindowVisible($h) }

Away
$fg0 = Fg
Chord @(0x11, 0x12, 0x44); Start-Sleep -Milliseconds 900
Check "Ctrl+Alt+D enfoca el dock" ((Fg) -eq "GlassDock") ("fg=" + (Fg))
$st = State 300
Check "el dock se muestra en modo teclado" (-not $st.hidden)
$t1 = DockTitle
Check "anuncia el ícono enfocado" ($t1 -like "GlassDock: *") $t1
Key 0x27; Start-Sleep -Milliseconds 400; $t2 = DockTitle
Check "flecha derecha mueve el foco" ($t2 -ne $t1 -and $t2 -like "GlassDock: *") "$t1 -> $t2"
Key 0x25; Start-Sleep -Milliseconds 400
Check "flecha izquierda vuelve" ((DockTitle) -eq $t1) (DockTitle)
Shot "98-keyboard-focus" 800 1150 1100 290 | Out-Null
Key 0x5D; Start-Sleep -Milliseconds 900
Check "tecla de menú abre el menú de vidrio" (MenuUp)
Esc; Start-Sleep -Milliseconds 500
# Esc sale del modo teclado y devuelve el foco
Chord @(0x11, 0x12, 0x44); Start-Sleep -Milliseconds 700
Key 0x1B; Start-Sleep -Milliseconds 800
Check "Esc sale del modo teclado" ((DockTitle) -eq "GlassDock" -and (Fg) -ne "GlassDock") ("fg=" + (Fg) + " title=" + (DockTitle))
# Enter abre (Explorador ya abierto: lo activa)
Chord @(0x11, 0x12, 0x44); Start-Sleep -Milliseconds 700
Key 0x0D; Start-Sleep -Milliseconds 1200
Check "Enter activa la app enfocada (Explorador)" ((Fg) -eq "CabinetWClass") ("fg=" + (Fg))
Summary
