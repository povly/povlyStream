//! Обновление из приложения: проверка последнего релиза, скачивание
//! артефакта и установка — с учётом канала доставки.
//!
//! Стратегии:
//! - Windows: скачать `setup.exe` и запустить — Inno обновляет in-place
//!   по AppId, приложение закрывается;
//! - Linux/macOS portable (`~/.local` и любые не-`/usr` пути без записи
//!   в менеджере пакетов): скачать tar.gz **своего уровня x86-64** и
//!   заменить бинарник + поставку тем (запущенный exe не заменить
//!   напрямую — старый переименовывается в `<bin>.old`, `.old` убирается
//!   при следующем старте);
//! - Linux пакетные каналы (pacman+paru/yay/AUR, apt/dpkg, dnf/rpm,
//!   zypper): самообновление конфликтует с менеджером — кнопка открывает
//!   терминал с готовой командой обновления (`paru -S povly-stream-bin`,
//!   `sudo apt install --only-upgrade …`, `sudo dnf upgrade …`);
//! - Linux системный путь без записи в менеджере (install.sh --system):
//!   подсказка `install.sh --system` + страница релизов.
//!
//! tar/sha256 — системные утилиты (tar есть и в Windows 10+), новые
//! зависимости не добавляются.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, anyhow, bail};
use futures::StreamExt;
use rust_i18n::t;

use super::no_window;

/// «owner/name» публичного релизного репозитория. Дефолт — рабочий;
/// при сборке переопределяется переменной окружения
/// `POVLY_RELEASES_REPO` — для форков и переименований.
pub const RELEASES_REPO: &str = match option_env!("POVLY_RELEASES_REPO") {
	Some(repo) => repo,
	None => "povly/povlyStream",
};

/// Ф4.6: открыть страницу релизов GitHub — общий fallback всех путей
/// обновления, которые приложение не смогло выполнить само (AppImage,
/// Flatpak, системная установка, провал терминала/pkexec).
pub fn open_releases_page() {
	crate::infrastructure::opener::open_in_browser(&format!(
		"https://github.com/{RELEASES_REPO}/releases/latest"
	));
}

/// Глобал: тег последнего найденного релиза — индикатор в шапке
/// главного окна. `None` — проверки не было / новой версии нет.
pub struct UpdateGlobal {
	pub latest: Option<gpui_kit::SharedString>,
}

impl gpui_kit::Global for UpdateGlobal {}

/// Канал доставки, владеющий текущей установкой (Linux).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinuxChannel {
	/// AppImage: $APPIMAGE — смонтированный файл, заменить изнутри
	/// нельзя; обновление — скачать новый AppImage с релизов.
	AppImage,
	/// Flatpak-песочница (FLATPAK_ID): обновления — центр приложений
	/// или `flatpak update`; изнутри песочницы бинарник не заменить.
	Flatpak,
	/// Не найден ни один пакетный менеджер с нашим пакетом: обновление
	/// из приложения (portable) или install.sh.
	Portable,
	/// deb-семейство: apt/dpkg.
	Dpkg { package: String },
	/// rpm-семейство: dnf или zypper.
	Rpm { package: String, backend: String },
	/// Arch-семейство (CachyOS/Manjaro/EndeavourOS): pacman; helper —
	/// AUR-хелпер paru/yay, если найден.
	Pacman {
		package: String,
		helper: Option<String>,
	},
	/// Системный путь без записи в менеджере пакетов (install.sh --system).
	Unknown,
}

