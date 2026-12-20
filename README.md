# GlassDock

GlassDock es un dock personalizable para Windows 11, escrito en Rust y basado en las APIs nativas de composición de Windows. Incluye apps ancladas y abiertas, vistas previas de ventanas, atajos, pilas de archivos, un lanzador con búsqueda y estética liquid glass.

## Instalar una versión publicada

Descargá y extraé `GlassDock-Windows-x64.zip` de la versión publicada; contiene el ejecutable firmado. Ejecutá `install.ps1` desde PowerShell. La app se instala para el usuario actual y crea un acceso directo en el menú Inicio. La configuración se guarda en `%APPDATA%\GlassDock`.

Para actualizar, cerrá GlassDock desde su menú contextual, extraé el paquete nuevo y ejecutá `install.ps1` otra vez. Para desinstalar, cerrá GlassDock y ejecutá `uninstall.ps1`. La configuración se conserva, salvo que pases explícitamente `-PurgeSettings`.

## Primer inicio y rendimiento

La primera vez aparece una guía breve. Allí o más tarde en **Configuración → Rendimiento** podés elegir *Calidad*, *Equilibrado* o *Eficiente*. Al cambiar un ajuste que afecta al rendimiento, el perfil pasa a *Personalizado*. Los presets de apariencia siguen siendo independientes.

GlassDock no envía telemetría. El informe de diagnóstico opcional se guarda localmente en `%APPDATA%\GlassDock\diagnostics.txt`; incluye contadores generales y memoria del proceso, sin rutas de apps ni títulos de ventanas.

## Compilar y probar

En Windows 11 con Rust 1.98.1 y la cadena de herramientas MSVC:

```powershell
cargo test --locked
cargo build --release --locked
```

`e2e\settings_e2e.ps1` recorre la ventana de ajustes y los perfiles de rendimiento. `e2e\measure-runtime.ps1` registra memoria residente, memoria privada y CPU para un estado elegido, verificando que el proceso no se haya reemplazado durante la medición. Por ejemplo:

```powershell
.\e2e\measure-runtime.ps1 -ProcessId 1234 -State idle -CsvPath .\idle.csv
```

Repetí con los estados `hover`, `preview` y `reload`, usando la misma máquina, resolución y duración para comparar perfiles.

## Firma de versiones

Al publicar un tag `v*`, el flujo de GitHub Actions ejecuta los tests, compila la versión x64 MSVC, la firma con Authenticode, arma el ZIP de instalación y publica una versión de GitHub. Antes, configurá los secretos del repositorio `GLASSDOCK_SIGNING_PFX` (PFX codificado en base64) y `GLASSDOCK_SIGNING_PASSWORD`. El flujo se detiene si faltan o falla la firma.
