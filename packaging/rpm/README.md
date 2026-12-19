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

## COPR (опциональный канал)

> COPR требует публичный **рецепт сборки** (SRPM), а не исходники приложения:
> `Source0` spec'а указывает на публичный артефакт релиза, поэтому канал
> работает и при закрытом коде. Подача — вручную, один раз.

1. Бесплатный аккаунт Fedora: [accounts.fedoraproject.org](https://accounts.fedoraproject.org/).
2. Создать проект на [copr.fedorainfracloud.org](https://copr.fedorainfracloud.org/): имя `povly-stream`, chroot `fedora-rawhide-x86_64` (+ `fedora-4x-x86_64` по желанию).
3. Собрать SRPM локально: `./build_srpm.sh` (docker fedora) → `povly-stream-<ver>-1.src.rpm`.
4. Загрузить SRPM в проект (Builds → New Build → Upload). Дальше на каждый релиз — повторить шаг 3–4 (автоматизация не входит в MVP).

Пользователь: `dnf copr enable <user>/povly-stream && dnf install povly-stream`.

Проверки: `rpmbuild -bs` в docker (см. `build_srpm.sh`); синтаксис spec —
заголовки Name/Version/Release/Source0/%files сверены чек-листом.