/// Определить канал: сначала установленный пакет в менеджерах
/// (pacman → dpkg → rpm), затем путь бинарника (/usr/* — системный).
/// Windows/macOS всегда Portable.
pub fn detect_channel() -> LinuxChannel {
	if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
		return LinuxChannel::Portable;
	}
	// AppImage: runtime задаёт $APPIMAGE (путь к смонтированному файлу).
	if std::env::var_os("APPIMAGE").is_some() {
		return LinuxChannel::AppImage;
	}
	// Flatpak-песочница: /app только для чтения, сеть и терминалы хоста
	// недоступны — обновление через центр приложений / flatpak update.
	if std::env::var_os("FLATPAK_ID").is_some() {
		return LinuxChannel::Flatpak;
	}
	// Arch-семейство: AUR-пакет povly-stream-bin или репозиторный povly-stream.
	if have_bin("pacman") {
		for name in ["povly-stream-bin", "povly-stream"] {
			if cmd_ok("pacman", &["-Q", name]) {
				// Приоритет хелперов: paru (дефолт CachyOS) → yay → pikaur →
				// trizen → aura. Все используют синтаксис `-S <пакет>`.
				// Без хелпера — `sudo pacman -S` напрямую.
				let helper = ["paru", "yay", "pikaur", "trizen", "aura"]
					.iter()
					.find(|helper| have_bin(helper))
					.map(|helper| (*helper).to_owned());
				return LinuxChannel::Pacman {
					package: name.to_owned(),
					helper,
				};
			}
		}
	}
	if have_bin("dpkg") && cmd_ok("dpkg", &["-s", "povly-stream"]) {
		return LinuxChannel::Dpkg {
			package: "povly-stream".to_owned(),
		};
	}
	if have_bin("rpm") && cmd_ok("rpm", &["-q", "povly-stream"]) {
		let backend = if have_bin("dnf") {
			"dnf"
		} else if have_bin("zypper") {
			"zypper"
		} else {
			"dnf"
		};
		return LinuxChannel::Rpm {
			package: "povly-stream".to_owned(),
			backend: backend.to_owned(),
		};
	}
	if let Ok(exe) = std::env::current_exe() {
		let path = exe.to_string_lossy();
		if path.starts_with("/usr/bin/") || path.starts_with("/usr/local/bin/") {
			return LinuxChannel::Unknown;
		}
	}
	LinuxChannel::Portable
}

/// Имя артифакта обновления для этой платформы. Linux — вариант своего
/// уровня x86-64 (как install.sh): если CPU не тянет v3, качается базовый.
pub fn update_asset_name() -> String {
	if cfg!(target_os = "windows") {
		return "povly-stream-windows-amd64-setup.exe".to_owned();
	}
	if cfg!(target_os = "macos") {
		return "povly-stream-macos-arm64.tar.gz".to_owned();
	}
	match cpu_level() {
		"v1" => "povly-stream-linux-amd64.tar.gz".to_owned(),
		level => format!("povly-stream-linux-amd64-{level}.tar.gz"),
	}
}

/// Уровень x86-64 по флагам CPU (`/proc/cpuinfo`) — грубая оценка, как в
/// install.sh: avx512f → v4, avx2 → v3, sse4_2 → v2, иначе v1.
fn cpu_level() -> &'static str {
	let flags = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
	if flags.contains("avx512f") {
		"v4"
	} else if flags.contains("avx2") {
		"v3"
	} else if flags.contains("sse4_2") {
		"v2"
	} else {
		"v1"
	}
}

/// Тег последнего релиза из GitHub API (`v0.2.0`).
pub async fn fetch_latest_tag(http: &reqwest::Client) -> anyhow::Result<String> {
	let url = format!("https://api.github.com/repos/{RELEASES_REPO}/releases/latest");
	let response = http
		.get(url)
		.header("Accept", "application/vnd.github+json")
		.send()
		.await?
		.error_for_status()?;
	let json: serde_json::Value = response.json().await?;
	let tag = json
		.get("tag_name")
		.and_then(|value| value.as_str())
		.ok_or_else(|| anyhow!(t!("updater.no_tag_name")))?
		.to_owned();
	Ok(tag)
}

/// `v0.2.0` > `0.1.0`? Числовое сравнение maj.min.patch; неразбираемые
/// теги считаются «не новее» — тихий пропуск бет и мусора.
pub fn is_newer(latest: &str, current: &str) -> bool {
	match (parse_version(latest), parse_version(current)) {
		(Some(latest), Some(current)) => latest > current,
		_ => false,
	}
}

fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
	let version = tag.trim_start_matches(['v', 'V']);
	let mut parts = version.split('.');
	Some((
		parts.next()?.parse().ok()?,
		parts.next()?.parse().ok()?,
		parts.next().and_then(|part| part.parse().ok()).unwrap_or(0),
	))
}

/// Каталог для скачанных обновлений: `<cache>/povly-stream/update`.
fn update_dir() -> anyhow::Result<PathBuf> {
	let dir = crate::infrastructure::paths::cache_dir()
		.ok_or_else(|| anyhow!(t!("updater.cache_dir_unavailable")))?
		.join("update");
	std::fs::create_dir_all(&dir)?;
	Ok(dir)
}

/// Скачать артефакт обновления для тега (+ checksums.txt, если есть).
/// Возвращает путь к скачанному файлу.
pub async fn download_update(http: &reqwest::Client, tag: &str) -> anyhow::Result<PathBuf> {
	let asset = update_asset_name();
	let dir = update_dir()?;
	let url = format!("https://github.com/{RELEASES_REPO}/releases/download/{tag}/{asset}");
	tracing::info!(tag = %tag, asset = %asset, "[updater] скачивание обновления");
	let response = http.get(&url).send().await?.error_for_status()?;
	let path = dir.join(&asset);
	// B5: артефакт стримится чанками в файл — много-МБ релиз больше не
	// держится в памяти целиком.
	let mut file = std::fs::File::create(&path)
		.with_context(|| t!("updater.write_file", path = path.display().to_string()))?;
	let mut stream = response.bytes_stream();
	while let Some(chunk) = stream.next().await {
		let chunk = chunk.context(t!("updater.response_body"))?;
		file.write_all(&chunk)
			.with_context(|| t!("updater.write_file", path = path.display().to_string()))?;
	}

	// Сверка с checksums.txt (B5): 404 — штатный пропуск (релизы без
	// checksums бывают); сетевая ошибка/5xx — Err: непроверенный
	// артефакт не оставляем и не устанавливаем. Раньше if let Ok молча
	// проглатывал сетевые ошибки — установка уходила без сверки.
	let checksums_url =
		format!("https://github.com/{RELEASES_REPO}/releases/download/{tag}/checksums.txt");
	match fetch_checksums_text(http, &checksums_url).await {
		Ok(Some(text)) => {
			if let Err(err) = verify_sha256(&path, &text) {
				let _ = std::fs::remove_file(&path);
				bail!("{}", t!("updater.checksum_mismatch", err = err.to_string()));
			}
			tracing::debug!("[updater] sha256 проверен");
		}
		Ok(None) => {
			tracing::info!("[updater] checksums.txt в релизе нет (404) — проверка пропущена");
		}
		Err(err) => {
			let _ = std::fs::remove_file(&path);
			return Err(err);
		}
	}
	Ok(path)
}

/// Получить текст checksums.txt релиза. `Ok(None)` — 404: в релизе нет
/// файла, штатный пропуск сверки. Сетевая ошибка или статус не 2xx —
/// Err (B5: раньше `if let Ok` проглатывал их молча — установка уходила
/// непроверенной).
async fn fetch_checksums_text(http: &reqwest::Client, url: &str) -> anyhow::Result<Option<String>> {
	let response = http
		.get(url)
		.send()
		.await
		.with_context(|| t!("updater.checksums_fetch_failed"))?;
	if response.status() == reqwest::StatusCode::NOT_FOUND {
		return Ok(None);
	}
	let text = response
		.error_for_status()
		.with_context(|| t!("updater.checksums_fetch_failed"))?
		.text()
		.await
		.with_context(|| t!("updater.checksums_fetch_failed"))?;
	Ok(Some(text))
}

