# Token Manager

Aplicación de escritorio Tauri para consultar consumo de modelos de OpenCode y GitHub Copilot.

## Desarrollo

Desde esta carpeta:

```powershell
npm install
npm run tauri dev
```

Para compilar el instalador de Windows:

```powershell
npm run tauri build
```

## Uso de GitHub Copilot

1. Crea un token de GitHub con permiso de solo lectura para facturación y conéctalo desde la app.
2. El token se guarda en el Administrador de credenciales de Windows; no se guarda en `config.json`.
3. En **Límites configurados**, introduce el total de créditos mensuales incluidos que muestra tu plan de GitHub.
4. El panel consulta el uso reportado por la API de facturación de GitHub y desglosa los créditos por modelo para el período seleccionado.

GitHub reinicia los créditos incluidos mensualmente. Los límites diarios de OpenCode se mantienen separados; no se calcula un saldo diario o semanal de Copilot. La API puede tardar en reflejar el uso y puede no publicar el consumo de créditos incluidos de Copilot Student. Si no hay datos de uso reportados, la app no estima el saldo restante.

## OpenCode

El consumo se lee desde la base de datos local de OpenCode. El límite del pool gratuito es configurable y estimado, ya que OpenCode no publica una cuota fija compartida.
