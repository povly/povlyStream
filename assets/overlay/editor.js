(() => {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const iframe = $("preview");
  let prefs = { port: 8791, server_enabled: true, style: {} };
  let presets = [];
  let flashTimer = null;
  let appTheme = "";
  let palette = null;
  let lang = localStorage.getItem("overlay-editor-lang") || "ru";
  const I18N = {
    ru: {
      title: "\u0440\u0435\u0434\u0430\u043A\u0442\u043E\u0440 \u043E\u0432\u0435\u0440\u043B\u0435\u044F",
      save: "\u0421\u043E\u0445\u0440\u0430\u043D\u0438\u0442\u044C",
      "g.preset": "\u041F\u0440\u0435\u0441\u0435\u0442",
      "g.text": "\u0422\u0435\u043A\u0441\u0442",
      "g.scheme": "\u0421\u0445\u0435\u043C\u0430",
      "g.chatbg": "\u0424\u043E\u043D \u0447\u0430\u0442\u0430",
      "g.messages": "\u0421\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u044F",
      "g.emotes": "\u0421\u043C\u0430\u0439\u043B\u044B \u0438 \u0431\u0435\u0439\u0434\u0436\u0438",
      "g.animation": "\u0410\u043D\u0438\u043C\u0430\u0446\u0438\u044F",
      font: "\u0428\u0440\u0438\u0444\u0442",
      size: "\u0420\u0430\u0437\u043C\u0435\u0440",
      theme: "\u0422\u0435\u043C\u0430",
      accents: "\u0410\u043A\u0446\u0435\u043D\u0442\u044B",
      "acc.platform": "\u0426\u0432\u0435\u0442\u0430 \u043F\u043B\u0430\u0442\u0444\u043E\u0440\u043C",
      "acc.mono": "\u041C\u043E\u043D\u043E\u0445\u0440\u043E\u043C",
      transparent: "\u041F\u0440\u043E\u0437\u0440\u0430\u0447\u043D\u044B\u0439 (\u043F\u043E\u0432\u0435\u0440\u0445 \u0441\u0446\u0435\u043D\u044B)",
      color: "\u0426\u0432\u0435\u0442",
      order: "\u041F\u043E\u0440\u044F\u0434\u043E\u043A",
      "ord.bottom": "\u0421\u043D\u0438\u0437\u0443 \u0432\u0432\u0435\u0440\u0445",
      "ord.top": "\u0421\u0432\u0435\u0440\u0445\u0443 \u0432\u043D\u0438\u0437",
      maxVisible: "\u041B\u0438\u043C\u0438\u0442 \u0432\u0438\u0434\u0438\u043C\u044B\u0445",
      hide: "\u0421\u043A\u0440\u044B\u0432\u0430\u0442\u044C \u0441\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u044F \u0447\u0435\u0440\u0435\u0437",
      sec: "\u0441\u0435\u043A",
      emoteScale: "\u041C\u0430\u0441\u0448\u0442\u0430\u0431 \u0441\u043C\u0430\u0439\u043B\u043E\u0432",
      platIcons: "\u0418\u043A\u043E\u043D\u043A\u0438 \u043F\u043B\u0430\u0442\u0444\u043E\u0440\u043C",
      demo: "\u0414\u0435\u043C\u043E-\u0441\u043E\u043E\u0431\u0449\u0435\u043D\u0438\u044F (\u043F\u043E\u043A\u0430 \u0447\u0430\u0442 \u043D\u0435 \u043F\u043E\u0434\u043A\u043B\u044E\u0447\u0451\u043D)",
      appearance: "\u041F\u043E\u044F\u0432\u043B\u0435\u043D\u0438\u0435",
      "anim.fade": "\u041F\u043B\u0430\u0432\u043D\u043E (fade)",
      "anim.none": "\u0411\u0435\u0437 \u0430\u043D\u0438\u043C\u0430\u0446\u0438\u0438",
      "theme.dark": "\u0422\u0451\u043C\u043D\u0430\u044F (\u0432\u0441\u0442\u0440\u043E\u0435\u043D\u043D\u0430\u044F)",
      "theme.light": "\u0421\u0432\u0435\u0442\u043B\u0430\u044F (\u0432\u0441\u0442\u0440\u043E\u0435\u043D\u043D\u0430\u044F)",
      "theme.group": "\u0422\u0435\u043C\u044B \u043F\u0440\u0438\u043B\u043E\u0436\u0435\u043D\u0438\u044F",
      saved: "\u0421\u043E\u0445\u0440\u0430\u043D\u0435\u043D\u043E \u2014 \u043E\u0432\u0435\u0440\u043B\u0435\u0439 \u0432 OBS \u043E\u0431\u043D\u043E\u0432\u0438\u043B\u0441\u044F \u2713",
      saveErr: "\u0421\u0435\u0440\u0432\u0435\u0440 \u043E\u0442\u043A\u043B\u043E\u043D\u0438\u043B \u043A\u043E\u043D\u0444\u0438\u0433",
      presetApplied: "\u043F\u0440\u0438\u043C\u0435\u043D\u0451\u043D \u2014 \u043D\u0435 \u0437\u0430\u0431\u0443\u0434\u044C \u0421\u043E\u0445\u0440\u0430\u043D\u0438\u0442\u044C",
      presetSaved: "\u041F\u0440\u0435\u0441\u0435\u0442 \u0441\u043E\u0445\u0440\u0430\u043D\u0451\u043D",
      presetErr: "\u0421\u0435\u0440\u0432\u0435\u0440 \u043E\u0442\u043A\u043B\u043E\u043D\u0438\u043B \u043F\u0440\u0435\u0441\u0435\u0442",
      themeNotFound: "\u0422\u0435\u043C\u0430 \u043D\u0435 \u043D\u0430\u0448\u043B\u0430\u0441\u044C \u2014 \u0432\u0441\u0442\u0440\u043E\u0435\u043D\u043D\u0430\u044F \u0441\u0445\u0435\u043C\u0430"
    },
    en: {
      title: "overlay editor",
      save: "Save",
      "g.preset": "Preset",
      "g.text": "Text",
      "g.scheme": "Scheme",
      "g.chatbg": "Chat background",
      "g.messages": "Messages",
      "g.emotes": "Emotes & badges",
      "g.animation": "Animation",
      font: "Font",
      size: "Size",
      theme: "Theme",
      accents: "Accents",
      "acc.platform": "Platform colors",
      "acc.mono": "Monochrome",
      transparent: "Transparent (over the scene)",
      color: "Color",
      order: "Order",
      "ord.bottom": "Bottom up",
      "ord.top": "Top down",
      maxVisible: "Visible limit",
      hide: "Hide messages after",
      sec: "sec",
      emoteScale: "Emote scale",
      platIcons: "Platform icons",
      demo: "Demo messages (until real chat)",
      appearance: "Appearance",
      "anim.fade": "Smooth (fade)",
      "anim.none": "No animation",
      "theme.dark": "Dark (built-in)",
      "theme.light": "Light (built-in)",
      "theme.group": "App themes",
      saved: "Saved \u2014 the OBS overlay has updated \u2713",
      saveErr: "Server rejected the config",
      presetApplied: "applied \u2014 remember to Save",
      presetSaved: "Preset saved",
      presetErr: "Server rejected the preset",
      themeNotFound: "Theme not found \u2014 built-in scheme"
    }
  };
  const t = (key) => I18N[lang] && I18N[lang][key] || I18N.ru[key] || key;
  function applyI18n() {
    document.documentElement.lang = lang;
    document.title = "povly-stream \u2014 " + t("title");
    for (const el of document.querySelectorAll("[data-i18n]")) {
      el.textContent = t(el.dataset.i18n);
    }
    const presetSave = $("preset-save");
    if (presetSave) presetSave.title = t("presetSaved");
  }
  function say(msg, kind) {
    const toast = document.createElement("div");
    toast.className = "toast" + (kind === "err" ? " err" : "");
    toast.textContent = msg;
    $("toast-box").appendChild(toast);
    setTimeout(() => toast.classList.add("out"), 2300);
    setTimeout(() => toast.remove(), 2650);
  }
  const FIELDS = [
    ["font_family", "font_family", "value"],
    ["font_size_px", "font_size_px", "num"],
    ["theme", "theme", "value"],
    ["accent_mode", "accent_mode", "value"],
    ["direction", "direction", "value"],
    ["max_visible", "max_visible", "num"],
    ["emote_scale", "emote_scale", "num"]
  ];
  function readStyle() {
    const style = {};
    for (const [id, key, kind] of FIELDS) {
      const el = $(id);
      style[key] = kind === "num" ? Number(el.value) || 0 : el.value;
    }
    style.show_platform_badges = $("show_platform_badges").checked;
    style.demo = $("demo_messages").checked;
    style.animation = $("animation").value;
    style.hide_after_sec = $("hide_enabled").checked ? Number($("hide_after_sec").value) || null : null;
    style.chat_bg = $("chat_bg_transparent").checked ? "" : $("chat_bg").value;
    const themeValue = $("theme").value;
    if (themeValue === "Dark" || themeValue === "Light") {
      style.theme = themeValue;
      style.app_theme = "";
    } else {
      style.theme = "Dark";
      style.app_theme = themeValue;
    }
    return style;
  }
  function writeStyle(style) {
    appTheme = style.app_theme || "";
    palette = null;
    for (const [id, key, kind] of FIELDS) {
      const v = style[key];
      $(id).value = kind === "num" ? Number(v) : v == null ? "" : v;
    }
    $("emote_scale").value = String(Number(style.emote_scale) || 2);
    $("show_platform_badges").checked = !!style.show_platform_badges;
    $("demo_messages").checked = style.demo !== false;
    $("animation").value = style.animation || "Fade";
    const hide = style.hide_after_sec != null;
    $("hide_enabled").checked = hide;
    $("hide_after_sec").value = hide ? style.hide_after_sec : 20;
    $("hide_after_sec").disabled = !hide;
    const bg = style.chat_bg || "";
    $("chat_bg_transparent").checked = bg === "";
    $("chat_bg").disabled = bg === "";
    $("chat_bg").value = /^#[0-9a-f]{6}$/i.test(bg) ? bg : "#101014";
    $("theme").value = appTheme || (style.theme === "Light" ? "Light" : "Dark");
  }
  function applyLive() {
    const win = iframe.contentWindow;
    if (win && typeof win.applyOverlayStyle === "function") {
      win.applyOverlayStyle(readStyle(), palette);
    }
  }
  iframe.addEventListener("load", applyLive);
  document.querySelectorAll("#controls input, #controls select").forEach((el) => {
    el.addEventListener("input", () => {
      if (el.id === "hide_enabled") $("hide_after_sec").disabled = !el.checked;
      if (el.id === "chat_bg_transparent") $("chat_bg").disabled = el.checked;
      applyLive();
    });
    el.addEventListener("change", async () => {
      if (el.id === "theme") await syncTheme();
      applyLive();
    });
  });
  const BUILTIN_PALETTES = {
    Dark: {
      background: "#101014",
      foreground: "#f2f2f7",
      muted: "rgba(255, 255, 255, 0.75)",
      border: "rgba(255, 255, 255, 0.09)",
      accent: "#9146FF"
    },
    Light: {
      background: "#E5E9EF",
      foreground: "#4c4f69",
      muted: "#9a9db2",
      border: "#CCD0DA",
      accent: "#4c4f69"
    }
  };
  async function syncTheme() {
    const value = $("theme").value;
    if (value === "Dark" || value === "Light") {
      appTheme = "";
      palette = BUILTIN_PALETTES[value];
      return;
    }
    appTheme = value;
    palette = await fetch("/api/theme-palette?name=" + encodeURIComponent(value)).then((r) => r.ok ? r.json() : null).catch(() => null);
    if (!palette) say(t("themeNotFound"), "err");
  }
  function fillFontSelect() {
    const fonts = [
      ["SystemUi", lang === "ru" ? "\u0421\u0438\u0441\u0442\u0435\u043C\u043D\u044B\u0439" : "System"],
      ["Arial", "Arial"],
      ["Roboto", "Roboto"],
      ["OpenSans", "Open Sans"],
      ["Inter", "Inter"],
      ["Montserrat", "Montserrat"],
      ["JetBrainsMono", "JetBrains Mono"],
      ["Unbounded", "Unbounded"],
      ["Nunito", "Nunito"],
      ["Oswald", "Oswald"]
    ];
    $("font_family").replaceChildren(...fonts.map(([v, l]) => new Option(l, v)));
    $("font_family").value = readStyle().font_family || "SystemUi";
  }
  async function loadThemes() {
    const names = await fetch("/api/themes").then((r) => r.ok ? r.json() : { themes: [] }).then((j) => j.themes || []).catch(() => []);
    const sel = $("theme");
    sel.replaceChildren(
      new Option(t("theme.dark"), "Dark"),
      new Option(t("theme.light"), "Light")
    );
    if (names.length) {
      const group = document.createElement("optgroup");
      group.label = t("theme.group");
      for (const name of names) group.appendChild(new Option(name, name));
      sel.appendChild(group);
    }
    sel.value = appTheme || (prefs.style && prefs.style.theme === "Light" ? "Light" : "Dark");
  }
  async function loadPresets() {
    presets = await fetch("/api/presets").then((r) => r.ok ? r.json() : []).catch(() => []);
    $("preset").replaceChildren(...presets.map((p) => new Option(p.name, p.name)));
  }
  $("preset").addEventListener("change", () => {
    const preset = presets.find((p) => p.name === $("preset").value);
    if (!preset) return;
    const keptThemeValue = $("theme").value;
    const keptAppTheme = appTheme;
    const keptPalette = palette;
    writeStyle(preset.style);
    $("theme").value = keptThemeValue;
    appTheme = keptAppTheme;
    palette = keptPalette;
    applyLive();
    say("\xAB" + preset.name + "\xBB " + t("presetApplied"));
  });
  $("preset-save").addEventListener("click", async () => {
    const name = prompt(t("presetSaved") + ":", "povly");
    if (!name) return;
    const resp = await fetch("/api/presets", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name, style: readStyle() })
    });
    if (!resp.ok) {
      say(t("presetErr"), "err");
      return;
    }
    say(t("presetSaved") + " \xAB" + name + "\xBB");
    await loadPresets();
    $("preset").value = name;
  });
  $("save").addEventListener("click", async () => {
    const resp = await fetch("/api/prefs", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(
        Object.assign({}, prefs, {
          style: readStyle(),
          preset_name: $("preset").value || ""
        })
      )
    });
    if (!resp.ok) {
      say(t("saveErr"), "err");
      return;
    }
    prefs = await resp.json();
    say(t("saved"));
    $("save").disabled = true;
    setTimeout(() => {
      $("save").disabled = false;
    }, 800);
  });
  $("lang").addEventListener("change", () => {
    lang = $("lang").value;
    localStorage.setItem("overlay-editor-lang", lang);
    applyI18n();
    fillFontSelect();
    loadThemes().then(async () => {
      $("theme").value = appTheme || (prefs.style && prefs.style.theme === "Light" ? "Light" : "Dark");
      await syncTheme();
    });
  });
  (async () => {
    applyI18n();
    fillFontSelect();
    prefs = await fetch("/api/prefs").then((r) => r.ok ? r.json() : prefs).catch(() => prefs);
    writeStyle(prefs.style);
    await loadThemes();
    await syncTheme();
    await loadPresets();
    if (prefs.preset_name) $("preset").value = prefs.preset_name;
    applyLive();
  })();
})();
