//! Темы gpui-kit: наборы проекта, список доступных и применение по имени.
//!
//! Бинарник тем не содержит — они грузятся файлами из каталога
//! пользователя `<config_dir>/povly-stream/themes` (как дисковый кеш
//! смайлов). При старте недостающие наборы копируются туда из «поставки»
//! — каталога `themes/` рядом с бинарником или в корне проекта (тот же
//! каталог попадает в релизные архивы). Выбранная тема запоминается в
//! `<config_dir>/povly-stream/theme.json` и восстанавливается при старте;
//! реестр смотрит каталог пользователя, поэтому правки JSON подхватываются
//! на лету.

use std::path::{Path, PathBuf};

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};

/// Стартовая тема, если пользователь ещё ничего не выбирал (или
/// сохранённое имя исчезло из реестра). Совпадает с набором в
/// `themes/povly.json`.
pub const DEFAULT_THEME: &str = "Povly Night";

/// Имя файла с выбором темы внутри `<config_dir>/povly-stream/`.
const PREFERENCE_FILE: &str = "theme.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct ThemePreference {
	theme: String,
}

/// Подключить темы: bootstrap из поставки, слежение за каталогом
/// пользователя, восстановление сохранённого выбора.
///
/// Вызывается один раз из Composition Root (`app::run`) после `init(cx)`.
pub fn init_themes(cx: &mut App) {
	let Some(user_dir) = user_themes_dir() else {
		tracing::warn!(
			"[ui.theme] config_dir недоступен — темы не загружаются, остаётся Default Dark"
		);
		Theme::change(ThemeMode::Dark, None, cx);
		return;
	};
	if let Err(err) = std::fs::create_dir_all(&user_dir) {
		tracing::warn!(
			"[ui.theme] каталог тем пользователя не создан {}: {err}",
			user_dir.display()
		);
	}

	let seeds = seed_themes_dirs();
	if seeds.is_empty() {
		tracing::warn!(
			"[ui.theme] каталоги поставки themes/ не найдены — темы только из каталога пользователя"
		);
	}
	for seed in seeds {
		let copied = bootstrap_seed(&seed, &user_dir);
		tracing::info!(
			"[ui.theme] поставка тем: {} (новых наборов скопировано: {copied})",
			seed.display()
		);
	}

	// Реестр смотрит каталог пользователя: новые/изменённые JSON
	// подхватываются на лету; on_load — диагностика и восстановление
	// выбора (reload() реестра читает ровно этот каталог).
	if let Err(err) = ThemeRegistry::watch_dir(user_dir.clone(), cx, |cx| {
		let registry = ThemeRegistry::global(cx);
		for failure in registry.failed_files() {
			tracing::warn!("[ui.theme] файл тем не загрузился: {failure:?}");
		}
		tracing::info!(
			"[ui.theme] тем в реестре: {} (failed_files: {})",
			registry.themes().len(),
			registry.failed_files().len()
		);
		restore_theme(cx);
	}) {
		tracing::warn!("[ui.theme] watch_dir не подключён ({err}) — разовая загрузка каталога");
		let _ = load_dir_themes(cx, &user_dir);
		restore_theme(cx);
	}
}

/// Восстановление выбора пользователя; без него — тёмная тема по умолчанию.
fn restore_theme(cx: &mut App) {
	let saved = saved_theme();
	let saved_config = saved.as_ref().and_then(|name| {
		ThemeRegistry::global(cx)
			.themes()
			.get(name.as_str())
			.cloned()
	});
	match saved_config {
		Some(config) => {
			tracing::info!("[ui.theme] восстановление выбранной темы: {}", config.name);
			Theme::change(config.mode, None, cx);
			apply_theme(&config.name, cx);
		}
		None => {
			if let Some(name) = saved {
				tracing::warn!("[ui.theme] сохранённая тема «{name}» не найдена в реестре");
			}
			Theme::change(ThemeMode::Dark, None, cx);
			if !apply_theme(DEFAULT_THEME, cx) {
				tracing::warn!(
					"[ui.theme] тема «{}» не найдена — остаётся Default Dark",
					DEFAULT_THEME
				);
			}
		}
	}
}

/// Каталог поставки тем: cwd/themes → рядом с бинарником → корень
/// проекта из target/… → системный /usr/share (в релизных архивах
/// themes/ рядом; в пакетах .deb/.rpm — /usr/share/povly-stream/themes).
fn seed_themes_dirs() -> Vec<PathBuf> {
	let mut candidates = vec![PathBuf::from("themes")];
	if let Ok(exe) = std::env::current_exe()
		&& let Some(dir) = exe.parent()
	{
		candidates.push(dir.join("themes"));
		candidates.push(dir.join("../../themes"));
	}
	if let Some(data) = crate::infrastructure::paths::data_dir() {
		candidates.push(data.join("themes"));
	}
	// FHS-пакеты (.deb/.rpm): бинарник в /usr/bin, темы в /usr/share.
	// На Windows/macOS путь не существует — кандидат тихо пропускается.
	candidates.push(PathBuf::from("/usr/share/povly-stream/themes"));
	candidates
		.into_iter()
		.filter(|path| path.is_dir())
		.collect()
}

/// Каталог тем пользователя: `<config_dir>/povly-stream/themes` —
/// единственный источник наборов в реестре.
fn user_themes_dir() -> Option<PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join("themes"))
}

