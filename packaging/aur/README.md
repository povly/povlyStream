# AUR: povly-stream-bin

> Шаблон PKGBUILD для AUR. Имя с суффиксом @T@-bin@T@ обязательно: пакет
> ставит готовый бинарник из релиза (правило ArchWiki — AUR submission
> guidelines, «Rules of submission»). Приложение — GPL-3.0:
> @T@license=('GPL3')@T@, файл @T@LICENSE@T@ — текст GPL-3.0 для репо AUR.

## Первая подача (вручную, один раз)

1. Аккаунт на [aur.archlinux.org](https://aur.archlinux.org/register/).
2. SSH-ключ: @T@ssh-keygen -f ~/.ssh/aur@T@ (отдельный ключ, чтобы отзывать
   выборочно), публичный ключ — в профиль «My Account»:

   @T@~/.ssh/config@T@
   ```
   Host aur.archlinux.org
     IdentityFile ~/.ssh/aur
     User aur
   ```

3. Клонировать (будущий) пакет — предупреждение о пустом репозитории ожидаемо:

   @T@git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/povly-stream-bin.git@T@

4. Скопировать @T@PKGBUILD@T@ и @T@LICENSE@T@ из @T@packaging/aur/@T@ в клон.
   Подставить текущую версию и sha256 baseline-артефакта:

   ```bash
   V=$(packaging/common/release_meta.sh --get version)
   S=$(packaging/common/release_meta.sh --artifact povly-stream-linux-amd64.tar.gz --get sha256)
   sed -i "s/^pkgver=.*/pkgver=$V/; s/REPLACE_WITH_SHA256_OF_RELEASE_TARGZ/$S/" PKGBUILD
   makepkg --printsrcinfo > .SRCINFO
   ```

5. Проверить сборку локально: @T@makepkg -f@T@ (нужен базовый Arch;
   опционально @T@namcap PKGBUILD@T@).
6. Опубликовать:

   ```bash
   git add PKGBUILD .SRCINFO LICENSE
   git commit -m "povly-stream v$V"
   git push origin master
   ```

После первой подачи обновления версий делает CI (@T@packaging/aur/publish.sh@T@
+ job в @T@package-managers.yml@T@, секрет @T@AUR_SSH_PRIVATE_KEY@T@).
Публичный SSH-ключ из шага 2 остаётся привязанным к аккаунту.

## Варианты уровней CPU (v3/v4, CachyOS-стиль)

Кроме baseline-пакета публикуются варианты под уровни x86-64-v3 (AVX2) и
v4 (AVX-512): pkgbase `povly-stream-v3-bin` / `povly-stream-v4-bin` —
шаблоны `PKGBUILD-v3` / `PKGBUILD-v4` в этом каталоге. Пакеты конфликтуют
с `povly-stream-bin` (устанавливается один), `provides povly-stream`.

Первая подача варианта — вручную, как у base (клон, копия шаблона,
версия/sha256 через `release_meta.sh --artifact povly-stream-linux-amd64-v3.tar.gz`),
далее CI обновляет все три пакета в одном прогоне.

## Проверки

- [ ] @T@makepkg --printsrcinfo@T@ генерирует корректный .SRCINFO (в CI — docker-образ archlinux).
- [ ] sha256 в PKGBUILD совпадает с @T@checksums.txt@T@ релиза.
- [ ] @T@makepkg -f@T@ собирает пакет и устанавливает файлы в ожидаемые пути.
