//! Подавление консольных окон дочерних процессов на Windows.
//!
//! Консольные утилиты, спавнимые из GUI-приложения (curl, certutil, tar),
//! на Windows по умолчанию открывают видимое консольное окно на время
//! работы процесса — пользователь видит вспышку на пару секунд. Флаг
//! `CREATE_NO_WINDOW` убирает окно; на других ОС хелперы — no-op
//! (флаг существует только в Windows API).

/// Windows-флаг `CREATE_NO_WINDOW`: у дочернего процесса нет консольного
/// окна. Значение из WinAPI (`Process Creation Flags`). Существует
/// только в Windows API — вне Windows не объявляется (no-op хелперы).
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Убрать консольное окно у std-процесса (Windows), на других ОС — no-op.
/// Вызвать перед `.output()` / `.status()` / `.spawn()`.
pub fn no_window(cmd: &mut std::process::Command) {
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt as _;
		cmd.creation_flags(CREATE_NO_WINDOW);
	}
	#[cfg(not(windows))]
	{
		let _ = cmd;
	}
}

/// Убрать консольное окно у tokio-процесса (Windows), на других ОС — no-op.
/// Вызвать перед `.output()` / `.status()` / `.spawn()`.
pub fn no_window_tokio(cmd: &mut tokio::process::Command) {
	#[cfg(windows)]
	{
		cmd.creation_flags(CREATE_NO_WINDOW);
	}
	#[cfg(not(windows))]
	{
		let _ = cmd;
	}
}

#[cfg(windows)]
#[test]
fn no_window_sets_creation_flags() {
	// Геттера creation_flags в stable std нет (CommandExt даёт только
	// сеттер), поэтому проверяем значение флага и реальный спавн:
	// корректный флаг не мешает созданию процесса, битый — упал бы.
	assert_eq!(
		CREATE_NO_WINDOW, 0x0800_0000,
		"значение WinAPI CREATE_NO_WINDOW"
	);

	let mut cmd = std::process::Command::new("cmd");
	cmd.args(["/c", "exit 0"]);
	no_window(&mut cmd);
	let status = cmd.status().expect("spawn cmd с CREATE_NO_WINDOW");
	assert!(status.success());

	let mut tokio_cmd = tokio::process::Command::new("cmd");
	tokio_cmd.args(["/c", "exit 0"]);
	no_window_tokio(&mut tokio_cmd);
}
