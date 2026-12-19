# Сайт: скачивание povly-stream

> Готовый drop-in для сайта проекта: посетитель качает с сайта, а не с
> GitHub. Бэкенд не нужен — все ссылки «вечные» (GitHub сам ведёт на
> последний релиз), версия подтягивается из `latest.json` (Pages) с
> fallback на GitHub API. Любой статический хостинг.

## Что здесь

| Файл | Что это |
|------|---------|
| `download.html` | готовая **страница скачивания** целиком: автоопределение ОС, большая кнопка, все форматы, команды пакетных менеджеров с копированием, тёмная тема. Залить как `…/download/` на сайт — и готово |
| `embed.html` | компактный **виджет** (кнопка + версия + alt-формат) для вставки в существующую страницу |
| `make_latest.py` | генератор `latest.json` (используется release.yml) |

## Данные последней версии: latest.json

`release.yml` публикует `latest.json` ассетом релиза, `package-managers.yml`
(job `pages-latest`) копирует его на Pages:

```
https://povly.github.io/povly-stream-releases/latest.json
```

JS на сайте сначала пробует Pages (нет API-лимитов), затем
`api.github.com/repos/<repo>/releases/latest` (CORS открыт, лимит
60/час/IP — с localStorage-кешем на час хватает), при недоступности —
кнопки работают без цифры (ссылки вечные).

**Чтобы Pages заработал:** релизный репо → Settings → Pages →
«Deploy from a branch» → branch `gh-pages` → Save. Ветка появится
после первого успешного `package-managers.yml` (или apt/rpm-джобы).

## Как встроить (3 варианта)

1. **Целая страница**: скопировать `download.html` на сайт
   (`ваш-сайт/download/index.html`). Отредактировать только ссылки
   `povly/…`, если домен/ник другой.
2. **Виджет в существующую страницу**: скопировать содержимое
   `embed.html` (div + script) в нужное место.
3. **Только вечные ссылки** (без JS): таблица в `docs/releases.md`
   («Ссылки для сайта») — `releases/latest/download/<имя ассета>`.

## Кастомизация

- Цвет акцента: в `download.html` переменная `--acc` (сейчас `#e0533d`).
- Заголовок/описание — прямо в HTML.
- Если репо переименован: заменить `povly/povly-stream-releases` в
  HTML/JS и `REPO` в `make_latest.py` берётся из CI-переменной.

## Проверки

- [ ] `make_latest.py` валидирует входы и JSON-вывод (py_compile + прогон с фикстурным тегом — OK).
- [ ] `download.html`/`embed.html`: ссылки соответствуют контракту ассетов (`packaging/README.md`) — сверено по именам файлов.
- [ ] `latest.json` появляется ассетом следующего релиза и на Pages после первого `package-managers.yml`.