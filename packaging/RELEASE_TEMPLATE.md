Дистрибутивы povly-stream ${{ github.ref_name }}.

## Как выбрать сборку

Каждый релиз собран **четыре раза** — под разные поколения процессоров (как пакеты CachyOS). Суффикс в имени файла — уровень инструкций:

| Файл | Процессор | Примеры |
|------|-----------|---------|
| без суффикса | базовый x86-64 — работает везде | любой 64-битный Intel/AMD |
| `-v2` | SSE4.2 | Intel ~2009+, AMD Bulldozer+ |
| `-v3` | AVX2 | Intel Haswell 2013+, AMD Ryzen |
| `-v4` | AVX-512 | Intel Ice Lake+/Xeon, AMD Zen 4/5 |

Не знаете, что выбрать — берите **без суффикса**: работает везде, разница в скорости не критична. CachyOS и новые машины — смело `-v3` или `-v4`.

### Linux

- `povly-stream-linux-amd64.tar.gz` (+ `-v2/-v3/-v4`) — portable: распаковать, рядом с бинарником лежит `themes/`
- `povly-stream-linux-amd64.deb` / `.rpm` — установка с иконкой в меню приложений (`sudo dpkg -i …` / `sudo dnf install ./…rpm`) — всегда базовые, работают на любом CPU
- `povly-stream-linux-amd64.AppImage` — одиночный файл: `chmod +x` и запуск
- `povly-stream-linux-amd64.flatpak` — `flatpak install ./…flatpak`
- `install.sh` — сам определит уровень вашего CPU и поставит самую быструю подходящую сборку
- `povly-stream-linux-amd64-pgo.tar.gz` — сборка с PGO-оптимизацией (+5–15% на рендере чата и разборе сообщений)

### Windows

- `povly-stream-windows-amd64-setup.exe` — установщик per-user: ярлык в «Пуск», деинсталлятор. Варианты `-v2/-v3/-v4-setup.exe` — то же, но под соответствующий процессор
- `povly-stream-windows-amd64.zip` (+ варианты) — portable без установки

### macOS

- `povly-stream-macos-arm64-app.zip` — Apple Silicon (M1 и новее): распаковать, перетащить **PovlyStream.app** в «Программы». Первый запуск: правый клик → «Открыть» (или `xattr -d com.apple.quarantine povly-stream`)
- `povly-stream-macos-arm64.tar.gz` — portable для терминала

### Целостность и обновления

- `checksums.txt` — sha256 всех файлов (проверка перед запуском)
- Приложение само проверяет новые версии и обновляется кнопкой в шапке

Отправка сообщений — в планах (нужна OAuth-авторизация платформ). Чтение чатов всех платформ работает.

Целостность проверяется `checksums.txt`. Отправка сообщений — в планах (нужна OAuth-авторизация платформ), чтение чатов всех платформ работает.
