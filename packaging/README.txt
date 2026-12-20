GlassDock para Windows 11

INSTALAR
1. Extraé el ZIP en una carpeta local.
2. Ejecutá install.ps1 desde PowerShell. Si Windows bloquea scripts descargados,
   desbloqueá primero el archivo desde Propiedades > Desbloquear.
3. Abrí GlassDock desde el menú Inicio. La guía de primeros pasos aparece una vez.

ACTUALIZAR
1. Cerrá GlassDock desde su menú contextual.
2. Extraé la versión nueva en una carpeta local.
3. Ejecutá install.ps1 otra vez. Se reemplaza el ejecutable y se conservan los
   ajustes de %APPDATA%\GlassDock.

DESINSTALAR
1. Cerrá GlassDock desde su menú contextual.
2. Ejecutá uninstall.ps1 desde PowerShell.
3. Los ajustes se conservan. Para borrarlos junto con la app, usá -PurgeSettings.

INICIO AUTOMÁTICO
Se configura desde GlassDock > Configuración > Sistema > Iniciar con Windows.

RENDIMIENTO
Configuración > Rendimiento permite elegir Calidad, Equilibrado o Eficiente.
Los informes son locales y no se envían automáticamente.
