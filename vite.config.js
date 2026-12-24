// Vite — ТОЛЬКО dev-инструмент страницы оверлея (Plan Task 7; запрос
// пользователя 2026-12-24 «чисто оптимизированный скрипт, стили»).
// Прод-путь не меняется: страница вшита rust-embed в бинарник и
// раздаётся axum из assets/overlay — node/vite в сборке релиза не
// участвуют. Dev-цикл: `bun run dev:overlay` → открыть
// http://localhost:5173/assets/overlay/index.html?preview=1 (превью
// без приложения) или тот же путь без ?preview для живого фида —
// /ws и /api проксируются на сервер povly-stream (:8791). Правки
// overlay.css/overlay.js перезаряжаются на лету (HMR).
//
// Без import defineConfig: обычный объект-конфиг — vite грузит его
// своим резолвером, сторонние импорты не нужны.
/** @type {import('vite').UserConfig} */
export default {
	server: {
		port: 5173,
		proxy: {
			'/ws': { target: 'ws://127.0.0.1:8791', ws: true },
			'/api': 'http://127.0.0.1:8791',
			'/cache-images': 'http://127.0.0.1:8791',
			'/badge': 'http://127.0.0.1:8791',
		},
	},
};