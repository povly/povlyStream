# Homebrew tap: povly/homebrew-tap

> Канал macOS (Apple Silicon). Официальный репозиторий homebrew/cask пока
> недоступен: критерий нотабельности — 30+ forks/watchers или 75+ stars
> (для self-submission владельцем: 90/225). Свой tap — без критериев.

## Первый запуск (вручную, один раз)

1. Создать публичный пустой репо `povly/homebrew-tap` (ветка main).
2. Скопировать `Casks/povly-stream.rb` из этого каталога в tap
   (`Casks/povly-stream.rb`), подставив текущие version/sha256
   (команды см. в `packaging/winget/README.md` — та же схема через
   `release_meta.sh`).
3. Токен с правом push в tap → секрет `TAP_TOKEN` (fine-grained PAT,
   scope Contents: read/write только на этот репо).

## Пользовательская установка

```bash
brew tap povly/tap
brew install --cask povly-stream
```

## Обновление версий

CI (`package-managers.yml`) сам коммитит version/sha256 через
`publish.sh` при каждом релизе; `brew upgrade` подхватывает.
Gatekeeper: бинарник без подписи — caveat в cask подсказывает
`xattr -d com.apple.quarantine`; полноценное решение (Developer ID +
notarization) — отдельная задача, нужен аккаунт Apple Developer ($99/год).

## Проверки

- [ ] `ruby -c Casks/povly-stream.rb` — синтаксис (локально ruby недоступен; проверка в CI macOS runner или через docker ruby).
- [ ] sha256 в cask совпадает с `checksums.txt` релиза.
