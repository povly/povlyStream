// Логика редактора (Plan Task 8): контролы <-> стиль, живое применение
// в iframe-превью (applyOverlayStyle из overlay.js — тот же рендер, что
// в OBS), пресеты (GET/POST /api/presets), сохранение (POST /api/prefs
// -> overlay.json + Style-push живым оверлеям).
(() => {
	'use strict';

	const $ = (id) => document.getElementById(id);
	const iframe = $('preview');
	const statusEl = $('status');
	let prefs = { port: 8791, server_enabled: true, style: {} };
	let presets = [];
	let flashTimer = null;
	// Тема: '' — встроенная (Dark/Light из стиля), имя — тема приложения
	// (палитра тянется с сервера и едет в превью + в OBS через Style-push).
	let appTheme = '';
	let palette = null;

	function say(msg) {
		statusEl.textContent = msg;
		clearTimeout(flashTimer);
		flashTimer = setTimeout(() => { statusEl.textContent = ''; }, 2500);
	}

	// Контролы: id -> поле OverlayStyle. Значения приводим к типам —
	// сервер всё равно санитизирует, но превью должно быть честным.
	const FIELDS = [
		['font_family', 'font_family', 'value'],
		['font_size_px', 'font_size_px', 'num'],
		['theme', 'theme', 'value'],
		['accent_mode', 'accent_mode', 'value'],
		['direction', 'direction', 'value'],
		['max_visible', 'max_visible', 'num'],
		['emote_scale', 'emote_scale', 'num'],
	];

	function readStyle() {
		const style = {};
		for (const [id, key, kind] of FIELDS) {
			const el = $(id);
			style[key] = kind === 'num' ? Number(el.value) || 0 : el.value;
		}
		style.show_platform_badges = $('show_platform_badges').checked;
		style.animation = $('animation').value;
		style.hide_after_sec = $('hide_enabled').checked
			? (Number($('hide_after_sec').value) || null)
			: null;
		style.chat_bg = $('chat_bg_transparent').checked ? '' : $('chat_bg').value;
		style.app_theme = appTheme;
		return style;
	}

	function writeStyle(style) {
		appTheme = style.app_theme || '';
		palette = null; // палитру подтянет syncTheme после загрузки списка
		for (const [id, key, kind] of FIELDS) {
			const v = style[key];
			$(id).value = kind === 'num' ? Number(v) : (v == null ? '' : v);
		}
		$('emote_scale').value = String(Number(style.emote_scale) || 2);
		$('show_platform_badges').checked = !!style.show_platform_badges;
		$('animation').value = style.animation || 'Fade';
		const hide = style.hide_after_sec != null;
		$('hide_enabled').checked = hide;
		$('hide_after_sec').value = hide ? style.hide_after_sec : 20;
		$('hide_after_sec').disabled = !hide;
		const bg = style.chat_bg || '';
		$('chat_bg_transparent').checked = bg === '';
		$('chat_bg').disabled = bg === '';
		$('chat_bg').value = /^#[0-9a-f]{6}$/i.test(bg) ? bg : '#101014';
		$('theme').value = appTheme || (style.theme === 'Light' ? 'Light' : 'Dark');
	}

	// Живое применение: тот же overlay.js внутри iframe — WYSIWYG 1:1
	// с OBS. iframe грузится асинхронно — на load повторяем.
	function applyLive() {
		const win = iframe.contentWindow;
		if (win && typeof win.applyOverlayStyle === 'function') {
			win.applyOverlayStyle(readStyle(), palette);
		}
	}

	// Выбор темы: встроенная (Dark/Light) или вариант приложения —
	// палитра тянется с сервера (/api/theme-palette) и применяется
	// вместе со стилем.
	async function syncTheme() {
		const value = $('theme').value;
		if (value === 'Dark' || value === 'Light') {
			appTheme = '';
			palette = null;
			return;
		}
		appTheme = value;
		palette = await fetch('/api/theme-palette?name=' + encodeURIComponent(value))
			.then((r) => (r.ok ? r.json() : null))
			.catch(() => null);
		if (!palette) say('Тема «' + value + '» не нашлась — встроенная схема');
	}
	iframe.addEventListener('load', applyLive);

	document
		.querySelectorAll('#controls input, #controls select')
		.forEach((el) => {
			el.addEventListener('input', () => {
				if (el.id === 'hide_enabled') $('hide_after_sec').disabled = !el.checked;
				if (el.id === 'chat_bg_transparent') $('chat_bg').disabled = el.checked;
				applyLive();
			});
			el.addEventListener('change', async () => {
				if (el.id === 'theme') await syncTheme();
				applyLive();
			});
		});

	// Шрифты — зеркала FontPreset (Rust enum): значения англ., подписи RU.
	$('font_family').replaceChildren(
		new Option('Системный', 'SystemUi'),
		new Option('Arial', 'Arial'),
		new Option('Roboto', 'Roboto'),
		new Option('Open Sans', 'OpenSans'),
		new Option('Inter', 'Inter'),
	);

	// Селект темы: встроенные схемы + варианты приложения из
	// themes/*.json (поставка + каталог пользователя).
	async function loadThemes() {
		const names = await fetch('/api/themes')
			.then((r) => (r.ok ? r.json() : { themes: [] }))
			.then((j) => j.themes || [])
			.catch(() => []);
		const sel = $('theme');
		sel.replaceChildren(
			new Option('Тёмная (встроенная)', 'Dark'),
			new Option('Светлая (встроенная)', 'Light'),
		);
		if (names.length) {
			const group = document.createElement('optgroup');
			group.label = 'Темы приложения';
			for (const name of names) group.appendChild(new Option(name, name));
			sel.appendChild(group);
		}
		sel.value = appTheme || (prefs.style && prefs.style.theme === 'Light' ? 'Light' : 'Dark');
	}

	async function loadPresets() {
		presets = await fetch('/api/presets')
			.then((r) => (r.ok ? r.json() : []))
			.catch(() => []);
		$('preset').replaceChildren(...presets.map((p) => new Option(p.name, p.name)));
	}

	$('preset').addEventListener('change', () => {
		const preset = presets.find((p) => p.name === $('preset').value);
		if (!preset) return;
		writeStyle(preset.style);
		applyLive();
		say('Пресет «' + preset.name + '» применён — не забудь Сохранить');
	});

	$('preset-save').addEventListener('click', async () => {
		const name = prompt('Имя пресета:', 'Мой пресет');
		if (!name) return;
		const resp = await fetch('/api/presets', {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ name, style: readStyle() }),
		});
		if (!resp.ok) {
			say('Сервер отклонил пресет');
			return;
		}
		say('Пресет «' + name + '» сохранён');
		await loadPresets();
		$('preset').value = name;
	});

	$('save').addEventListener('click', async () => {
		const resp = await fetch('/api/prefs', {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify(Object.assign({}, prefs, { style: readStyle() })),
		});
		if (!resp.ok) {
			say('Сервер отклонил конфиг');
			return;
		}
		prefs = await resp.json();
		say('Сохранено — оверлей в OBS обновился ✓');
		$('save').disabled = true;
		setTimeout(() => { $('save').disabled = false; }, 800);
	});

	// Старт: текущий конфиг (порт/автозапуск не трогаем — они в
	// настройках приложения), стиль — в контролы, пресеты — в список.
	(async () => {
		prefs = await fetch('/api/prefs')
			.then((r) => (r.ok ? r.json() : prefs))
			.catch(() => prefs);
		writeStyle(prefs.style);
		await loadThemes();
		await loadPresets();
	})();
})();