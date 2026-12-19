# Scoop bucket: povly/scoop-bucket

> Канал Windows (portable zip). Свой bucket — без модерации, checkver/autoupdate
> из коробки Scoop.

## Первый запуск (вручную, один раз)

1. Создать публичный пустой репо `povly/scoop-bucket` (ветка main).
2. Положить `bucket/povly-stream.json` из этого каталога, подставив
   version/sha256 (`release_meta.sh` как в соседних каналах).
3. Токен с правом push → секрет `BUCKET_TOKEN`.

## Пользовательская установка

```powershell
scoop bucket add povly https://github.com/povly/scoop-bucket
scoop install povly-stream
```

## Обновление версий

CI коммитит version/url/hash через `publish.sh` (`jq`-трансформация,
валидация `jq -e`). `checkver: github` читает теги релизов,
`autoupdate` в манифесте позволяет Scoop саму подтягивать новые версии
при локальном обновлении bucket; hash берётся из checksums.txt релиза.
