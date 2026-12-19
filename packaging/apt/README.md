# APT-репозиторий: povly-stream на GitHub Pages

> Хост — ветка gh-pages релизного репо: `https://povly.github.io/povly-stream-releases/apt/`.
> Схема: reprepro + GPG-подпись InRelease. PPA недоступен (исходники закрыты).

## Первый запуск (вручную, один раз)

1. GPG-ключ только для подписи репозитория:

   ```bash
   gpg --batch --gen-key <<'EOF'
   %no-protection
   Key-Type: RSA
   Key-Length: 4096
   Name-Real: povly-stream apt repo
   Name-Email: povly19995@gmail.com
   Expire-Date: 0
   %commit
   EOF
   ```

   `%no-protection` — ключ без passphrase: защита уровнем CI-секрета
   (обычная практика для подписи apt-репозиториев).

2. Секреты CI:
   - `GPG_PRIVATE_KEY` = `gpg --export-secret-keys --armor <KEYID> | base64 -w0`
   - публикуем `gpg --export --armor <KEYID>` на gh-pages (`KEY.gpg`) —
     делает `publish.sh` при первом прогоне.

## Пользовательская установка

```bash
curl -fsSL https://povly.github.io/povly-stream-releases/apt/KEY.gpg \
  | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
echo "deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://povly.github.io/povly-stream-releases/apt stable main" \
  | sudo tee /etc/apt/sources.list.d/povly-stream.list
sudo apt update && sudo apt install povly-stream
```

## Как это работает

`publish.sh` (вызывается CI из `package-managers.yml`): скачивает
`povly-stream-linux-amd64.deb` релиза → проверяет sha256 по
`checksums.txt` → `reprepro includedeb stable` с подписью → выгружает
`apt/` в gh-pages (`publish_pages.sh`). Идемпотентно: тот же deb reprepro
просто не добавит повторно.

Зависимости CI-раннера: `sudo apt-get install -y reprepro gnupg curl`.