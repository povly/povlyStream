# Nix flake: povly-stream из релизного репо

> Flake живёт в **самом релизном репо** (каталог `nix/`), поэтому дополнительный
> репозиторий не нужен: `nix profile install github:<OWNER>/povly-stream-releases`.

## Первый запуск (вручную, один раз)

1. В публичном релизном репо `povly-stream-releases` создать каталог `nix/`
   и положить туда `flake.nix` из этого каталога (плейсхолдеры
   `REPLACE_VERSION`/`REPLACE_SHA256_SRI` можно оставить — их закроет CI).
2. Всё. Дальше CI (`package-managers.yml`) сам обновляет version/hash
   через `update_flake.sh` при каждом релизе.

## Пользовательская установка

```bash
# запуск без установки
nix run github:povly/povly-stream-releases
# установка в профиль
nix profile install github:povly/povly-stream-releases
```

Бинарный пакет: `autoPatchelfHook` переписывает пути к glibc/OpenSSL.
`openssl` в `buildInputs` обязателен — нативный WS Kick идёт через
OpenSSL (tokio-tungstenite native-tls).

## Хеш в flake

`update_flake.sh` берёт sha256 baseline tar.gz из `checksums.txt` и
конвертирует hex → SRI (`sha256-<base64>`) через python3. Ручная проверка
после первого прогона CI: `nix flake check` или `nix build` в репо.

## Проверки

- [ ] `nix flake check` — локально nix недоступен, проверить в CI/docker (Task 17).
- [ ] SRI-хеш совпадает с sha256 из `checksums.txt` релиза.