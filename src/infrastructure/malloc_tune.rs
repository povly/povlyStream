//! Linux (glibc): авто-тюнинг памяти — THP для процесса, лимит арен,
//! mmap-порог, периодический `malloc_trim`.
//!
//! Полевые данные (2026-12-26/27, стрим-сессии 5 чатов, 24+ ядер):
//! 1. THP системы в режиме `[always]` надувало RSS 2-МБ huge-страницами
//!    на 112 МБ из 442; `PR_SET_THP_DISABLE` глушит THP для процесса
//!    независимо от системного режима — рут не нужен, соседей не трогаем
//!    (экономия ~150 МБ на машинах с `[always]`).
//! 2. Без лимита glibc раскладывает аллокации воркеров по аренам
//!    «до 8×ядер», и после пиков GIF-декода каждая удерживает
//!    освобождённые страницы — RSS растёт ступенями до 530+ МБ; при
//!    `M_ARENA_MAX=2` — стабильное плато 393 МБ.
//! 3. `malloc_trim(0)` по таймеру возвращает freed-страницы арен ОС
//!    после пиков (виден в CSV как «пила» −27 МБ за тик).
//! 4. «Динамический mmap-порог» glibc: после освобождения крупного
//!    блока порог поднимается (128 КБ → до 32 МБ), и последующие
//!    крупные буферы (кадры гифок 1–8 МБ) оседают в куче, раздувая
//!    её и фрагментируя (main-heap 76 → 148 МБ за вечер). Явный
//!    `M_MMAP_THRESHOLD` замораживает порог: установка любого из
//!    M_TRIM_THRESHOLD/M_TOP_PAD/M_MMAP_THRESHOLD/M_MMAP_MAX отключает
//!    dynamic adjustment (man mallopt) — крупные буферы идут через
//!    mmap и возвращаются ОС на free мгновенно.
//!
//! Переопределения: `POVLY_THP_DISABLE=0`, `POVLY_MALLOC_ARENA_MAX`
//! (1..=64), `POVLY_MMAP_THRESHOLD_KB` (0 — оставить динамический
//! порог glibc), `POVLY_MALLOC_TRIM_SECS` (период trim'а, 0 —
//! выключить). Сбои — в лог, не паника (разные ПК/дистры/ядра).
//! Модуль полезен и при future-mimalloc: THP глушит и сегменты
//! mimalloc, а mallopt/trim сдерживают glibc-сторону C-библиотек.

/// Дефолт `M_ARENA_MAX`: main-арена + одна под воркеров.
const DEFAULT_ARENA_MAX: i32 = 2;

/// Дефолт порога mmap в КБ: кадры гифок и буферы декода (≥512 КБ)
/// идут через mmap — free возвращает их ОС сразу, минуя кучу.
const DEFAULT_MMAP_THRESHOLD_KB: usize = 512;

/// Дефолт периода `malloc_trim(0)` в секундах: кадры, выселенные из
/// LRU, оставляют freed-страницы в аренах — раз в минуту отдаём их ОС.
const DEFAULT_TRIM_SECS: u64 = 60;

/// Подкладка сверху кучи при расширении (дефолт glibc — 128 КБ):
/// меньше — меньше удержание после роста кучи.
const TOP_PAD_KB: i32 = 64;

/// Лимит арен из `POVLY_MALLOC_ARENA_MAX` (валидация 1..=64) или дефолт.
fn arena_max_from(raw: Option<&str>) -> i32 {
	raw.and_then(|v| v.trim().parse::<i32>().ok())
		.filter(|&n| (1..=64).contains(&n))
		.unwrap_or(DEFAULT_ARENA_MAX)
}

/// Порог mmap из `POVLY_MMAP_THRESHOLD_KB`: `0` — оставить динамическое
/// поведение glibc (`None`), валидация 128..=32768, мусор — дефолт.
fn mmap_threshold_kb_from(raw: Option<&str>) -> Option<usize> {
	match raw.map(str::trim) {
		Some("0") => None,
		Some(v) => Some(
			v.parse::<usize>()
				.ok()
				.filter(|&kb| (128..=32768).contains(&kb))
				.unwrap_or(DEFAULT_MMAP_THRESHOLD_KB),
		),
		None => Some(DEFAULT_MMAP_THRESHOLD_KB),
	}
}