/// Сверить sha256 файла со строкой из checksums.txt (шестнадцатеричный
/// хеш ищем в строке с именем файла). Хеш считает системная утилита.
fn verify_sha256(path: &Path, checksums: &str) -> anyhow::Result<()> {
	let name = path
		.file_name()
		.and_then(|n| n.to_str())
		.ok_or_else(|| anyhow!(t!("updater.file_name")))?;
	let expected = checksums
		.lines()
		.filter(|line| line.ends_with(name))
		.find_map(|line| {
			line.split_whitespace().next().and_then(|hex| {
				(hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()))
					.then(|| hex.to_lowercase())
			})
		})
		.ok_or_else(|| anyhow!(t!("updater.checksum_missing_line", name = name.to_string())))?;
	let actual = sha256_of(path)?;
	if actual != expected {
		bail!(
			"{}",
			t!(
				"updater.checksum_expected_got",
				expected = expected.to_string(),
				actual = actual.to_string()
			)
		);
	}
	Ok(())
}

/// sha256 файла системной утилитой (sha256sum / shasum / certutil):
/// берём первую 64-символьную hex-строку из вывода.
fn sha256_of(path: &Path) -> anyhow::Result<String> {
	let path_str = path.to_string_lossy().into_owned();
	let output = if cfg!(target_os = "windows") {
		let mut cmd = Command::new("certutil");
		cmd.args(["-hashfile", &path_str, "SHA256"]);
		no_window(&mut cmd); // CREATE_NO_WINDOW — без вспышки консоли на Windows
		cmd.output()?
	} else if cfg!(target_os = "macos") {
		Command::new("shasum")
			.args(["-a", "256", &path_str])
			.output()?
	} else {
		Command::new("sha256sum").arg(&path_str).output()?
	};
	let stdout = String::from_utf8_lossy(&output.stdout);
	let hex = stdout
		.split_whitespace()
		.chain(stdout.lines())
		.find(|token| token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()))
		.ok_or_else(|| anyhow!(t!("updater.no_hash_output")))?;
	Ok(hex.to_lowercase())
}

/// Замена бинарника: прежний — в `<bin>.old`, новый — на его место.
/// Провал копии — откат: `<bin>.old` возвращается на место (B5), иначе
/// после сбоя не остаётся ни одного запускаемого файла.
fn swap_binary(new_bin: &Path, exe: &Path) -> anyhow::Result<()> {
	let old = PathBuf::from(format!("{}.old", exe.display()));
	let _ = std::fs::remove_file(&old);
	if exe.exists() {
		std::fs::rename(&exe, &old)?;
	}
	if let Err(err) = std::fs::copy(new_bin, exe) {
		if old.exists() {
			match std::fs::rename(&old, exe) {
				Ok(()) => {
					tracing::info!("[updater] прежний бинарник возвращён на место (.old → exe)")
				}
				Err(rollback) => tracing::error!(
					err = %rollback,
					old = %old.display(),
					"[updater] откат не удался — прежний бинарник остался в .old"
				),
			}
		}
		return Err(anyhow::Error::new(err).context(t!(
			"updater.replace_binary",
			path = exe.display().to_string()
		)));
	}
	Ok(())
}

