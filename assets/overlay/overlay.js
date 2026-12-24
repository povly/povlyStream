(() => {
  "use strict";
  const chatEl = document.getElementById("chat");
  const params = new URLSearchParams(location.search);
  const previewMode = params.get("preview") === "1";
  const wsUrl = (location.protocol === "https:" ? "wss://" : "ws://") + location.host + "/ws";
  let style = {
    font_family: "SystemUi",
    font_size_px: 14,
    theme: "Dark",
    accent_mode: "Platform",
    message_bg_opacity: 0.7,
    direction: "BottomUp",
    max_visible: 50,
    hide_after_sec: null,
    emote_scale: 2,
    show_platform_badges: true,
    demo: true,
    animation: "Fade",
    chat_bg: ""
  };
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
    Oswald: "'Oswald', 'Arial Narrow', sans-serif"
  };
  const GOOGLE_FONTS = {
    Roboto: "Roboto:wght@400;700",
    OpenSans: "Open+Sans:wght@400;700",
    Inter: "Inter:wght@400;700",
    Montserrat: "Montserrat:wght@400;700",
    "JetBrains Mono": "JetBrains+Mono:wght@400;700",
    Unbounded: "Unbounded:wght@400;700",
    Nunito: "Nunito:wght@400;700",
    Oswald: "Oswald:wght@400;700"
  };
  const loadedFonts = /* @__PURE__ */ new Set();
  function ensureFont(family) {
    const spec = GOOGLE_FONTS[family];
    if (!spec || loadedFonts.has(family)) return;
    loadedFonts.add(family);
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = "https://fonts.googleapis.com/css2?family=" + spec + "&display=swap";
    document.head.appendChild(link);
  }
  const BUILTIN_DARK = {
    background: "#101014",
    foreground: "#f2f2f7",
    muted: "rgba(255, 255, 255, 0.75)",
    border: "rgba(255, 255, 255, 0.09)",
    accent: "#9146FF"
  };
  const BUILTIN_LIGHT = {
    background: "#E5E9EF",
    foreground: "#4c4f69",
    muted: "#9a9db2",
    border: "#CCD0DA",
    accent: "#4c4f69"
  };
  const PLATFORM_COLORS = {
    twitch: "#9146FF",
    youtube: "#FF0033",
    kick: "#53FC18",
    vk: "#0077FF"
  };
  let palette = null;
  function applyStyle(next, nextPalette) {
    style = Object.assign({}, style, next);
    if (nextPalette !== void 0) palette = nextPalette || null;
    palette = palette || (style.theme === "Light" ? BUILTIN_LIGHT : BUILTIN_DARK);
    const root = document.documentElement.style;
    root.setProperty("--ov-font", FONT_STACKS[style.font_family] || FONT_STACKS.SystemUi);
    root.setProperty("--ov-font-size", style.font_size_px + "px");
    root.setProperty("--ov-shadow", style.theme === "Light" ? "0 2px 3px rgba(255,255,255,0.9)" : "0 2px 3px rgba(0,0,0,0.85)");
    root.setProperty("--ov-text", palette.foreground);
    root.setProperty("--ov-muted", palette.muted);
    root.setProperty("--ov-separator", palette.border);
    root.setProperty("--ov-accent", style.accent_mode === "Monochrome" ? style.theme === "Light" ? "#666" : "#aaa" : PLATFORM_COLORS.twitch);
    const emoteScale = Math.max(1, Math.min(4, Number(style.emote_scale) || 2));
    root.setProperty("--ov-emote-size", emoteScale * 14 + "px");
    chatEl.classList.toggle("mono", style.accent_mode === "Monochrome");
    chatEl.classList.toggle("anim-fade", style.animation === "Fade");
    chatEl.classList.toggle("dir-bottom-up", style.direction !== "TopDown");
    chatEl.classList.toggle("dir-top-down", style.direction === "TopDown");
    chatEl.style.background = style.chat_bg || (previewMode ? palette.background : "transparent");
    ensureFont(style.font_family);
    if (rendered.length) renderAll();
    syncDemo();
  }
  function hexToRgb(hex) {
    const m = /^#([0-9a-f]{6})$/i.exec(hex || "");
    if (!m) return [136, 136, 136];
    const n = parseInt(m[1], 16);
    return [n >> 16 & 255, n >> 8 & 255, n & 255];
  }
  function safeUrl(url) {
    return typeof url === "string" && (/^https:\/\//.test(url) || /^\/[^/]/.test(url) || /^data:image\//.test(url)) ? url : "";
  }
  const HIGHLIGHTS = {
    first_message: { label: () => "\u041F\u0435\u0440\u0432\u043E\u0435 \u0441\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u0435", color: "#F59E0B" },
    returning_chatter: { label: () => "\u0412\u043E\u0437\u0432\u0440\u0430\u0449\u0430\u0435\u0442\u0441\u044F", color: "#8B5CF6" },
    cheer: { label: (bits) => "Cheer " + (bits || 0), color: "#9146FF" },
    reward: { label: () => "\u041D\u0430\u0433\u0440\u0430\u0434\u0430", color: "#9146FF" }
  };
  function chipTextColor(hex) {
    const [r, g, b] = hexToRgb(hex);
    return 0.299 * r + 0.587 * g + 0.114 * b > 150 ? "#1a1a1f" : "#ffffff";
  }
  function readableColor(hex, baseBg) {
    const [r, g, b] = hexToRgb(hex);
    const lum = 0.299 * r + 0.587 * g + 0.114 * b;
    const baseLum = baseBg ? (() => {
      const [br, bg2, bb] = hexToRgb(baseBg);
      return 0.299 * br + 0.587 * bg2 + 0.114 * bb;
    })() : 40;
    if (baseLum > 120 && lum > 140) {
      return "rgb(" + Math.round(r * 0.55) + "," + Math.round(g * 0.55) + "," + Math.round(b * 0.55) + ")";
    }
    if (baseLum <= 120 && lum < 40) {
      return "rgb(" + Math.min(255, r + 90) + "," + Math.min(255, g + 90) + "," + Math.min(255, b + 90) + ")";
    }
    return hex;
  }
  const rendered = [];
  function renderAll() {
    chatEl.replaceChildren();
    for (const payload of rendered) buildRow(payload);
    prune();
  }
  function renderMessage(payload) {
    payload._born = payload._born || Date.now();
    rendered.push(payload);
    buildRow(payload);
    prune();
  }
  function buildRow(payload) {
    const highlights = payload.highlights || [];
    const hl = highlights.length ? HIGHLIGHTS[highlights[0].kind] : null;
    const el = document.createElement("div");
    el.className = "msg" + (payload.system ? " system" : "") + (payload.accent ? " accent" : "") + (payload.superchat ? " superchat" : "") + (hl ? " highlighted" : "");
    el.dataset.platform = payload.platform;
    el.dataset.born = payload._born || "";
    if (payload.demo) el.dataset.demo = "1";
    if (payload.message_id) el.dataset.messageId = payload.message_id;
    if (hl) {
      const [r, g, b] = hexToRgb(hl.color);
      el.style.setProperty("--hl", hl.color);
      el.style.setProperty("--hl-bg", "rgba(" + r + "," + g + "," + b + ",0.18)");
    }
    const content = document.createElement("span");
    content.className = "content";
    const meta = document.createElement("span");
    meta.className = "meta";
    if (style.show_platform_badges && !payload.system) {
      const plat = document.createElement("span");
      plat.className = "plat";
      const iconUrl = safeUrl("/assets/icons/platform/" + payload.platform + ".svg");
      plat.style.webkitMaskImage = 'url("' + iconUrl + '")';
      plat.style.maskImage = 'url("' + iconUrl + '")';
      meta.appendChild(plat);
    }
    if (payload.superchat) {
      const chip = document.createElement("span");
      chip.className = "superchip";
      chip.textContent = payload.superchat.amount;
      chip.style.background = "rgb(" + (payload.superchat.color >> 16 & 255) + "," + (payload.superchat.color >> 8 & 255) + "," + (payload.superchat.color & 255) + ")";
      meta.appendChild(chip);
    }
    for (const b of payload.badges || []) {
      if (!safeUrl(b.url)) continue;
      const img = document.createElement("img");
      img.src = b.url;
      img.alt = b.title || b.kind;
      img.title = b.title || b.kind;
      meta.appendChild(img);
    }
    if (payload.author) {
      const author = document.createElement("span");
      author.className = "author";
      author.textContent = payload.author;
      if (payload.color) author.style.setProperty("--author-color", readableColor(payload.color, palette.background));
      meta.appendChild(author);
    }
    const time = document.createElement("span");
    time.className = "time";
    time.textContent = payload.time || "";
    meta.appendChild(time);
    content.appendChild(meta);
    const body = document.createElement("span");
    body.className = "body";
    for (const seg of payload.segments || []) {
      if (seg.type === "emote") {
        const img = document.createElement("img");
        img.className = "emote";
        img.src = safeUrl(seg.url);
        img.alt = seg.code || "emote";
        img.loading = "eager";
        body.appendChild(img);
      } else {
        const span = document.createElement("span");
        span.textContent = seg.text;
        body.appendChild(span);
      }
    }
    content.appendChild(body);
    el.appendChild(content);
    const chips = document.createElement("span");
    chips.className = "hl-col";
    for (const h of highlights) {
      const def = HIGHLIGHTS[h.kind];
      if (!def) continue;
      const chip = document.createElement("span");
      chip.className = "hl";
      chip.textContent = h.label || def.label(h.bits);
      chip.style.background = def.color;
      chip.style.color = chipTextColor(def.color);
      chips.appendChild(chip);
    }
    if (chips.children.length) el.appendChild(chips);
    chatEl.appendChild(el);
  }
  function prune() {
    const live = [...chatEl.children].filter((el) => !el.classList.contains("hiding"));
    while (live.length > style.max_visible) {
      const oldest = live.shift();
      hideNow(oldest);
    }
  }
  function hideNow(el) {
    if (el.classList.contains("hiding")) return;
    el.classList.add("hiding");
    el.addEventListener("transitionend", () => el.remove(), { once: true });
    setTimeout(() => el.remove(), 800);
  }
  setInterval(() => {
    if (style.hide_after_sec == null) return;
    const now = Date.now();
    for (const el of [...chatEl.children]) {
      if (el.dataset.demo === "1") continue;
      const born = Number(el.dataset.born || 0);
      if (born && now - born > style.hide_after_sec * 1e3) hideNow(el);
    }
  }, 500);
  let ws = null;
  let reconnectDelay = 1e3;
  function connect() {
    ws = new WebSocket(wsUrl);
    ws.onopen = () => {
      reconnectDelay = 1e3;
    };
    ws.onmessage = (ev) => {
      let data;
      try {
        data = JSON.parse(ev.data);
      } catch {
        return;
      }
      handlePush(data);
    };
    ws.onclose = () => {
      setTimeout(connect, reconnectDelay);
      reconnectDelay = Math.min(reconnectDelay * 2, 3e4);
    };
    ws.onerror = () => ws.close();
  }
  function handlePush(push) {
    switch (push.type) {
      case "init":
        chatEl.replaceChildren();
        rendered.length = 0;
        demoActive = false;
        applyStyle(push.style || {}, push.palette || null);
        for (const m of push.history || []) renderMessage(m);
        syncDemo();
        break;
      case "message":
        if (demoActive) dropDemo();
        renderMessage(push.message || {});
        break;
      case "style":
        applyStyle(push.style || {}, push.palette || null);
        syncDemo();
        break;
      case "status":
        break;
      default:
        break;
    }
  }
  const PREVIEW_BADGES = {
    broadcaster: "/badge/broadcaster",
    moderator: "/badge/moderator",
    vip: "/badge/vip",
    prime: "/badge/prime"
  };
  function fakeEmote(letter, hue) {
    const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" rx="12" fill="hsl(' + hue + ',70%,55%)"/><text x="32" y="44" font-size="36" text-anchor="middle">' + letter + "</text></svg>";
    return "data:image/svg+xml;utf8," + encodeURIComponent(svg);
  }
  async function previewMessages() {
    const emotes = await fetch("/api/preview-emotes").then((r) => r.ok ? r.json() : { emotes: [] }).then((j) => j.emotes || []).catch(() => []);
    const EMOTE_CODES = ["Kappa", "PogChamp", "LUL", "KEKW", "Pog"];
    const emoteSeg = (i) => ({
      type: "emote",
      code: EMOTE_CODES[i % EMOTE_CODES.length],
      url: emotes.length ? emotes[i % emotes.length] : fakeEmote(["K", "A", "B", "C"][i % 4], 120 + i * 60)
    });
    const base = (platform, author, text, extra) => Object.assign({
      platform,
      channel: "povly",
      author,
      color: PLATFORM_COLORS[platform],
      time: "12:0" + (1 + Math.floor(Math.random() * 8)),
      system: false,
      accent: false,
      message_id: null,
      badges: [],
      superchat: null,
      highlights: [],
      segments: [{ type: "text", text }]
    }, extra || {});
    applyStyle(style);
    renderMessage(base("twitch", "\u0417\u0440\u0438\u0442\u0435\u043B\u044C\u0422\u0432\u0438\u0447", "\u041F\u0440\u0438\u0432\u0435\u0442! \u041E\u0432\u0435\u0440\u043B\u0435\u0439 \u0440\u0430\u0431\u043E\u0442\u0430\u0435\u0442 \u{1F44B}", {
      segments: [{ type: "text", text: "\u041F\u0440\u0438\u0432\u0435\u0442! \u041E\u0432\u0435\u0440\u043B\u0435\u0439 \u0440\u0430\u0431\u043E\u0442\u0430\u0435\u0442 " }, emoteSeg(0), emoteSeg(1)],
      badges: [
        { kind: "moderator", url: PREVIEW_BADGES.moderator, title: "\u041C\u043E\u0434\u0435\u0440\u0430\u0442\u043E\u0440" },
        { kind: "vip", url: PREVIEW_BADGES.vip, title: "VIP" },
        { kind: "prime", url: PREVIEW_BADGES.prime, title: "Twitch Prime" }
      ],
      highlights: [{ kind: "first_message", bits: null }]
    }));
    renderMessage(base("kick", "\u041E\u0447\u0435\u043D\u044C\u0414\u043B\u0438\u043D\u043D\u044B\u0439\u041D\u0438\u043A\u041A\u0438\u043A\u0421\u0442\u0440\u0438\u043C\u0435\u0440\u0430", "\u0422\u0435\u0441\u0442 \u0434\u043B\u0438\u043D\u043D\u043E\u0433\u043E \u043D\u0438\u043A\u0430 \u0438 \u043F\u0435\u0440\u0435\u043D\u043E\u0441\u0430: \u0441\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u0435 \u0434\u043E\u043B\u0436\u043D\u043E \u0447\u0438\u0442\u0430\u0442\u044C\u0441\u044F \u0438 \u043D\u0435 \u043B\u043E\u043C\u0430\u0442\u044C \u0441\u0442\u0440\u043E\u043A\u0443 \u0447\u0430\u0442\u0430 \u0432\u043E\u043E\u0431\u0449\u0435 \u043D\u0438\u043A\u0430\u043A", {}));
    renderMessage(base("youtube", "\u042E\u0442\u0443\u0431\u0421\u043C\u043E\u0442\u0440\u0438\u0442\u0435\u043B\u044C", "\u0421\u043C\u0430\u0439\u043B\u044B \u043F\u043E\u0434\u0440\u044F\u0434: ", {
      segments: [
        { type: "text", text: "\u0421\u043C\u0430\u0439\u043B\u044B \u043F\u043E\u0434\u0440\u044F\u0434: " },
        emoteSeg(2),
        emoteSeg(3),
        emoteSeg(4)
      ]
    }));
    renderMessage(base("vk", "\u0412\u043A\u041B\u0430\u0439\u0432\u0413\u043E\u0441\u0442\u044C", "\u041C\u043E\u043D\u043E\u0445\u0440\u043E\u043C\u043D\u044B\u0439 \u0440\u0435\u0436\u0438\u043C \u043F\u0440\u043E\u0432\u0435\u0440\u044F\u0435\u0442\u0441\u044F \u0432\u044B\u0431\u043E\u0440\u043E\u043C \u0432 \u0440\u0435\u0434\u0430\u043A\u0442\u043E\u0440\u0435", {}));
    renderMessage(Object.assign(base("youtube", "\u0429\u0435\u0434\u0440\u044B\u0439\u0417\u0440\u0438\u0442\u0435\u043B\u044C", "\u0414\u0435\u0440\u0436\u0438 \u0441\u0443\u043F\u0435\u0440\u0447\u0430\u0442!"), {
      superchat: { amount: "500 \u20BD", color: 16711731 }
    }));
    renderMessage({
      platform: "twitch",
      channel: "povly",
      author: "",
      color: null,
      time: "12:05",
      system: true,
      accent: false,
      message_id: null,
      badges: [],
      superchat: null,
      highlights: [],
      segments: [{ type: "text", text: "\u0417\u0440\u0438\u0442\u0435\u043B\u044C\u0422\u0432\u0438\u0447 \u043E\u0444\u043E\u0440\u043C\u0438\u043B \u043F\u043E\u0434\u043F\u0438\u0441\u043A\u0443 (12 \u043C\u0435\u0441.)" }]
    });
    renderMessage(Object.assign(base("twitch", "\u0427\u0438\u0442\u0435\u0440\u0411\u0438\u0442\u0441\u043E\u0432", "\u0427\u0438\u0440 \u043D\u0430 \u0440\u0430\u0437\u0432\u0438\u0442\u0438\u0435 \u043A\u0430\u043D\u0430\u043B\u0430!"), {
      badges: [{ kind: "broadcaster", url: PREVIEW_BADGES.broadcaster, title: "\u0421\u0442\u0440\u0438\u043C\u0435\u0440 (\u0432\u043B\u0430\u0434\u0435\u043B\u0435\u0446 \u043A\u0430\u043D\u0430\u043B\u0430)" }],
      highlights: [{ kind: "cheer", bits: 500 }]
    }));
  }
  let demoActive = false;
  function hasReal() {
    return rendered.some((p) => !p.demo);
  }
  function demoPayloads() {
    const emote = (i) => ({
      type: "emote",
      code: ["Kappa", "LUL"][i],
      url: fakeEmote(["K", "L"][i], 200 + i * 80)
    });
    return [
      {
        platform: "twitch",
        channel: "demo",
        author: "\u0414\u0435\u043C\u043E\u0417\u0440\u0438\u0442\u0435\u043B\u044C",
        color: PLATFORM_COLORS.twitch,
        time: "12:00",
        system: false,
        accent: false,
        message_id: "demo-1",
        badges: [],
        superchat: null,
        highlights: [],
        demo: true,
        segments: [{ type: "text", text: "\u041F\u0440\u0438\u0432\u0435\u0442! \u042D\u0442\u043E \u0434\u0435\u043C\u043E \u2014 \u043F\u043E\u0434\u043A\u043B\u044E\u0447\u0438 \u0447\u0430\u0442 \u0438 \u043E\u043D\u043E \u043E\u0436\u0438\u0432\u0451\u0442 " }, emote(0)]
      },
      {
        platform: "kick",
        channel: "demo",
        author: "\u0414\u0435\u043C\u043E\u041C\u043E\u0434\u0435\u0440\u0430\u0442\u043E\u0440",
        color: PLATFORM_COLORS.kick,
        time: "12:01",
        system: false,
        accent: false,
        message_id: "demo-2",
        badges: [{ kind: "moderator", url: "/badge/moderator", title: "\u041C\u043E\u0434\u0435\u0440\u0430\u0442\u043E\u0440" }],
        superchat: null,
        highlights: [],
        demo: true,
        segments: [{ type: "text", text: "\u0422\u0443\u0442 \u0431\u0443\u0434\u0443\u0442 \u043D\u0430\u0441\u0442\u043E\u044F\u0449\u0438\u0435 \u0441\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u044F \u0437\u0440\u0438\u0442\u0435\u043B\u0435\u0439" }, emote(1)]
      },
      {
        platform: "youtube",
        channel: "demo",
        author: "",
        color: null,
        time: "12:02",
        system: true,
        accent: false,
        message_id: null,
        badges: [],
        superchat: null,
        highlights: [],
        demo: true,
        segments: [{ type: "text", text: "\u2699 \u0414\u0435\u043C\u043E-\u0440\u0435\u0436\u0438\u043C: \u043D\u0430\u0441\u0442\u0440\u043E\u0439 \u0441\u0442\u0438\u043B\u044C \u0432 \u0440\u0435\u0434\u0430\u043A\u0442\u043E\u0440\u0435" }]
      }
    ];
  }
  function dropDemo() {
    for (const el of [...chatEl.children]) {
      if (el.dataset.demo === "1") el.remove();
    }
    for (let i = rendered.length - 1; i >= 0; i--) {
      if (rendered[i].demo) rendered.splice(i, 1);
    }
    demoActive = false;
  }
  function syncDemo() {
    if (previewMode) return;
    const demoOn = style.demo !== false;
    if (!demoOn || hasReal()) {
      if (demoActive) dropDemo();
      return;
    }
    if (demoActive) return;
    demoActive = true;
    for (const p of demoPayloads()) renderMessage(p);
  }
  window.addEventListener("message", (ev) => {
    if (ev.origin !== location.origin) return;
    const data = ev.data || {};
    if (data.type === "overlay-style" && data.style) applyStyle(data.style);
  });
  window.applyOverlayStyle = applyStyle;
  applyStyle(style);
  if (previewMode) {
    previewMessages();
  } else {
    connect();
  }
})();
