# RPM-репозиторий: povly-stream на GitHub Pages

> Хост — ветка gh-pages релизного репо: `https://povly.github.io/povly-stream-releases/rpm/`.
> Схема: createrepo_c + подпись repomd.xml (repomd.xml.asc) + KEY.gpg рядом.

## Первый запуск (вручную, один раз)

Тот же GPG-ключ, что и для APT (см. `packaging/apt/README.md`):
секрет `GPG_PRIVATE_KEY` (base64). Публичный ключ `KEY.gpg` в gh-pages
выгружает `publish.sh` автоматически.

## Установка (Fedora)

```bash
sudo curl -fsSL -o /etc/pki/rpm-gpg/RPM-GPG-KEY-povly-stream \
  https://povly.github.io/povly-stream-releases/rpm/KEY.gpg
sudo rpm --import /etc/pki/rpm-gpg/RPM-GPG-KEY-povly-stream
sudo dnf config-manager addrepo --from-repofile=https://povly.github.io/povly-stream-releases/rpm/povly-stream.repo
sudo dnf install povly-stream
```

(На старых Fedora: скопировать `povly-stream.repo` в `/etc/yum.repos.d/`.)

## Установка (openSUSE)

```bash
sudo zypper ar https://povly.github.io/povly-stream-releases/rpm/povly-stream.repo
sudo zypper ref && sudo zypper in povly-stream
```

## Как это работает

`publish.sh` (CI): скачивает `povly-stream-linux-amd64.rpm` релиза,
проверяет sha256, `createrepo_c`, подписывает `repodata/repomd.xml`
(`--detach-sign --armor`), self-verify, выгружает `rpm/` в gh-pages.
Зависимости CI-раннера: `sudo apt-get install -y createrepo_c gnupg curl`.