/// Установить скачанный tar.gz (Linux/macOS portable): распаковать,
/// заменить бинарник (старый → `<bin>.old`) и обновить поставку тем
/// в data-каталоге. После успеха — «перезапустите приложение».
pub fn apply_archive(archive: &Path) -> anyhow::Result<()> {
	let exe = std::env::current_exe().context(t!("updater.current_binary"))?;
	let tmp = update_dir()?.join("extract");
	let _ = std::fs::remove_dir_all(&tmp);
	std::fs::create_dir_all(&tmp)?;

	let mut cmd = Command::new("tar");
	cmd.args([
		"-xzf",
		&archive.to_string_lossy(),
		"-C",
		&tmp.to_string_lossy(),
	]);
	no_window(&mut cmd); // CREATE_NO_WINDOW — no-op вне Windows, защита на будущее
	let status = cmd.status().context(t!("updater.run_tar"))?;
	if !status.success() {
		bail!("{}", t!("updater.tar_failed"));
	}
	let staging = find_staging(&tmp)?;
	let binary = if cfg!(windows) {
		"povly-stream.exe"
	} else {
		"povly-stream"
	};
	let new_bin = staging.join(binary);
	if !new_bin.is_file() {
		bail!(
			"{}",
			t!("updater.no_binary_in_archive", binary = binary.to_string())
		);
	}

	// Запущенный exe нельзя перезаписать — переименовываем, на его место
	// пишем новый. `.old` удаляется при следующем старте; провал копии
	// откатывает переименование (B5) — без запускаемого файла не остаёмся.
	swap_binary(&new_bin, &exe)?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
	}

	// Поставка тем: data-каталог (Linux/macOS portable) — новые наборы
	// доедут при следующем старте (bootstrap копирует отсутствующие).
	if let Some(data) = crate::infrastructure::paths::data_dir() {
		let themes_dst = data.join("themes");
		std::fs::create_dir_all(&themes_dst)?;
		if let Ok(entries) = std::fs::read_dir(staging.join("themes")) {
			for entry in entries.flatten() {
				let src = entry.path();
				if let Some(name) = src.file_name() {
					let _ = std::fs::copy(&src, themes_dst.join(name));
				}
			}
		}
	}

	let _ = std::fs::remove_dir_all(&tmp);
	tracing::info!("[updater] бинарник и темы обновлены, ожидается перезапуск");
	Ok(())
}

/// Windows: запустить скачанный установщик тихо — Inno обновит
/// in-place и сам перезапустит приложение ([Run] без skipifsilent).
/// Флаги: VERYSILENT — без мастера (лицензия уже принята при первой
/// установке), CLOSEAPPLICATIONS — Restart Manager закроет экземпляр,
/// если приложение ещё не успело выйти после `app.quit()` (гонка
/// запуска установщика и завершения процесса), NORESTART — без
/// перезагрузки. Тихий режим и перезапуск — запрос 2026-12-21.
pub fn run_installer(setup: &Path) -> anyhow::Result<()> {
	Command::new(setup)
		.args([
			"/VERYSILENT",
			"/SUPPRESSMSGBOXES",
			"/NORESTART",
			"/CLOSEAPPLICATIONS",
		])
		.spawn()
		.context(t!("updater.run_installer"))?;
	Ok(())
}

/// Удалить `<bin>.old`, оставшийся от прошлого обновления. Вызывается
/// при старте: пока файл `.old` существует, он не мешает ничему.
pub fn cleanup_old_binary() {
	if let Ok(exe) = std::env::current_exe() {
		let old = PathBuf::from(format!("{}.old", exe.display()));
		if let Err(err) = std::fs::remove_file(&old)
			&& err.kind() != std::io::ErrorKind::NotFound
		{
			tracing::debug!("[updater] очистка {}.old не удалась: {err}", old.display());
		}
	}
}

/// Команда обновления для терминала (пользователь видит весь вывод и
/// вводит пароль sudo). Никаких `--noconfirm`: всё подтверждает человек.
pub fn channel_update_command(channel: &LinuxChannel) -> anyhow::Result<String> {
	let done = t!("updater.terminal_done");
	let hold = format!("; echo '=== {done} ==='; read _");
	Ok(match channel {
		LinuxChannel::Dpkg { package } => {
			format!("sudo apt update && sudo apt install --only-upgrade {package}{hold}")
		}
		LinuxChannel::Rpm { package, backend } => match backend.as_str() {
			"zypper" => format!("sudo zypper install {package}{hold}"),
			_ => format!("sudo dnf upgrade {package}{hold}"),
		},
		LinuxChannel::Pacman { package, helper } => match helper {
			Some(helper) => format!("{helper} -S {package}{hold}"),
			None => format!("sudo pacman -S {package}{hold}"),
		},
		LinuxChannel::Flatpak => {
			bail!("{}", t!("updater.flatpak_channel"));
		}
		LinuxChannel::AppImage => {
			bail!("{}", t!("updater.appimage_channel"));
		}
		LinuxChannel::Portable | LinuxChannel::Unknown => {
			bail!("{}", t!("updater.channel_not_delegated"));
		}
	})
}

