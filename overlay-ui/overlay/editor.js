// Логика редактора (Plan Task 8): контролы <-> стиль, живое применение
// в iframe-превью, пресеты, сохранение, переключатель языка RU/EN
// (запрос 2026-12-24: «сделать переключатель языка»).
(() => {
	'use strict';

	const $ = (id) => document.getElementById(id);
	const iframe = $('preview');
	let prefs = { port: 8791, server_enabled: true, style: {} };
	let presets = [];
	let flashTimer = null;
	// Тема: '' — встроенная (Dark/Light из стиля), имя — тема приложения.
	let appTheme = '';
	let palette = null;
	let lang = localStorage.getItem('overlay-editor-lang') || 'ru';

	// ─── i18n редактора ───
	const I18N = {
		ru: {
			title: 'редактор оверлея',
			save: 'Сохранить',
			'g.preset': 'Пресет',
			'g.text': 'Текст',
			'g.scheme': 'Схема',
			'g.chatbg': 'Фон чата',
			'g.messages': 'Сообщения',
			'g.emotes': 'Смайлы и бейджи',
			'g.animation': 'Анимация',
			font: 'Шрифт',
			size: 'Размер',
			theme: 'Тема',
			accents: 'Акценты',
			'acc.platform': 'Цвета платформ',
			'acc.mono': 'Монохром',
			transparent: 'Прозрачный (поверх сцены)',
			color: 'Цвет',
			order: 'Порядок',
			'ord.bottom': 'Снизу вверх',
			'ord.top': 'Сверху вниз',
			maxVisible: 'Лимит видимых',
			hide: 'Скрывать сообщения через',
			sec: 'сек',
			'bots.hide': 'Скрывать ботов',
			emoteScale: 'Масштаб смайлов',
			platIcons: 'Иконки платформ',
			demo: 'Демо-сообщения (пока чат не подключён)',
			appearance: 'Появление',
			'anim.fade': 'Плавно (fade)',
			'anim.none': 'Без анимации',
			'theme.dark': 'Тёмная (встроенная)',
			'theme.light': 'Светлая (встроенная)',
			'theme.group': 'Темы приложения',
			saved: 'Сохранено — оверлей в OBS обновился ✓',
			saveErr: 'Сервер отклонил конфиг',
			presetApplied: 'применён — не забудь Сохранить',
			presetSaved: 'Пресет сохранён',
			presetErr: 'Сервер отклонил пресет',
			themeNotFound: 'Тема не нашлась — встроенная схема',
		},
		en: {
			title: 'overlay editor',
			save: 'Save',
			'g.preset': 'Preset',
			'g.text': 'Text',
			'g.scheme': 'Scheme',
			'g.chatbg': 'Chat background',
			'g.messages': 'Messages',
			'g.emotes': 'Emotes & badges',
			'g.animation': 'Animation',
			font: 'Font',
			size: 'Size',
			theme: 'Theme',
			accents: 'Accents',
			'acc.platform': 'Platform colors',
			'acc.mono': 'Monochrome',
			transparent: 'Transparent (over the scene)',
			color: 'Color',
			order: 'Order',
			'ord.bottom': 'Bottom up',
			'ord.top': 'Top down',
			maxVisible: 'Visible limit',
			hide: 'Hide messages after',
			sec: 'sec',
			'bots.hide': 'Hide bots',
			emoteScale: 'Emote scale',
			platIcons: 'Platform icons',
			demo: 'Demo messages (until real chat)',
			appearance: 'Appearance',
			'anim.fade': 'Smooth (fade)',
			'anim.none': 'No animation',
			'theme.dark': 'Dark (built-in)',
			'theme.light': 'Light (built-in)',
			'theme.group': 'App themes',
			saved: 'Saved — the OBS overlay has updated ✓',
			saveErr: 'Server rejected the config',
			presetApplied: 'applied — remember to Save',
			presetSaved: 'Preset saved',
			presetErr: 'Server rejected the preset',
			themeNotFound: 'Theme not found — built-in scheme',
		},
	};

	const t = (key) => (I18N[lang] && I18N[lang][key]) || I18N.ru[key] || key;

	function applyI18n() {
		document.documentElement.lang = lang;
		document.title = 'povly-stream — ' + t('title');
		for (const el of document.querySelectorAll('[data-i18n]')) {
			el.textContent = t(el.dataset.i18n);
		}
		// Тултип кнопки сохранения пресета — тоже словарь.
		const presetSave = $('preset-save');
		if (presetSave) presetSave.title = t('presetSaved');
	}

	function say(msg, kind) {
		const toast = document.createElement('div');
		toast.className = 'toast' + (kind === 'err' ? ' err' : '');
		toast.textContent = msg;
		$('toast-box').appendChild(toast);
		setTimeout(() => toast.classList.add('out'), 2300);
		setTimeout(() => toast.remove(), 2650);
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
		style.demo = $('demo_messages').checked;
		style.animation = $('animation').value;
		style.hide_after_sec = $('hide_enabled').checked
			? (Number($('hide_after_sec').value) || null)
			: null;
		style.hide_bots = $('hide_bots').checked;
		style.chat_bg = $('chat_bg_transparent').checked ? '' : $('chat_bg').value;
		// Тема: имя варианта приложения — в app_theme; в theme (enum
		// Dark/Light) — только база-фолбэк, иначе сервер не разберёт.
		const themeValue = $('theme').value;
		if (themeValue === 'Dark' || themeValue === 'Light') {
			style.theme = themeValue;
			style.app_theme = '';
		} else {
			style.theme = 'Dark';
			style.app_theme = themeValue;
		}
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
		$('demo_messages').checked = style.demo !== false;
		$('animation').value = style.animation || 'Fade';
		$('hide_bots').checked = !!style.hide_bots;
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

	// Выбор темы: встроенная (Dark/Light) или вариант приложения —
	// палитра тянется с сервера (/api/theme-palette) и применяется
	// вместе со стилем.
	// Встроенные палитры — зеркала ThemePalette::builtin_* (models.rs).
	const BUILTIN_PALETTES = {
		Dark: {
			background: '#101014', foreground: '#f2f2f7',
			muted: 'rgba(255, 255, 255, 0.75)', border: 'rgba(255, 255, 255, 0.09)',
			accent: '#9146FF',
		},
		Light: {
			background: '#E5E9EF', foreground: '#4c4f69',
			muted: '#9a9db2', border: '#CCD0DA', accent: '#4c4f69',
		},
	};

	async function syncTheme() {
		const value = $('theme').value;
		if (value === 'Dark' || value === 'Light') {
			appTheme = '';
			palette = BUILTIN_PALETTES[value];
			return;
		}
		appTheme = value;
		palette = await fetch('/api/theme-palette?name=' + encodeURIComponent(value))
			.then((r) => (r.ok ? r.json() : null))
			.catch(() => null);
		if (!palette) say(t('themeNotFound'), 'err');
	}

	// Шрифты — зеркала FontPreset (Rust enum): значения англ., подписи
	// переводятся словарём при смене языка.
	function fillFontSelect() {
		const fonts = [
			['SystemUi', lang === 'ru' ? 'Системный' : 'System'],
			['Arial', 'Arial'],
			['Roboto', 'Roboto'],
			['OpenSans', 'Open Sans'],
			['Inter', 'Inter'],
			['Montserrat', 'Montserrat'],
			['JetBrainsMono', 'JetBrains Mono'],
			['Unbounded', 'Unbounded'],
			['Nunito', 'Nunito'],
			['Oswald', 'Oswald'],
		];
		$('font_family').replaceChildren(...fonts.map(([v, l]) => new Option(l, v)));
		$('font_family').value = readStyle().font_family || 'SystemUi';
	}

	async function loadThemes() {
		const names = await fetch('/api/themes')
			.then((r) => (r.ok ? r.json() : { themes: [] }))
			.then((j) => j.themes || [])
			.catch(() => []);
		const sel = $('theme');
		sel.replaceChildren(
			new Option(t('theme.dark'), 'Dark'),
			new Option(t('theme.light'), 'Light'),
		);
		if (names.length) {
			const group = document.createElement('optgroup');
			group.label = t('theme.group');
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
		// Пресет меняет стиль, но НЕ тему: выбранная в селекте тема
		// (встроенная или приложения) остаётся — фидбек 2026-12-24
		// «выбрал пресет и сохранил, после перезагрузки сбрасывается».
		const keptThemeValue = $('theme').value;
		const keptAppTheme = appTheme;
		const keptPalette = palette;
		writeStyle(preset.style);
		$('theme').value = keptThemeValue;
		appTheme = keptAppTheme;
		palette = keptPalette;
		applyLive();
		say('«' + preset.name + '» ' + t('presetApplied'));
	});

	$('preset-save').addEventListener('click', async () => {
		const name = prompt(t('presetSaved') + ':', 'povly');
		if (!name) return;
		const resp = await fetch('/api/presets', {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ name, style: readStyle() }),
		});
		if (!resp.ok) {
			say(t('presetErr'), 'err');
			return;
		}
		say(t('presetSaved') + ' «' + name + '»');
		await loadPresets();
		$('preset').value = name;
	});

	$('save').addEventListener('click', async () => {
		const resp = await fetch('/api/prefs', {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify(
				Object.assign({}, prefs, {
					style: readStyle(),
					preset_name: $('preset').value || '',
				}),
			),
		});
		if (!resp.ok) {
			say(t('saveErr'), 'err');
			return;
		}
		prefs = await resp.json();
		say(t('saved'));
		$('save').disabled = true;
		setTimeout(() => { $('save').disabled = false; }, 800);
	});

	// Переключатель языка: словарь на весь интерфейс + localStorage.
	$('lang').addEventListener('change', () => {
		lang = $('lang').value;
		localStorage.setItem('overlay-editor-lang', lang);
		applyI18n();
		fillFontSelect();
		loadThemes().then(async () => {
			$('theme').value = appTheme || (prefs.style && prefs.style.theme === 'Light' ? 'Light' : 'Dark');
			await syncTheme();
		});
	});

	// Старт: текущий конфиг (порт/автозапуск не трогаем — они в
	// настройках приложения), стиль — в контролы, пресеты — в список.
	(async () => {
		applyI18n();
		fillFontSelect();
		prefs = await fetch('/api/prefs')
			.then((r) => (r.ok ? r.json() : prefs))
			.catch(() => prefs);
		writeStyle(prefs.style);
		await loadThemes();
		// Палитра сохранённой/выбранной темы — до первого applyLive,
		// иначе превью после перезапуска показывает встроенную схему
		// (фидбек 2026-12-24 «сбрасывается после перезагрузки»).
		await syncTheme();
		await loadPresets();
		// Восстановить выбор пресета (если стиль сохранён из пресета).
		if (prefs.preset_name) $('preset').value = prefs.preset_name;
		applyLive();
	})();
})();