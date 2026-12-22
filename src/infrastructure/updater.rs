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

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, anyhow, bail};
use rust_i18n::t;

use super::no_window;

/// «owner/name» публичного релизного репозитория. Дефолт — рабочий;
/// при сборке переопределяется переменной окружения
/// `POVLY_RELEASES_REPO` — для форков и переименований.
pub const RELEASES_REPO: &str = match option_env!("POVLY_RELEASES_REPO") {
	Some(repo) => repo,
	None => "povly/povlyStream",
};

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
	let dir = dirs::cache_dir()
		.ok_or_else(|| anyhow!(t!("updater.cache_dir_unavailable")))?
		.join("povly-stream")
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
	let bytes = http
		.get(&url)
		.send()
		.await?
		.error_for_status()?
		.bytes()
		.await
		.context(t!("updater.response_body"))?;
	let path = dir.join(&asset);
	std::fs::write(&path, &bytes)
		.with_context(|| t!("updater.write_file", path = path.display().to_string()))?;

	// Сверка с checksums.txt, если он доступен в релизе.
	let checksums_url =
		format!("https://github.com/{RELEASES_REPO}/releases/download/{tag}/checksums.txt");
	if let Ok(response) = http.get(checksums_url).send().await {
		if let Ok(text) = response.text().await {
			match verify_sha256(&path, &text) {
				Ok(()) => tracing::debug!("[updater] sha256 проверен"),
				Err(err) => {
					let _ = std::fs::remove_file(&path);
					bail!("{}", t!("updater.checksum_mismatch", err = err.to_string()));
				}
			}
		}
	} else {
		tracing::debug!("[updater] checksums.txt недоступен — пропущена проверка");
	}
	Ok(path)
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
	// пишем новый. `.old` удаляется при следующем старте.
	let old = PathBuf::from(format!("{}.old", exe.display()));
	let _ = std::fs::remove_file(&old);
	if exe.exists() {
		std::fs::rename(&exe, &old)?;
	}
	std::fs::copy(&new_bin, &exe)
		.with_context(|| t!("updater.replace_binary", path = exe.display().to_string()))?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
	}

	// Поставка тем: data-каталог (Linux/macOS portable) — новые наборы
	// доедут при следующем старте (bootstrap копирует отсутствующие).
	if let Some(data) = dirs::data_dir() {
		let themes_dst = data.join("povly-stream").join("themes");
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
		if let Err(err) = std::fs::remove_file(&old) {
			if err.kind() != std::io::ErrorKind::NotFound {
				tracing::debug!("[updater] очистка {}.old не удалась: {err}", old.display());
			}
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
	let mut cmd = Command::new(&terminal);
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