/// Bootstrap «как в кеш»: недостающие JSON из поставки копируются в
/// каталог пользователя. Существующие файлы не перезаписываются — правки
/// пользователя сохраняются; вернуть стандартный набор можно, удалив его
/// файл из каталога (скопируется заново при следующем старте).
fn bootstrap_seed(seed: &Path, user_dir: &Path) -> usize {
	let Ok(entries) = std::fs::read_dir(seed) else {
		tracing::warn!(
			"[ui.theme] каталог поставки тем не читается: {}",
			seed.display()
		);
		return 0;
	};
	let mut copied = 0usize;
	for entry in entries.flatten() {
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
			continue;
		}
		let Some(file_name) = path.file_name() else {
			continue;
		};
		let target = user_dir.join(file_name);
		if target.exists() {
			continue;
		}
		match std::fs::copy(&path, &target) {
			Ok(_) => {
				copied += 1;
				tracing::debug!(
					"[ui.theme] набор скопирован: {}",
					file_name.to_string_lossy()
				);
			}
			Err(err) => {
				tracing::warn!(
					"[ui.theme] копирование {} не удалось: {err}",
					path.display()
				);
			}
		}
	}
	copied
}

/// Разовая загрузка всех JSON-наборов каталога в реестр (fallback, когда
/// watch_dir недоступен). Ошибка одного файла не мешает остальным.
fn load_dir_themes(cx: &mut App, dir: &Path) -> (usize, usize) {
	let registry = ThemeRegistry::global_mut(cx);
	let Ok(entries) = std::fs::read_dir(dir) else {
		tracing::warn!("[ui.theme] каталог тем не читается: {}", dir.display());
		return (0, 0);
	};
	let (mut loaded, mut failed) = (0usize, 0usize);
	for entry in entries.flatten() {
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
			continue;
		}
		match std::fs::read_to_string(&path) {
			Ok(content) => match registry.load_themes_from_str(&content) {
				Ok(()) => {
					loaded += 1;
					tracing::debug!("[ui.theme] набор тем загружен: {}", path.display());
				}
				Err(err) => {
					failed += 1;
					tracing::warn!(
						"[ui.theme] файл тем не загрузился {}: {err}",
						path.display()
					);
				}
			},
			Err(err) => {
				failed += 1;
				tracing::warn!("[ui.theme] файл тем не прочитан {}: {err}", path.display());
			}
		}
	}
	(loaded, failed)
}

/// Путь файла выбора темы; `None` — config_dir недоступен.
fn preference_path() -> Option<PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(PREFERENCE_FILE))
}

/// Сохранённое имя темы; `None` — файла нет или не разобрался (штатно до
/// первого выбора). Ф3.3: толерантное чтение через `config::read_json`
/// (файла нет — тихо None, битый JSON — WARN и None).
fn saved_theme() -> Option<String> {
	let path = preference_path()?;
	match crate::infrastructure::config::read_json::<ThemePreference>(&path, "ui.theme") {
		Some(pref) if !pref.theme.is_empty() => Some(pref.theme),
		_ => None,
	}
}

/// Запомнить выбранную тему (вызывается при каждом успешном применении).
/// Ф3.6: запись только если выбранная тема реально изменилась —
/// watch_dir вызывает restore_theme на каждое событие каталога тем,
/// и прежняя безусловная запись обновляла theme.json без смены выбора.
fn save_selected_theme(name: &str) {
	// Ф3.6: сравнение сохранённого имени с текущим выбором перед
	// записью; файла нет или имя пустое (None) — пишем как раньше.
	if saved_theme().as_deref() == Some(name) {
		tracing::debug!(
			"[ui.theme] выбор темы не изменился: {name} — theme.json не перезаписывается"
		);
		return;
	}
	let Some(path) = preference_path() else {
		tracing::debug!("[ui.theme] config_dir недоступен — выбор темы не сохраняется");
		return;
	};
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!(
			"[ui.theme] каталог конфига не создан {}: {err}",
			dir.display()
		);
		return;
	}
	// Ф3.2: атомарная запись (tmp + rename) — watch_dir перечитывает
	// theme.json на лету, полфайла при обрыве недопустим.
	if let Err(err) = crate::infrastructure::config::write_json_atomic(
		&path,
		&ThemePreference {
			theme: name.to_owned(),
		},
		"ui.theme",
	) {
		tracing::warn!(
			"[ui.theme] сохранение выбора темы не удалось {}: {err}",
			path.display()
		);
	} else {
		tracing::debug!(
			"[ui.theme] выбор темы сохранён: {name} → {}",
			path.display()
		);
	}
}

/// Запомнить тему режима по умолчанию (после `Theme::change` из тумблера
/// светлой/тёмной — точный выбор из сетки сохраняет `apply_theme`).
pub fn persist_mode_default(dark: bool, cx: &App) {
	let registry = ThemeRegistry::global(cx);
	let name = if dark {
		registry.default_dark_theme().name.clone()
	} else {
		registry.default_light_theme().name.clone()
	};
	save_selected_theme(name.as_ref());
}

/// Отсортированный список имён тем, зарегистрированных в реестре.
pub fn available_themes(cx: &App) -> Vec<String> {
	let mut names: Vec<String> = ThemeRegistry::global(cx)
		.themes()
		.keys()
		.map(|name| name.to_string())
		.collect();
	names.sort();
	// trace: вызывается на каждом рендере настроек — на debug-уровне
	// это спам (фидбек 2026-12-24 «очисти спам»).
	tracing::trace!(count = names.len(), "[ui.theme] доступно тем");
	names
}

/// Применить тему по имени. `false` — тема не найдена в реестре.
/// Успешное применение запоминается в конфиге и переживает перезапуск.
pub fn apply_theme(name: &str, cx: &mut App) -> bool {
	if let Some(config) = ThemeRegistry::global(cx).themes().get(name).cloned() {
		tracing::info!("[ui.theme] применение темы: {name}");
		Theme::update(cx, |current| current.apply_config(&config));
		save_selected_theme(name);
		true
	} else {
		tracing::warn!("[ui.theme] тема не найдена в реестре: {name}");
		false
	}
}
