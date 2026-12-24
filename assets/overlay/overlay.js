// Логика страницы-оверлея (Plan Task 7, запрос 2026-12-24): WS-фид с
// авто-reconnect (переживает перезапуск Browser Source OBS), рендер
// сообщений из payload сервера (Task 6), применение стилей через
// CSS-переменные. Превью-режим (?preview=1) рисует тестовые сообщения
// без WS — его использует редактор (Task 8) как живое превью.
//
// Безопасность: весь пользовательский текст — только textContent;
// URL картинок пропускаются строго http(s). innerHTML не используется.
(() => {
	'use strict';

	const chatEl = document.getElementById('chat');
	const params = new URLSearchParams(location.search);
	const previewMode = params.get('preview') === '1';
	const wsUrl = (location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws';

	// Стиль до первого кадра — serde-дефолты OverlayStyle (единая истина).
	let style = {
		font_family: 'SystemUi',
		font_size_px: 14,
		theme: 'Dark',
		accent_mode: 'Platform',
		message_bg_opacity: 0.7,
		direction: 'BottomUp',
		max_visible: 50,
		hide_after_sec: null,
		emote_scale: 2,
		show_platform_badges: true,
		animation: 'Fade',
		chat_bg: '',
	};

	// Web-safe стеки — зеркала FontPreset::css_stack в overlay/models.rs.
	const FONT_STACKS = {
		SystemUi: "system-ui, -apple-system, 'Segoe UI', sans-serif",
		Arial: "Arial, 'Helvetica Neue', sans-serif",
		Roboto: "'Roboto', 'Segoe UI', sans-serif",
		OpenSans: "'Open Sans', 'Segoe UI', sans-serif",
		Inter: "'Inter', 'Segoe UI', sans-serif",
	};

	// Google Fonts (дополнение 2026-12-24: «если в системе нет — от
	// гугла»): SystemUi/Arial системные — CDN не трогаем; для остальных
	// лениво вставляем <link> выбранного семейства (веса 400/700).
	const GOOGLE_FONTS = {
		Roboto: 'Roboto:wght@400;700',
		OpenSans: 'Open+Sans:wght@400;700',
		Inter: 'Inter:wght@400;700',
	};
	const loadedFonts = new Set();
	function ensureFont(family) {
		const spec = GOOGLE_FONTS[family];
		if (!spec || loadedFonts.has(family)) return;
		loadedFonts.add(family);
		const link = document.createElement('link');
		link.rel = 'stylesheet';
		link.href = 'https://fonts.googleapis.com/css2?family=' + spec + '&display=swap';
		document.head.appendChild(link);
	}

	// Цвета платформ — зеркала Platform::color домена.
	const PLATFORM_COLORS = {
		twitch: '#9146FF',
		youtube: '#FF0033',
		kick: '#53FC18',
		vk: '#0077FF',
	};

	function applyStyle(next) {
		style = Object.assign({}, style, next);
		const root = document.documentElement.style;
		root.setProperty('--ov-font', FONT_STACKS[style.font_family] || FONT_STACKS.SystemUi);
		root.setProperty('--ov-font-size', style.font_size_px + 'px');
		root.setProperty('--ov-emote-size', (1.05 + 0.15 * style.emote_scale) + 'em');
		root.setProperty('--ov-panel', panelColor(style));
		root.setProperty('--ov-shadow', style.theme === 'Light'
			? '0 2px 3px rgba(255,255,255,0.9)'
			: '0 2px 3px rgba(0,0,0,0.85)');
		root.setProperty('--ov-accent', style.accent_mode === 'Monochrome'
			? (style.theme === 'Light' ? '#666' : '#aaa')
			: PLATFORM_COLORS.twitch);
		chatEl.classList.toggle('mono', style.accent_mode === 'Monochrome');
		chatEl.classList.toggle('anim-fade', style.animation === 'Fade');
		chatEl.classList.toggle('dir-bottom-up', style.direction !== 'TopDown');
		chatEl.classList.toggle('dir-top-down', style.direction === 'TopDown');
		// Фон всего чата: задан в стиле — красим (сцена «чистый чат»);
		// пустой + превью — тёмная демо-подложка (В ОТСУТСТВИЕ фона
		// браузер белый, в OBS остаётся прозрачным — preview-only).
		chatEl.style.background = style.chat_bg
			|| (previewMode ? 'linear-gradient(160deg, #16161d, #101014)' : 'transparent');
		ensureFont(style.font_family);
	}

	// Пластина: тёмная/светлая с непрозрачностью из стиля (rgb без альфы
	// + отдельная переменная нельзя в одном значении — собираем rgba).
	function panelColor(s) {
		const a = clamp(Number(s.message_bg_opacity) || 0, 0, 1);
		return s.theme === 'Light'
			? 'rgba(248, 248, 252, ' + a + ')'
			: 'rgba(14, 14, 18, ' + a + ')';
	}
	function clamp(v, lo, hi) { return Math.min(hi, Math.max(lo, v)); }

	function hexToRgb(hex) {
		const m = /^#([0-9a-f]{6})$/i.exec(hex || '');
		if (!m) return [136, 136, 136];
		const n = parseInt(m[1], 16);
		return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
	}

	// Фон сообщения: цвет платформы, подмешанный к базе темы (фидбек
	// 2026-12-24 «фон надо покрасить»). tintShare — доля акцента в
	// пластине; superchat красим сильнее, монохром не красим вовсе.
	function tintedPanel(accentHex, theme, opacity, tintShare) {
		const base = theme === 'Light' ? [248, 248, 252] : [14, 14, 18];
		const accent = hexToRgb(accentHex);
		const mix = (i) => Math.round(base[i] * (1 - tintShare) + accent[i] * tintShare);
		return 'rgba(' + mix(0) + ',' + mix(1) + ',' + mix(2) + ',' + clamp(opacity, 0, 1) + ')';
	}

	// URL для src/mask: http(s) — боевые CDN-ссылки payload; относительные
	// «/assets/…» — иконки платформ с нашего сервера; data:image — смайлы
	// превью. Остальное (javascript: и пр.) отсекается.
	function safeUrl(url) {
		return typeof url === 'string'
			&& (/^https:\/\//.test(url) || /^\/[^/]/.test(url) || /^data:image\//.test(url))
			? url
			: '';
	}

	// Плашки хайлайтов: подписи + цвета — зеркало highlight_chips
	// приложения (Первое сообщение — амбер, Возвращается — фиолет,
	// Cheer/Награда — пурпур 0x9146FF).
	const HIGHLIGHTS = {
		first_message: { label: () => 'Первое сообщение', color: '#F59E0B' },
		returning_chatter: { label: () => 'Возвращается', color: '#8B5CF6' },
		cheer: { label: (bits) => 'Cheer ' + (bits || 0), color: '#9146FF' },
		reward: { label: () => 'Награда', color: '#9146FF' },
	};
	// Цвет текста чипа по яркости фона (зеркало chip_text_color):
	// на амбере — тёмный, на пурпурных — белый.
	function chipTextColor(hex) {
		const [r, g, b] = hexToRgb(hex);
		return 0.299 * r + 0.587 * g + 0.114 * b > 150 ? '#1a1a1f' : '#ffffff';
	}

	function renderMessage(payload) {
		const el = document.createElement('div');
		el.className = 'msg'
			+ (payload.system ? ' system' : '')
			+ (payload.accent ? ' accent' : '')
			+ (payload.superchat ? ' superchat' : '');
		el.dataset.platform = payload.platform;
		// Акцент (--msg-accent) приходит из CSS по data-platform,
		// монохром перекрывает правило #chat.mono — inline не ставим.
		// Покрашенная пластина (фон сообщения): у системных строк фон
		// задаёт CSS (прозрачный/акцентный), здесь — обычные и суперчат.
		const highlights = payload.highlights || [];
		if (!payload.system) {
			// Событие хайлайта красит строку сильнее платформы (как tint
			// строки в приложении, 0x2E ≈ 0.18 альфы).
			const hl = highlights.length ? HIGHLIGHTS[highlights[0].kind] : null;
			const accent = hl ? hl.color : (PLATFORM_COLORS[payload.platform] || '#888888');
			const share = payload.superchat ? 0.30
				: (style.accent_mode === 'Monochrome' ? 0 : (hl ? 0.22 : 0.16));
			el.style.background = tintedPanel(
				accent,
				style.theme,
				Number(style.message_bg_opacity) || 0,
				share,
			);
		}

		const meta = document.createElement('span');
		meta.className = 'meta';
		if (style.show_platform_badges && !payload.system) {
			// Как в приложении: тот же знак из assets/icons/platform, но
			// через CSS-маску со светлой заливкой (в SVG нет fill — <img>
			// рисовал чёрным, на тёмной пластине не видно).
			const plat = document.createElement('span');
			plat.className = 'plat';
			const iconUrl = safeUrl('/assets/icons/platform/' + payload.platform + '.svg');
			plat.style.webkitMaskImage = 'url("' + iconUrl + '")';
			plat.style.maskImage = 'url("' + iconUrl + '")';
			plat.title = payload.platform;
			meta.appendChild(plat);
		}
		// Чип суперчата — в шапке (как в приложении: head = иконка, чип,
		// бейджи, ник, время); тело несёт только текст сообщения.
		if (payload.superchat) {
			const chip = document.createElement('span');
			chip.className = 'superchip';
			chip.textContent = payload.superchat.amount;
			chip.style.background = 'rgb(' + (payload.superchat.color >> 16 & 255) + ','
				+ (payload.superchat.color >> 8 & 255) + ','
				+ (payload.superchat.color & 255) + ')';
			meta.appendChild(chip);
		}
		for (const b of payload.badges || []) {
			if (!safeUrl(b.url)) continue;
			const img = document.createElement('img');
			img.src = b.url;
			img.alt = b.title || b.kind;
			img.title = b.title || b.kind;
			meta.appendChild(img);
		}
		if (payload.author) {
			const author = document.createElement('span');
			author.className = 'author';
			author.textContent = payload.author;
			if (payload.color) author.style.setProperty('--author-color', payload.color);
			meta.appendChild(author);
		}
		// Время в шапке строки, приглушённое (как в приложении).
		const time = document.createElement('span');
		time.className = 'time';
		time.textContent = payload.time || '';
		meta.appendChild(time);
		el.appendChild(meta);

		const body = document.createElement('span');
		body.className = 'body';
		for (const seg of payload.segments || []) {
			if (seg.type === 'emote') {
				const img = document.createElement('img');
				img.className = 'emote';
				img.src = safeUrl(seg.url);
				img.alt = seg.code || 'emote';
				img.title = seg.code || '';
				img.loading = 'eager'; // в кадре OBS ленивые смайлы «догоняют» рывком
				body.appendChild(img);
			} else {
				const span = document.createElement('span');
				span.textContent = seg.text;
				body.appendChild(span);
			}
		}
		el.appendChild(body);

		// Плашки хайлайтов — колонка справа сверху (как в приложении).
		const chips = document.createElement('span');
		chips.className = 'hl-col';
		for (const hl of highlights) {
			const def = HIGHLIGHTS[hl.kind];
			if (!def) continue;
			const chip = document.createElement('span');
			chip.className = 'hl';
			chip.textContent = def.label(hl.bits);
			chip.style.background = def.color;
			chip.style.color = chipTextColor(def.color);
			chips.appendChild(chip);
		}
		if (chips.children.length) el.appendChild(chips);

		chatEl.appendChild(el);
		prune();
		scheduleHide(el);
	}

	// Лимит видимых: считаем живые строки; исчезающие (.hiding) не
	// считаем занятыми — после transition DOM чистит transitionend.
	function prune() {
		const live = [...chatEl.children].filter((el) => !el.classList.contains('hiding'));
		while (live.length > style.max_visible) {
			const oldest = live.shift();
			hideNow(oldest);
		}
	}

	function hideNow(el) {
		if (el.classList.contains('hiding')) return;
		el.classList.add('hiding');
		el.addEventListener('transitionend', () => el.remove(), { once: true });
		// Страховка: transitionend может не прийти (скрытая вкладка OBS).
		setTimeout(() => el.remove(), 800);
	}

	function scheduleHide(el) {
		if (style.hide_after_sec == null) return;
		setTimeout(() => hideNow(el), style.hide_after_sec * 1000);
	}

	// ─── WS-фид с reconnect (перезапуск источника OBS — норма) ───
	let ws = null;
	let reconnectDelay = 1000;
	function connect() {
		ws = new WebSocket(wsUrl);
		ws.onopen = () => { reconnectDelay = 1000; };
		ws.onmessage = (ev) => {
			let data;
			try { data = JSON.parse(ev.data); } catch { return; }
			handlePush(data);
		};
		ws.onclose = () => {
			setTimeout(connect, reconnectDelay);
			reconnectDelay = Math.min(reconnectDelay * 2, 30000); // 1с → 30с
		};
		ws.onerror = () => ws.close();
	}

	function handlePush(push) {
		switch (push.type) {
			case 'init':
				chatEl.replaceChildren();
				applyStyle(push.style || {});
				for (const m of push.history || []) renderMessage(m);
				break;
			case 'message':
				renderMessage(push.message || {});
				break;
			case 'style':
				applyStyle(push.style || {});
				break;
			case 'status':
				// v1: статусы не рисуем; кадр игнорируем (карта активных
				// каналов пригодится фильтру в будущих версиях).
				break;
			default:
				break;
		}
	}

	// ─── Превью для редактора (?preview=1): без WS, тестовый набор ───
	function fakeEmote(letter, hue) {
		const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">'
			+ '<rect width="64" height="64" rx="12" fill="hsl(' + hue + ',70%,55%)"/>'
			+ '<text x="32" y="44" font-size="36" text-anchor="middle">' + letter + '</text>'
			+ '</svg>';
		return 'data:image/svg+xml;utf8,' + encodeURIComponent(svg);
	}

	function previewMessages() {
		const base = (platform, author, text, extra) => Object.assign({
			platform,
			channel: 'povly',
			author,
			color: PLATFORM_COLORS[platform],
			time: '12:0' + (1 + Math.floor(Math.random() * 8)),
			system: false,
			accent: false,
			message_id: null,
			badges: [],
			superchat: null,
			highlights: [],
			segments: [{ type: 'text', text }],
		}, extra || {});
		const emoteSeg = (letter, hue) => ({ type: 'emote', code: letter, url: fakeEmote(letter, hue) });
		applyStyle(style);
		renderMessage(base('twitch', 'ЗрительТвич', 'Привет! Оверлей работает 👋', {
			segments: [{ type: 'text', text: 'Привет! Оверлей работает ' }, emoteSeg('K', 260)],
			badges: [{ kind: 'subscriber', url: fakeEmote('★', 45), title: 'Подписчик (12 мес.)' }],
			highlights: [{ kind: 'first_message', bits: null }],
		}));
		renderMessage(base('kick', 'ОченьДлинныйНикКикСтримера', 'Тест длинного ника и переноса: '
			+ 'сообщение должно читаться и не ломать строку чата вообще никак', {}));
		renderMessage(base('youtube', 'ЮтубСмотритель', 'Смайлы подряд: ', {
			segments: [
				{ type: 'text', text: 'Смайлы подряд: ' },
				emoteSeg('A', 120), emoteSeg('B', 200), emoteSeg('C', 300),
			],
		}));
		renderMessage(base('vk', 'ВкЛайвГость', 'Монохромный режим проверяется выбором в редакторе', {}));
		renderMessage(Object.assign(base('youtube', 'ЩедрыйЗритель', 'Держи суперчат!'), {
			superchat: { amount: '500 ₽', color: 0xFF0033 },
		}));
		renderMessage({ platform: 'twitch', channel: 'povly', author: '', color: null, time: '12:05',
			system: true, accent: false, message_id: null, badges: [], superchat: null,
			highlights: [], segments: [{ type: 'text', text: 'ЗрительТвич оформил подписку (12 мес.)' }] });
		renderMessage(Object.assign(base('twitch', 'ЧитерБитсов', 'Чир на развитие канала!'), {
			highlights: [{ kind: 'cheer', bits: 500 }],
		}));
	}

	// Стиль от родителя-редактора (same-origin iframe): применяется
	// локально, без сохранения — «Сохранить» шлёт POST на сервер (Task 8).
	window.addEventListener('message', (ev) => {
		if (ev.origin !== location.origin) return;
		const data = ev.data || {};
		if (data.type === 'overlay-style' && data.style) applyStyle(data.style);
	});
	// Прямой вызов из editor.js (тот же origin — доступ к contentWindow).
	window.applyOverlayStyle = applyStyle;

	// Старт.
	applyStyle(style);
	if (previewMode) {
		previewMessages();
	} else {
		connect();
	}
})();