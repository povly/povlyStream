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
		demo: true,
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
		Montserrat: "'Montserrat', 'Segoe UI', sans-serif",
		JetBrainsMono: "'JetBrains Mono', 'Fira Code', monospace",
		Unbounded: "'Unbounded', 'Montserrat', sans-serif",
		Nunito: "'Nunito', 'Segoe UI', sans-serif",
		Oswald: "'Oswald', 'Arial Narrow', sans-serif",
	};

	// Google Fonts (дополнение 2026-12-24: «если в системе нет — от
	// гугла»): SystemUi/Arial системные — CDN не трогаем; для остальных
	// лениво вставляем <link> выбранного семейства (веса 400/700).
	const GOOGLE_FONTS = {
		Roboto: 'Roboto:wght@400;700',
		OpenSans: 'Open+Sans:wght@400;700',
		Inter: 'Inter:wght@400;700',
		Montserrat: 'Montserrat:wght@400;700',
		'JetBrains Mono': 'JetBrains+Mono:wght@400;700',
		Unbounded: 'Unbounded:wght@400;700',
		Nunito: 'Nunito:wght@400;700',
		Oswald: 'Oswald:wght@400;700',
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

	// Встроенные палитры (зеркала ThemePalette::builtin_* в models.rs):
	// применяются, когда тема приложения не выбрана — фон превью и
	// цвета текста всегда согласованы (фидбек 2026-12-24: у встроенной
	// светлой был пустой фон и нечитаемый тёмный текст на тёмном).
	const BUILTIN_DARK = {
		background: '#101014',
		foreground: '#f2f2f7',
		muted: 'rgba(255, 255, 255, 0.75)',
		border: 'rgba(255, 255, 255, 0.09)',
		accent: '#9146FF',
	};
	const BUILTIN_LIGHT = {
		background: '#E5E9EF',
		foreground: '#4c4f69',
		muted: '#9a9db2',
		border: '#CCD0DA',
		accent: '#4c4f69',
	};
	const PLATFORM_COLORS = {
		twitch: '#9146FF',
		youtube: '#FF0033',
		kick: '#53FC18',
		vk: '#0077FF',
	goodgame: '#3F5F8F',
	};

	let palette = null; // палитра темы приложения (если выбрана)

	function applyStyle(next, nextPalette) {
		style = Object.assign({}, style, next);
		if (nextPalette !== undefined) palette = nextPalette || null;
		// Палитра всегда есть: встроенная по теме, если тема приложения
		// не выбрана (иначе фон и текст рассинхронизированы).
		palette = palette || (style.theme === 'Light' ? BUILTIN_LIGHT : BUILTIN_DARK);
		const root = document.documentElement.style;
		root.setProperty('--ov-font', FONT_STACKS[style.font_family] || FONT_STACKS.SystemUi);
		root.setProperty('--ov-font-size', style.font_size_px + 'px');
		// Смайлы — фиксированные 28x28 (фидбек 2026-12-24); масштаб в
		// стиле выбирает качество URL провайдера, не размер на экране.
		root.setProperty('--ov-shadow', style.theme === 'Light'
			? '0 2px 3px rgba(255,255,255,0.9)'
			: '0 2px 3px rgba(0,0,0,0.85)');
		// Читабельность: палитра темы приложения приоритетнее, иначе
		// встроенные тёмная/светлая схемы (фидбек «темы как в приложении»).
		root.setProperty('--ov-text', palette.foreground);
		root.setProperty('--ov-muted', palette.muted);
		root.setProperty('--ov-separator', palette.border);
		root.setProperty('--ov-accent', style.accent_mode === 'Monochrome'
			? (style.theme === 'Light' ? '#666' : '#aaa')
			: PLATFORM_COLORS.twitch);
		// Смайлы: масштаб из стиля задаёт размер (2x = 28px) и качество URL.
		const emoteScale = Math.max(1, Math.min(4, Number(style.emote_scale) || 2));
		root.setProperty('--ov-emote-size', (emoteScale * 14) + 'px');
		chatEl.classList.toggle('mono', style.accent_mode === 'Monochrome');
		chatEl.classList.toggle('anim-fade', style.animation === 'Fade');
		chatEl.classList.toggle('dir-bottom-up', style.direction !== 'TopDown');
		chatEl.classList.toggle('dir-top-down', style.direction === 'TopDown');
		// Фон всего чата: задан в стиле — красим (сцена «чистый чат»);
		// пустой + превью — тёмная демо-подложка (В ОТСУТСТВИЕ фона
		// браузер белый, в OBS остаётся прозрачным — preview-only).
		chatEl.style.background = style.chat_bg
			|| (previewMode ? palette.background : 'transparent');
		ensureFont(style.font_family);
		// Перерисовка существующих строк: флаги вида (бейджи/иконки)
		// применяются и к уже показанным сообщениям.
		if (rendered.length) renderAll();
		syncDemo();
	}

	// Пластина: тёмная/светлая с непрозрачностью из стиля (rgb без альфы
	// + отдельная переменная нельзя в одном значении — собираем rgba).
	function hexToRgb(hex) {
		const m = /^#([0-9a-f]{6})$/i.exec(hex || '');
		if (!m) return [136, 136, 136];
		const n = parseInt(m[1], 16);
		return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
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

	// Ник, читаемый на фоне темы (зеркало readable_nick_color):
	// на светлой теме слишком светлые ники затемняются, на тёмной
	// слишком тёмные высветляются. Остальные — как дала платформа.
	function readableColor(hex, baseBg) {
		const [r, g, b] = hexToRgb(hex);
		const lum = 0.299 * r + 0.587 * g + 0.114 * b;
		const baseLum = baseBg ? (() => {
			const [br, bg2, bb] = hexToRgb(baseBg);
			return 0.299 * br + 0.587 * bg2 + 0.114 * bb;
		})() : 40;
		if (baseLum > 120 && lum > 140) {
			return 'rgb(' + Math.round(r * 0.55) + ',' + Math.round(g * 0.55) + ',' + Math.round(b * 0.55) + ')';
		}
		if (baseLum <= 120 && lum < 40) {
			return 'rgb(' + Math.min(255, r + 90) + ',' + Math.min(255, g + 90) + ',' + Math.min(255, b + 90) + ')';
		}
		return hex;
	}

	// Отрендеренные payload'ы: смена стиля перерисовывает их все
	// (переключатели вида — бейджи/иконки — применяются и к живому чату,
	// фидбек 2026-12-24 «отключение иконки платформы не работает»).
	const rendered = [];

	function renderAll() {
		chatEl.replaceChildren();
		for (const payload of rendered) buildRow(payload);
		prune();
	}

	let hiddenBots = 0;
	function renderMessage(payload) {
		// «Не показывать бота» (паритет с настройкой приложения, план C1):
		// та же эвристика — «bot» в нике; системные строки не фильтруем.
		if (style.hide_bots && !payload.system && (payload.author || '').toLowerCase().includes('bot')) {
			hiddenBots++;
			if (hiddenBots === 1 || hiddenBots % 25 === 0) {
				console.debug('[overlay] скрыто сообщений ботов:', hiddenBots);
			}
			return;
		}
		payload._born = payload._born || Date.now();
		rendered.push(payload);
		buildRow(payload);
		prune();
	}

	function buildRow(payload) {
		const highlights = payload.highlights || [];
		const hl = highlights.length ? HIGHLIGHTS[highlights[0].kind] : null;

		// Строка как в приложении: обычная — плоская (без фона), с
		// хайлайтом — обёртка с tint-фоном события (0x2E ≈ 0.18) и
		// полосой 3px слева сплошным цветом (зеркало highlight-вёрстки
		// chat_panel.rs).
		const el = document.createElement('div');
		el.className = 'msg'
			+ (payload.system ? ' system' : '')
			+ (payload.accent ? ' accent' : '')
			+ (payload.superchat ? ' superchat' : '')
			+ (hl ? ' highlighted' : '');
		el.dataset.platform = payload.platform;
		el.dataset.born = payload._born || '';
		if (payload.demo) el.dataset.demo = '1';
		if (payload.message_id) el.dataset.messageId = payload.message_id;
		if (hl) {
			const [r, g, b] = hexToRgb(hl.color);
			el.style.setProperty('--hl', hl.color);
			el.style.setProperty('--hl-bg', 'rgba(' + r + ',' + g + ',' + b + ',0.18)');
		}

		// Контент: шапка над телом (двухстрочная, как в приложении).
		const content = document.createElement('span');
		content.className = 'content';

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
			if (payload.color) author.style.setProperty('--author-color', readableColor(payload.color, palette.background));
			meta.appendChild(author);
		}
		// Время в шапке строки, приглушённое (как в приложении).
		const time = document.createElement('span');
		time.className = 'time';
		time.textContent = payload.time || '';
		meta.appendChild(time);
		content.appendChild(meta);

		const body = document.createElement('span');
		body.className = 'body';
		for (const seg of payload.segments || []) {
			if (seg.type === 'emote') {
				const img = document.createElement('img');
				img.className = 'emote';
				img.src = safeUrl(seg.url);
				img.alt = seg.code || 'emote';
				img.loading = 'eager'; // в кадре OBS ленивые смайлы «догоняют» рывком
				body.appendChild(img);
			} else {
				const span = document.createElement('span');
				span.textContent = seg.text;
				if (seg.mention) span.className = 'mention';
				body.appendChild(span);
			}
		}
		content.appendChild(body);

		// Реплай-цитата над текстом (план C2, как в приложении);
		// клик по ней скроллит к родителю и подсвечивает его.
		if (payload.reply) {
			const r = payload.reply;
			const q = document.createElement('span');
			q.className = 'reply-quote' + (r.deleted ? ' deleted' : (r.parent_id ? ' clickable' : ''));
			q.textContent = r.deleted
				? (r.deleted_label || 'Сообщение удалено')
				: '@' + (r.author || '') + ': ' + (r.text || '');
			if (r.parent_id && !r.deleted) {
				q.addEventListener('click', () => {
					const parent = chatEl.querySelector('[data-message-id="' + CSS.escape(r.parent_id) + '"]');
					if (parent) {
						parent.scrollIntoView({ block: 'center', behavior: 'smooth' });
						parent.classList.add('reply-flash');
						setTimeout(() => parent.classList.remove('reply-flash'), 1600);
					}
				});
			}
			content.insertBefore(q, body);
		}
		el.appendChild(content);

		// Плашки хайлайтов — flex-сосед контента справа сверху
		// (как в приложении: content + chips внутри обёртки строки).
		const chips = document.createElement('span');
		chips.className = 'hl-col';
		for (const h of highlights) {
			const def = HIGHLIGHTS[h.kind];
			if (!def) continue;
			const chip = document.createElement('span');
			chip.className = 'hl';
			// Подпись приходит из локалей приложения (язык приложения);
			// карта — фолбэк для старых payload'ов.
			chip.textContent = h.label || def.label(h.bits);
			chip.style.background = def.color;
			chip.style.color = chipTextColor(def.color);
			chips.appendChild(chip);
		}
		if (chips.children.length) el.appendChild(chips);

		chatEl.appendChild(el);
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

	// Удаление по platform-message-id: и из DOM, и из rendered
	// (перерисовка по смене стиля не воскрешает удалённое).
	function dropById(messageId) {
		if (!messageId) return;
		let removed = 0;
		for (let i = rendered.length - 1; i >= 0; i--) {
			if (rendered[i].message_id === messageId) {
				rendered.splice(i, 1);
				removed++;
			}
		}
		for (const el of [...chatEl.children]) {
			if (el.dataset.messageId === messageId) hideNow(el);
		}
		if (removed) console.debug('[overlay] удалено строк:', removed);
	}

	function hideNow(el) {
		if (el.classList.contains('hiding')) return;
		el.classList.add('hiding');
		el.addEventListener('transitionend', () => el.remove(), { once: true });
		// Страховка: transitionend может не прийти (скрытая вкладка OBS).
		setTimeout(() => el.remove(), 800);
	}

	/* Авто-скрытие — центральный «жнец»: по-элементные таймеры терялись
	   при renderAll (перерисовка пересоздаёт строки без таймеров) —
	   фидбек 2026-12-24 «не сбрасывается сообщение автоматом». */
	setInterval(() => {
		if (style.hide_after_sec == null) return;
		const now = Date.now();
		for (const el of [...chatEl.children]) {
			if (el.dataset.demo === '1') continue; // демо не скрываем
			const born = Number(el.dataset.born || 0);
			if (born && now - born > style.hide_after_sec * 1000) hideNow(el);
		}
	}, 500);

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
				rendered.length = 0;
				demoActive = false;
				applyStyle(push.style || {}, push.palette || null);
				for (const m of push.history || []) renderMessage(m);
				syncDemo();
				break;
			case 'message':
				if (demoActive) dropDemo();
				renderMessage(push.message || {});
				break;
			case 'style':
				applyStyle(push.style || {}, push.palette || null);
				syncDemo();
				break;
			case 'status':
				// v1: статусы не рисуем; кадр игнорируем (карта активных
				// каналов пригодится фильтру в будущих версиях).
				break;
			case 'delete':
				// Удаление модератором (Twitch CLEARMSG, Kick) — строка
				// уходит с экрана, паритет с приложением (план C3).
				dropById(push.message_id);
				break;
			default:
				break;
		}
	}

	// ─── Превью для редактора (?preview=1): без WS, тестовый набор ───
	// Настоящие глобальные бейджи Twitch (CDN static-cdn.jtvnw.net,
	// каждый проверен curl'ом на 200 OK; UUID — общедокументированные
	// глобальные: стример/модератор/VIP/Prime). URL из фикстуры
	// helix-badges.json оказались фейковыми (404) — их не используем.
	const PREVIEW_BADGES = {
		broadcaster: '/badge/broadcaster',
		moderator: '/badge/moderator',
		vip: '/badge/vip',
		prime: '/badge/prime',
	};

	function fakeEmote(letter, hue) {
		const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">'
			+ '<rect width="64" height="64" rx="12" fill="hsl(' + hue + ',70%,55%)"/>'
			+ '<text x="32" y="44" font-size="36" text-anchor="middle">' + letter + '</text>'
			+ '</svg>';
		return 'data:image/svg+xml;utf8,' + encodeURIComponent(svg);
	}

	async function previewMessages() {
		// Реальные смайлы из дискового кеша приложения (запрос 2026-12-24
		// «почитай что есть в кеша»); кеш пуст или сервер недоступен —
		// квадратики-заглушки.
		const emotes = await fetch('/api/preview-emotes')
			.then((r) => (r.ok ? r.json() : { emotes: [] }))
			.then((j) => j.emotes || [])
			.catch(() => []);
		// Настоящие коды — чтобы ховер показывал их как в живом чате.
		const EMOTE_CODES = ['Kappa', 'PogChamp', 'LUL', 'KEKW', 'Pog'];
		const emoteSeg = (i) => ({
			type: 'emote',
			code: EMOTE_CODES[i % EMOTE_CODES.length],
			url: emotes.length
				? emotes[i % emotes.length]
				: fakeEmote(['K', 'A', 'B', 'C'][i % 4], 120 + i * 60),
		});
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
		applyStyle(style);
		renderMessage(base('twitch', 'ЗрительТвич', 'Привет! Оверлей работает 👋', {
			segments: [{ type: 'text', text: 'Привет! Оверлей работает ' }, emoteSeg(0), emoteSeg(1)],
			badges: [
				{ kind: 'moderator', url: PREVIEW_BADGES.moderator, title: 'Модератор' },
				{ kind: 'vip', url: PREVIEW_BADGES.vip, title: 'VIP' },
				{ kind: 'prime', url: PREVIEW_BADGES.prime, title: 'Twitch Prime' },
			],
			highlights: [{ kind: 'first_message', bits: null }],
		}));
		renderMessage(base('kick', 'ОченьДлинныйНикКикСтримера', 'Тест длинного ника и переноса: '
			+ 'сообщение должно читаться и не ломать строку чата вообще никак', {}));
		renderMessage(base('youtube', 'ЮтубСмотритель', 'Смайлы подряд: ', {
			segments: [
				{ type: 'text', text: 'Смайлы подряд: ' },
				emoteSeg(2), emoteSeg(3), emoteSeg(4),
			],
		}));
		renderMessage(base('vk', 'ВкЛайвГость', 'Монохромный режим проверяется выбором в редакторе', { message_id: 'demo-vk-mono' }));
		renderMessage(base('vk', 'ОтвечаЮщий', 'А это ответ — клик по цитате скроллит к родителю и подсвечивает его', {
			message_id: 'demo-vk-reply',
			reply: { author: 'ВкЛайвГость', text: 'Монохромный режим проверяется выбором в редакторе', deleted: false, parent_id: 'demo-vk-mono' },
		}));
		renderMessage(base('twitch', 'ЦитатаУдалена', 'обычное сообщение', {
			reply: { author: 'КтоТоТам', text: '', deleted: true, deleted_label: 'Сообщение удалено' },
		}));
		renderMessage(Object.assign(base('youtube', 'ЩедрыйЗритель', 'Держи суперчат!'), {
			superchat: { amount: '500 ₽', color: 0xFF0033 },
		}));
		renderMessage({ platform: 'twitch', channel: 'povly', author: '', color: null, time: '12:05',
			system: true, accent: false, message_id: null, badges: [], superchat: null,
			highlights: [], segments: [{ type: 'text', text: 'ЗрительТвич оформил подписку (12 мес.)' }] });
		renderMessage(Object.assign(base('twitch', 'ЧитерБитсов', 'Чир на развитие канала!'), {
			badges: [{ kind: 'broadcaster', url: PREVIEW_BADGES.broadcaster, title: 'Стример (владелец канала)' }],
			highlights: [{ kind: 'cheer', bits: 500 }],
		}));
	}


	// ─── Демо-набор, пока реальных сообщений нет (фидбек 2026-12-24:
	// «в OBS пусто — демо галочку»). Первое реальное сообщение
	// вытесняет демо-строки; галочка в редакторе управляет флагом. ───
	let demoActive = false;
	function hasReal() {
		return rendered.some((p) => !p.demo);
	}
	function demoPayloads() {
		const emote = (i) => ({
			type: 'emote',
			code: ['Kappa', 'LUL'][i],
			url: fakeEmote(['K', 'L'][i], 200 + i * 80),
		});
		return [
			{ platform: 'twitch', channel: 'demo', author: 'ДемоЗритель', color: PLATFORM_COLORS.twitch,
				time: '12:00', system: false, accent: false, message_id: 'demo-1', badges: [],
				superchat: null, highlights: [], demo: true,
				segments: [{ type: 'text', text: 'Привет! Это демо — подключи чат и оно оживёт ' }, emote(0)] },
			{ platform: 'kick', channel: 'demo', author: 'ДемоМодератор', color: PLATFORM_COLORS.kick,
				time: '12:01', system: false, accent: false, message_id: 'demo-2',
				badges: [{ kind: 'moderator', url: '/badge/moderator', title: 'Модератор' }],
				superchat: null, highlights: [], demo: true,
				segments: [{ type: 'text', text: 'Тут будут настоящие сообщения зрителей' }, emote(1)] },
			{ platform: 'youtube', channel: 'demo', author: '', color: null,
				time: '12:02', system: true, accent: false, message_id: null, badges: [],
				superchat: null, highlights: [], demo: true,
				segments: [{ type: 'text', text: '⚙ Демо-режим: настрой стиль в редакторе' }] },
		];
	}
	// Демо вычищается и из DOM, и из rendered: иначе следующая
	// перерисовка (Style-push) воскресила бы демо-строки (баг 2026-12-24:
	// «выключил галочку — обновляется, но не скрывает демо»).
	function dropDemo() {
		for (const el of [...chatEl.children]) {
			if (el.dataset.demo === '1') el.remove();
		}
		for (let i = rendered.length - 1; i >= 0; i--) {
			if (rendered[i].demo) rendered.splice(i, 1);
		}
		demoActive = false;
	}
	function syncDemo() {
		if (previewMode) return; // в превью редактора — свой тестовый набор
		const demoOn = style.demo !== false;
		if (!demoOn || hasReal()) {
			if (demoActive) dropDemo();
			return;
		}
		if (demoActive) return;
		demoActive = true;
		for (const p of demoPayloads()) renderMessage(p);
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