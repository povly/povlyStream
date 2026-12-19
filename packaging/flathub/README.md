# Flathub: анализ подачи (канал отложен)

> Обновление к `docs/packaging.md` (исследование 2026-12-19): Flathub
> **допускает проприетарные приложения** — включение оценивается
> case-by-case ревьюерами. Формулировка «требует публичные исходники —
> не пройти» в доке устарела; высокая трудоёмкость и ревью — реальная
> причина отложить.

## Что понадобится при подаче

| Требование | Статус у нас | Комментарий |
|---|---|---|
| Публичный manifest в репо flathub | отсутствует | модель для проприетарных: manifest качает наш публичный артефакт релиза; права подтверждает владелец |
| APP_ID reverse-DNS | готов | `io.github.PovlyStream.PovlyStream` уже используется flatpak-шагом release.yml |
| AppStream metainfo | готов | `packaging/linux/io.github.PovlyStream.PovlyStream.metainfo.xml` (Task 13) — Flathub требует его |
| Sandbox-совместимость | в основном готова | flatpak build-finish уже задаёт permissions (network, x11/wayland, dri, xdg-каталоги); ревью может попросить пояснение permissions |
| Линтер | не прогонялся | `flatpak-builder-lint` — прогнать перед подачей |
| Permission review | — | в PR объяснить каждый permission |
| Generative AI policy | — | прочитать перед подачей: flathub docs «for app authors → requirements» |
| Установка из репо | готово | bundle `povly-stream-linux-amd64.flatpak` уже в релизах |

## Критерии «когда начинать»

1. Устойчивый спрос от пользователей Flathub (issue/запросы).
2. Стабильность формата артефактов релиза (контракт `packaging/README.md`).
3. Готовность владельца поддерживать manifest в внешнем репозитории
   (обновления app после принятия идут без повторной подачи).

## Ссылки

- Требования: https://docs.flathub.org/docs/for-app-authors/requirements
- Подача (PR-процесс): https://docs.flathub.org/docs/for-app-authors/submission
- MetaInfo: https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines
- Linter: https://docs.flathub.org/docs/for-app-authors/linter

Проверка ссылок: владелец (перечислить руками при подаче).