/// Открыть терминал с командой обновления канала (pacman/paru/apt/dnf).
pub fn spawn_channel_update_terminal(channel: &LinuxChannel) -> anyhow::Result<()> {
	let command = channel_update_command(channel)?;
	let terminal = [
		"x-terminal-emulator",
		"ghostty",
		"kitty",
		"alacritty",
		"konsole",
		"gnome-terminal",
		"tilix",
		"foot",
		"wezterm",
		"xterm",
	]
	.iter()
	.find(|terminal| have_bin(terminal))
	.ok_or_else(|| anyhow!(t!("updater.no_terminal_emulator")))?
	.to_owned();
	let mut cmd = Command::new(terminal);
	if terminal == "gnome-terminal" {
		// Современный gnome-terminal не принимает -e.
		cmd.args(["--", "sh", "-c", &command]);
	} else {
		cmd.args(["-e", "sh", "-c", &command]);
	}
	cmd.spawn().context(t!("updater.run_terminal"))?;
	Ok(())
}

/// Обновление через пакетный менеджер БЕЗ терминала: pkexec — polkit
/// покажет GUI-запрос пароля (GNOME/KDE из коробки). На композиторах без
/// агента polkit (Niri/Hyprland/Sway и т.п.) вернётся ошибка — вызывающая
/// сторона откатывается на терминальную делегацию. pacman/AUR требует
/// TTY (интерактив paru + sudo) — сразу в терминальный путь.
pub fn run_channel_update(channel: &LinuxChannel) -> anyhow::Result<String> {
	if !have_bin("pkexec") {
		bail!("{}", t!("updater.pkexec_not_found"));
	}
	let (program, args) = match channel {
		LinuxChannel::Dpkg { package } => (
			"sh",
			vec![
				"-c".to_owned(),
				format!("apt-get update && apt-get install -y --only-upgrade {package}"),
			],
		),
		LinuxChannel::Rpm { package, backend } => (
			"sh",
			vec![
				"-c".to_owned(),
				match backend.as_str() {
					"zypper" => format!("zypper --non-interactive install {package}"),
					_ => format!("dnf upgrade -y {package}"),
				},
			],
		),
		LinuxChannel::Pacman { .. } => {
			bail!("{}", t!("updater.pacman_requires_terminal"));
		}
		other => bail!(
			"{}",
			t!("updater.channel_not_pkexec", channel = format!("{other:?}"))
		),
	};
	let started = std::time::Instant::now();
	let output = Command::new("pkexec")
		.arg(program)
		.args(&args)
		.output()
		.context(t!("updater.run_pkexec"))?;
	let stdout = String::from_utf8_lossy(&output.stdout);
	let stderr = String::from_utf8_lossy(&output.stderr);
	tracing::info!(
		elapsed = ?started.elapsed(),
		status = %output.status,
		"[updater] pkexec завершился; stderr: {}",
		tail_chars(&stderr, 300)
	);
	if !output.status.success() {
		let reason = if stderr.trim().is_empty() {
			&stdout
		} else {
			&stderr
		};
		bail!("pkexec: {}", tail_chars(reason, 300));
	}
	Ok(tail_chars(&stdout, 300))
}

/// Последние `max` символов строки — для уведомлений и логов.
fn tail_chars(text: &str, max: usize) -> String {
	let trimmed = text.trim();
	let count = trimmed.chars().count();
	if count <= max {
		trimmed.to_owned()
	} else {
		trimmed.chars().skip(count - max).collect()
	}
}

/// Каталог `povly-stream-*` внутри распакованного архива.
fn find_staging(root: &Path) -> anyhow::Result<PathBuf> {
	for entry in std::fs::read_dir(root)? {
		let path = entry?.path();
		let is_staging = path.is_dir()
			&& path
				.file_name()
				.and_then(|name| name.to_str())
				.is_some_and(|name| name.starts_with("povly-stream"));
		if is_staging {
			return Ok(path);
		}
	}
	bail!("{}", t!("updater.no_staging_dir"))
}