/// Период trim'а из `POVLY_MALLOC_TRIM_SECS`: 0 — выключить, иначе
/// валидация 1..=3600; вне диапазона/мусор — дефолт.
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

	match mmap_threshold_kb_from(std::env::var("POVLY_MMAP_THRESHOLD_KB").ok().as_deref()) {
		Some(kb) => {
			// mallopt принимает байты, не КБ (man mallopt: M_MMAP_THRESHOLD и
			// M_TOP_PAD в байтах). Кап 32768 КБ * 1024 = 33_554_432 — в i32 влезает.
			let threshold_bytes = (kb * 1024) as i32;
			// SAFETY: см. выше — тот же потокобезопасный mallopt до потоков.
			let applied = unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, threshold_bytes) };
			// Установка порога также отключает dynamic adjustment (man mallopt).
			let _ = unsafe { libc::mallopt(libc::M_TOP_PAD, TOP_PAD_KB * 1024) };
			let top_pad_bytes = TOP_PAD_KB * 1024;
			tracing::info!(
				"[malloc] mmap-порог {kb} КБ ({threshold_bytes} Б), top-pad {TOP_PAD_KB} КБ ({top_pad_bytes} Б) (динамический порог glibc отключён, applied={applied})"
			);
		}
		None => tracing::info!(
			"[malloc] mmap-порог не тронут — динамическое поведение glibc (POVLY_MMAP_THRESHOLD_KB=0)"
		),
	}

	let secs = trim_secs_from(std::env::var("POVLY_MALLOC_TRIM_SECS").ok().as_deref());
	if secs == 0 {
		tracing::info!("[malloc] периодический trim выключен (POVLY_MALLOC_TRIM_SECS=0)");
		return;
	}
	let spawned = std::thread::Builder::new()
		.name("malloc-trim".into())
		.spawn(move || {
			loop {
				std::thread::sleep(std::time::Duration::from_secs(secs));
				// SAFETY: `malloc_trim(0)` — возвращает freed-страницы арен ОС
				// (MADV_DONTNEED); повторный доступ — обычный page fault.
				let released = unsafe { libc::malloc_trim(0) };
				tracing::debug!("[malloc] trim released={released}");
			}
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
		tracing::info!(
			"[malloc] THP отключён для процесса (PR_SET_THP_DISABLE) — без huge-page-инфляции RSS на системах [always]"
		);
	} else {
		tracing::warn!(
			"[malloc] prctl(PR_SET_THP_DISABLE) не сработал (rc={rc}) — на системах THP=[always] возможна инфляция RSS; лечится системно: madvise"
		);
	}
}

/// Глушить ли THP для процесса: по умолчанию да, `POVLY_THP_DISABLE=0`
/// отменяет (для экспериментов A/B).
fn thp_disable_requested(raw: Option<&str>) -> bool {
	raw != Some("0")
}

#[cfg(test)]
mod tests {
	use super::{arena_max_from, mmap_threshold_kb_from, thp_disable_requested, trim_secs_from};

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
	fn mmap_default_freezes_threshold() {
		assert_eq!(mmap_threshold_kb_from(None), Some(512));
		assert_eq!(mmap_threshold_kb_from(Some("")), Some(512));
		assert_eq!(mmap_threshold_kb_from(Some("junk")), Some(512));
	}

	#[test]
	fn mmap_zero_keeps_dynamic_glibc() {
		assert_eq!(mmap_threshold_kb_from(Some("0")), None);
	}

	#[test]
	fn mmap_override_accepted_and_ranged() {
		assert_eq!(mmap_threshold_kb_from(Some("1024")), Some(1024));
		assert_eq!(mmap_threshold_kb_from(Some(" 256 ")), Some(256));
		assert_eq!(mmap_threshold_kb_from(Some("100")), Some(512)); // ниже минимума
		assert_eq!(mmap_threshold_kb_from(Some("40000")), Some(512)); // выше капа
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
	}

	#[test]
	fn trim_zero_disables_and_range_falls_back() {
		assert_eq!(trim_secs_from(Some("0")), 0);
		assert_eq!(trim_secs_from(Some("4000")), 60);
	}
}
