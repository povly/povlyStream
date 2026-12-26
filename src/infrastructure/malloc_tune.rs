//! Linux (glibc): авто-тюнинг памяти — THP для процесса, лимит арен,
//! периодический `malloc_trim`.
//!
//! Полевые данные (2026-12-26, стрим-сессия 5 чатов, 24+ ядер):
//! 1. THP системы в режиме `[always]` надувало RSS 2-МБ huge-страницами
//!    на 112 МБ из 442; `PR_SET_THP_DISABLE` глушит THP для процесса
//!    независимо от системного режима — рут не нужен, соседей не трогаем
//!    (экономия ~150 МБ на машинах с `[always]`).
//! 2. Без лимита glibc раскладывает аллокации воркеров по аренам
//!    «до 8×ядер», и после пиков GIF-декода каждая удерживает
//!    освобождённые страницы — RSS растёт ступенями до 530+ МБ; при
//!    `M_ARENA_MAX=2` — стабильное плато 393 МБ.
//! 3. `malloc_trim(0)` по таймеру возвращает freed-страницы арен ОС
//!    после пиков (пункт M4 research'а, Ф5.4 плана).
//!
//! Переопределения: `POVLY_THP_DISABLE=0` (не глушить THP),
//! `POVLY_MALLOC_ARENA_MAX` (1..=64), `POVLY_MALLOC_TRIM_SECS`
//! (период trim'а, 0 — выключить). Сбои — в лог, не паника
//! (разные ПК/дистры/ядра). Модуль полезен и при future-mimalloc:
//! THP глушит и сегменты mimalloc, а mallopt/trim сдерживают glibc-
//! сторону C-библиотек.

/// Дефолт `M_ARENA_MAX`: main-арена + одна под воркеров.
const DEFAULT_ARENA_MAX: i32 = 2;

/// Дефолт периода `malloc_trim(0)` в секундах: кадры, выселенные из
/// LRU, оставляют freed-страницы в аренах — раз в минуту отдаём их ОС.
const DEFAULT_TRIM_SECS: u64 = 60;

/// Лимит арен из `POVLY_MALLOC_ARENA_MAX` (валидация 1..=64) или дефолт.
/// Отдельная чистая функция — тестируется без env.
fn arena_max_from(raw: Option<&str>) -> i32 {
	raw.and_then(|v| v.trim().parse::<i32>().ok())
		.filter(|&n| (1..=64).contains(&n))
		.unwrap_or(DEFAULT_ARENA_MAX)
}

/// Период trim'а из `POVLY_MALLOC_TRIM_SECS`: 0 — выключить, иначе
/// валидация 1..=3600; вне диапазона/мусор — дефолт. Чистая функция
/// без env — удобно тестировать.
fn trim_secs_from(raw: Option<&str>) -> u64 {
	raw.and_then(|v| v.trim().parse::<u64>().ok())
		.filter(|&s| s <= 3600)
		.unwrap_or(DEFAULT_TRIM_SECS)
}

/// Вызвать один раз в начале `main()`, после `logging::init()` (диагностика
/// в лог) и до спавна потоков: `mallopt` действует на арены, создаваемые
/// ПОСЛЕ вызова, а воркеры gpui и tokio рождаются позже.
pub fn init() {
	disable_thp_for_process();

	let max = arena_max_from(std::env::var("POVLY_MALLOC_ARENA_MAX").ok().as_deref());
	// SAFETY: `mallopt` — потокобезопасный вызов glibc; единственный
	// инвариант «до создания арен» — мы до спавна воркеров.
	let applied = unsafe { libc::mallopt(libc::M_ARENA_MAX, max) };
	tracing::info!("[malloc] M_ARENA_MAX={max} (mallopt applied={applied})");

	let secs = trim_secs_from(std::env::var("POVLY_MALLOC_TRIM_SECS").ok().as_deref());
	if secs == 0 {
		tracing::info!("[malloc] периодический trim выключен (POVLY_MALLOC_TRIM_SECS=0)");
		return;
	}
	let spawned = std::thread::Builder::new()
		.name("malloc-trim".into())
		.spawn(move || loop {
			std::thread::sleep(std::time::Duration::from_secs(secs));
			// SAFETY: `malloc_trim(0)` — возвращает freed-страницы арен ОС
			// (MADV_DONTNEED); повторный доступ — обычный page fault.
			let released = unsafe { libc::malloc_trim(0) };
			tracing::debug!("[malloc] trim released={released}");
		})
		.is_ok();
	if !spawned {
		tracing::warn!("[malloc] trim-поток не запустился — работаем без периодического trim");
	}
}

/// `PR_SET_THP_DISABLE` (Linux 3.15+): ядро больше не накрывает память
/// процесса huge-страницами, чем бы ни был системный режим THP.
fn disable_thp_for_process() {
	if !thp_disable_requested(std::env::var("POVLY_THP_DISABLE").ok().as_deref()) {
		tracing::info!("[malloc] THP-глушение отключено вручную (POVLY_THP_DISABLE=0)");
		return;
	}
	// SAFETY: `prctl` — простой системный вызов; вариант PR_SET_THP_DISABLE
	// принимает один аргумент (1 = disable), ошибки — отрицательный rc.
	let rc = unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0) };
	if rc == 0 {
		tracing::info!("[malloc] THP отключён для процесса (PR_SET_THP_DISABLE) — без huge-page-инфляции RSS на системах [always]");
	} else {
		tracing::warn!("[malloc] prctl(PR_SET_THP_DISABLE) не сработал (rc={rc}) — на системах THP=[always] возможна инфляция RSS; лечится системно: madvise");
	}
}

/// Глушить ли THP для процесса: по умолчанию да, `POVLY_THP_DISABLE=0`
/// отменяет (для экспериментов A/B).
fn thp_disable_requested(raw: Option<&str>) -> bool {
	raw != Some("0")
}

#[cfg(test)]
mod tests {
	use super::{arena_max_from, thp_disable_requested, trim_secs_from};

	#[test]
	fn arena_default_without_env() {
		assert_eq!(arena_max_from(None), 2);
		assert_eq!(arena_max_from(Some("")), 2);
		assert_eq!(arena_max_from(Some("junk")), 2);
	}

	#[test]
	fn arena_override_accepted() {
		assert_eq!(arena_max_from(Some("4")), 4);
		assert_eq!(arena_max_from(Some(" 1 ")), 1);
	}

	#[test]
	fn arena_override_out_of_range_falls_back() {
		assert_eq!(arena_max_from(Some("0")), 2);
		assert_eq!(arena_max_from(Some("65")), 2);
		assert_eq!(arena_max_from(Some("-3")), 2);
	}

	#[test]
	fn thp_disable_default_and_override() {
		assert!(thp_disable_requested(None));
		assert!(thp_disable_requested(Some("")));
		assert!(thp_disable_requested(Some("1")));
		assert!(!thp_disable_requested(Some("0")));
	}

	#[test]
	fn trim_default_and_override() {
		assert_eq!(trim_secs_from(None), 60);
		assert_eq!(trim_secs_from(Some("")), 60);
		assert_eq!(trim_secs_from(Some("junk")), 60);
		assert_eq!(trim_secs_from(Some("300")), 300);
		assert_eq!(trim_secs_from(Some(" 5 ")), 5);
	}

	#[test]
	fn trim_zero_disables_and_range_falls_back() {
		assert_eq!(trim_secs_from(Some("0")), 0);
		assert_eq!(trim_secs_from(Some("4000")), 60);
	}
}
