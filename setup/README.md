# ym-rs-setup

Маленький установщик без зависимостей: скачивает последнюю версию `ym-rs.exe` с GitHub Releases, сверяет SHA-256, ставит приложение в `%LOCALAPPDATA%\Programs\ym-rs`, создаёт ярлыки и запись в «Установленных приложениях».

```powershell
cargo build --release
# готовый файл: target\release\ym-rs-setup.exe
.\target\release\ym-rs-setup.exe --help
```

Удаление установленной копии: `%LOCALAPPDATA%\Programs\ym-rs\ym-rs-setup.exe --uninstall`.

Установщик и приложение содержат версию, описание, иконку и манифест в PE-ресурсах (их встраивает `build.rs` без линкера MSVC). Ярлыки создаются нативно через COM (`IShellLinkW`), процессы `ym-rs.exe` закрываются через Toolhelp API, а отложенное удаление каталога выполняет временная копия установщика в режиме `--cleanup-dir` — без PowerShell, `cmd.exe`, `taskkill` и `WScript.Shell`.
