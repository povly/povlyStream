# winget: PovlyStream.PovlyStream

> Три манифеста (version / installer / defaultLocale) генерируются скриптом
> `generate_manifests.py` из `checksums.txt` релиза. Установщик —
> `povly-stream-windows-amd64-setup.exe` (Inno Setup, per-user, тихая установка
> поддерживается winget из коробки).

## Генерация на версию

```bash
V=$(../../common/release_meta.sh --get version)
S=$(../../common/release_meta.sh --get sha256 --artifact povly-stream-windows-amd64-setup.exe)
# из локально скачанного checksums.txt:
python3 generate_manifests.py --version "$V" --checksums checksums.txt --out out
# валидация:
python3 generate_manifests.py --validate out
```

## Первый PR (вручную, один раз)

1. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) под аккаунтом проекта.
2. Ветка по гайду [FirstContribution](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md):
   положить 3 файла в `manifests/p/PovlyStream/PovlyStream/<version>/` (layout `--layout pkgs`).
3. Локальная проверка на Windows: `winget install --manifest … -e` и `winget validate`.
4. PR → бот CLA → автоматическая валидация манифестов → ревью мейнтейнеров.

После принятия первого PR обновления версий делает action
[vedantmgoyal9/winget-releaser](https://github.com/vedantmgoyal9/winget-releaser)
(job — `packaging/winget/releaser-job.yml`, секрет `WINGET_TOKEN` — classic PAT
со скоупами `public_repo` + `workflow`, fork winget-pkgs в том же аккаунте).

## Примечания

- ManifestVersion 1.6.0: если валидатор winget-pkgs попросит новее — поднять в шаблонах `templates/*.tpl`.
- Идентификатор `PovlyStream.PovlyStream`, Publisher `Povly`; подтверждение прав издателя на первый PR не требуется.