/// Есть ли бинарник `name` в PATH (без подпроцессов).
fn have_bin(name: &str) -> bool {
	std::env::var("PATH")
		.map(|path| {
			path.split(':')
				.any(|dir| std::path::Path::new(dir).join(name).exists())
		})
		.unwrap_or(false)
}

/// Успешно ли завершилась команда (проверка наличия пакета).
fn cmd_ok(program: &str, args: &[&str]) -> bool {
	Command::new(program)
		.args(args)
		.output()
		.map(|output| output.status.success())
		.unwrap_or(false)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Одноразовый loopback-сервер: отвечает одним статусом и телом.
	/// Локальный порт — внешней сети нет.
	fn serve_once(status_line: &str, body: &[u8]) -> anyhow::Result<String> {
		let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
		let addr = listener.local_addr()?;
		let body = body.to_vec();
		let status_line = status_line.to_owned();
		std::thread::spawn(move || {
			if let Ok((mut socket, _)) = listener.accept() {
				let mut buf = [0u8; 1024];
				let _ = std::io::Read::read(&mut socket, &mut buf);
				let head = format!(
					"{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
					body.len()
				);
				let _ = std::io::Write::write_all(&mut socket, head.as_bytes());
				let _ = std::io::Write::write_all(&mut socket, &body);
			}
		});
		Ok(format!("http://{addr}/checksums.txt"))
	}

	fn test_http() -> anyhow::Result<reqwest::Client> {
		// no_proxy: loopback не должен уходить в системный прокси.
		reqwest::Client::builder()
			.no_proxy()
			.build()
			.map_err(Into::into)
	}

	#[tokio::test]
	async fn checksums_404_is_a_silent_skip() -> anyhow::Result<()> {
		// B5: 404 — релиз без checksums.txt, штатный пропуск сверки.
		let url = serve_once("HTTP/1.1 404 Not Found", b"nope")?;
		let http = test_http()?;
		let verdict = fetch_checksums_text(&http, &url).await?;
		assert!(verdict.is_none(), "404 → None (пропуск), а не Err");
		Ok(())
	}

	#[tokio::test]
	async fn checksums_5xx_is_an_error() {
		// B5: 5xx — Err; раньше молча пропускался → установка без сверки.
		let url = serve_once("HTTP/1.1 500 Internal Server Error", b"oops").unwrap();
		let http = test_http().unwrap();
		let result = fetch_checksums_text(&http, &url).await;
		assert!(result.is_err(), "5xx → Err, а не тихий пропуск");
	}

	#[test]
	fn binary_swap_succeeds_and_keeps_old() -> anyhow::Result<()> {
		let dir = std::env::temp_dir().join("povly-updater-test-swap");
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir)?;
		let exe = dir.join("povly-stream");
		let new_bin = dir.join("new");
		std::fs::write(&exe, b"old binary")?;
		std::fs::write(&new_bin, b"new binary")?;

		swap_binary(&new_bin, &exe)?;

		assert_eq!(std::fs::read(&exe)?, b"new binary");
		assert_eq!(
			std::fs::read(dir.join("povly-stream.old"))?,
			b"old binary",
			"прежний бинарник — в .old до следующего старта"
		);
		let _ = std::fs::remove_dir_all(&dir);
		Ok(())
	}

	#[test]
	fn copy_failure_rolls_back_old_binary() -> anyhow::Result<()> {
		let dir = std::env::temp_dir().join("povly-updater-test-rollback");
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir)?;
		let exe = dir.join("povly-stream");
		let new_bin = dir.join("missing"); // не создаём — копия провалится
		std::fs::write(&exe, b"old binary")?;

		assert!(swap_binary(&new_bin, &exe).is_err(), "провал копии — Err");
		assert_eq!(
			std::fs::read(&exe)?,
			b"old binary",
			"откат вернул прежний бинарник на место"
		);
		assert!(
			!dir.join("povly-stream.old").exists(),
			".old переименован обратно"
		);
		let _ = std::fs::remove_dir_all(&dir);
		Ok(())
	}
}
