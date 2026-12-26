//! Встроенный каталог сезонных/ивентовых бейджей Twitch (запрос
//! 2026-12-21). IRC-тег даёт имя набора (`ewc-2026-gold/1`), а картинка
//! живёт на статичном CDN по UUID — API для неё без токена нет:
//! `badges.twitch.tv` закрыт (DNS), GQL-каталог не документирован
//! (см. `docs/research/api-notes.md`). Каталог — срез официальных
//! `static-cdn.jtvnw.net` URL комьюнити-трекера GGSChatOverlay
//! (автообновляемый, снято 2026-12-21) + ручные проверки пользователя;
//! обновляется пересборкой фикстуры
//! `tests/fixtures/twitch-global-badges-catalog.json`. Канальные бейджи
//! (сабы канала) — только Helix (Task 18); базовые роли — свои иконки
//! в `chat_panel`. Набор `subscriber` и прочие базовые/канально-
//! специфичные наборы из каталога исключены: их картинки у каждого
//! канала свои, чужой UUID покажет неверный бейдж.

use rust_i18n::t;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use crate::chat::models::BadgeImage;

/// Срез каталога: только официальные CDN-URL (см. модульную доку).
const CATALOG_JSON: &str = include_str!("tests/fixtures/twitch-global-badges-catalog.json");

/// Источник живого каталога: автообновляемый JSON трекера
/// GGSChatOverlay (официальные CDN-URL для сезонных наборов; срез на
/// дату сборки — офлайн-фолбэк в фикстуре [`CATALOG_JSON`]).
pub const TRACKER_URL: &str =
	"https://raw.githubusercontent.com/GeminiGhostSymphony/GGSChatOverlay/main/global-badges.json";

/// Канально-специфичный набор: картинки сабов у каждого канала
/// свои — из живого каталога исключается (свои иконки / Helix);
/// иначе чужой UUID покажет неверный бейдж. Глобальные базовые роли
/// (broadcaster/moderator/premium/…) НЕ исключаются — у них постоянные
/// UUID, картинки одинаковы во всех каналах.
const EXCLUDED_SETS: [&str; 1] = ["subscriber"];

/// Каталог: имя набора из IRC-тега → версия → URL официального CDN.
pub type Catalog = HashMap<String, HashMap<String, String>>;

/// Ленивый разбор фикстуры один раз на процесс; битая фикстура —
/// пустой каталог (WARN), бейджи остаются на иконках ролей.
fn embedded() -> &'static Catalog {
	static CATALOG: OnceLock<Catalog> = OnceLock::new();
	CATALOG.get_or_init(|| {
		serde_json::from_str::<CatalogFile>(CATALOG_JSON)
			.map(|parsed| parsed.sets)
			.unwrap_or_else(|err| {
				tracing::warn!("[twitch.badges] каталог бейджей не разобран: {err}");
				HashMap::new()
			})
	})
}

#[derive(serde::Deserialize)]
struct CatalogFile {
	#[serde(default)]
	sets: Catalog,
}

/// Lookup по готовому каталогу: точная версия, иначе первая. Тултип —
/// локализованное имя базовой роли ([`localized_title`]) или приличное
/// имя набора (`ewc-2026-gold` → «Ewc 2026 Gold»). `None` — набора нет
/// в каталоге (остаётся иконка роли).
fn lookup(catalog: &Catalog, set_id: &str, version: &str) -> Option<BadgeImage> {
	let versions = catalog.get(set_id)?;
	let url = versions
		.get(version)
		.or_else(|| versions.values().next())?
		.clone();
	Some(BadgeImage {
		cache_id: crate::chat::models::badge_cache_id(&url),
		url,
		title: localized_title(set_id).unwrap_or_else(|| pretty_set_name(set_id)),
	})
}

/// Локализованное название для глобальных ролей из каталога: срез
/// перекрывает их официальными картинками, и сырой тултип
/// «Broadcaster (channel owner)» из `chat.role.*` — то, что нужно.
fn localized_title(set_id: &str) -> Option<String> {
	let key = match set_id {
		"broadcaster" => "chat.role.broadcaster",
		"moderator" => "chat.role.moderator",
		"vip" => "chat.role.vip",
		"premium" => "chat.role.premium",
		"founder" => "chat.role.founder",
		"bot-badge" => "chat.role.bot",
		"partner" => "chat.role.partner",
		"turbo" => "chat.role.turbo",
		_ => return None,
	};
	Some(t!(key).to_string())
}

/// Картинка сезонного/ивентового бейджа из встроенного срезa
/// (офлайн-фолбэк, когда живой каталог не скачался).
pub fn resolve(set_id: &str, version: &str) -> Option<BadgeImage> {
	lookup(embedded(), set_id, version)
}

/// Картинка из живого каталога состояния (свежее встроенного).
pub fn runtime_lookup(catalog: &Catalog, set_id: &str, version: &str) -> Option<BadgeImage> {
	lookup(catalog, set_id, version)
}

/// Разобрать сырой JSON трекера → только официальные CDN-URL;
/// [`EXCLUDED_SETS`] пропускаются, версии без официального URL
/// отбраковываются. Битый JSON — пустой каталог (WARN).
pub fn normalize(tracker_json: &str) -> Catalog {
	#[derive(serde::Deserialize)]
	struct TrackerVersion {
		#[serde(default)]
		id: String,
		#[serde(default, rename = "image_url_2x")]
		url_2x: Option<String>,
		#[serde(default, rename = "image_url_1x")]
		url_1x: Option<String>,
		#[serde(default, rename = "image_url_4x")]
		url_4x: Option<String>,
	}
	#[derive(serde::Deserialize)]
	struct TrackerSet {
		set_id: String,
		#[serde(default)]
		versions: Vec<TrackerVersion>,
	}
	#[derive(serde::Deserialize)]
	struct Tracker {
		#[serde(default, rename = "global")]
		sets: Vec<TrackerSet>,
	}

	let official = |url: &Option<String>| -> Option<String> {
		url.as_ref()
			.filter(|url| url.starts_with("https://static-cdn.jtvnw.net/"))
			.cloned()
	};

	let Ok(parsed) = serde_json::from_str::<Tracker>(tracker_json) else {
		tracing::warn!("[twitch.badges] JSON трекера не разобран — смена формата?");
		return HashMap::new();
	};

	let mut catalog = HashMap::new();
	for set in parsed.sets {
		if EXCLUDED_SETS.contains(&set.set_id.as_str()) {
			continue;
		}
		let mut versions = HashMap::new();
		for version in set.versions {
			if let Some(url) = official(&version.url_2x)
				.or_else(|| official(&version.url_1x))
				.or_else(|| official(&version.url_4x))
			{
				versions.insert(version.id, url);
			}
		}
		if !versions.is_empty() {
			catalog.insert(set.set_id, versions);
		}
	}
	catalog
}

/// Скачать свежий каталог трекера (токен не нужен). `None` — сеть,
/// пустой или неофициальный ответ: остаётся встроенный срез.
pub async fn fetch_runtime() -> Option<Catalog> {
	// B9: клиент с таймаутом вместо reqwest::get (без таймаута вообще):
	// зависание DNS/TLS не подвешивает фоновую загрузку каталога.
	// Общий клиент придёт с DI-рефакторингом.
	let http = match reqwest::Client::builder()
		.timeout(Duration::from_secs(15))
		.build()
	{
		Ok(http) => http,
		Err(err) => {
			tracing::warn!(%err, "[twitch.badges] клиент не собран — каталог не скачан");
			return None;
		}
	};
	let response = match http.get(TRACKER_URL).send().await {
		Ok(response) => response,
		Err(err) => {
			tracing::warn!(url = TRACKER_URL, %err, "[twitch.badges] каталог не скачан");
			return None;
		}
	};
	let body = match response.text().await {
		Ok(body) => body,
		Err(err) => {
			tracing::warn!(url = TRACKER_URL, %err, "[twitch.badges] тело каталога не прочитано");
			return None;
		}
	};
	let catalog = normalize(&body);
	if catalog.is_empty() {
		tracing::warn!("[twitch.badges] каталог трекера пуст — смена формата?");
		return None;
	}
	Some(catalog)
}

/// `ewc-2026-gold` → «Ewc 2026 Gold»: слова через дефис/подчёркивание
/// с заглавной буквы, числовые куски без изменений.
fn pretty_set_name(set_id: &str) -> String {
	set_id
		.split(['-', '_'])
		.map(|word| {
			let mut chars = word.chars();
			match chars.next() {
				Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
				None => String::new(),
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn seasonal_badges_resolve_from_embedded_catalog() {
		// Запрос 2026-12-21: EWC 2026 — официальный CDN URL из каталога
		// (UUID сверен пользователем на живом чате).
		let image = resolve("ewc-2026-gold", "1").expect("EWC 2026 в каталоге");
		assert!(
			image
				.url
				.starts_with("https://static-cdn.jtvnw.net/badges/v1/aa891ef7"),
			"официальный CDN: {}",
			image.url
		);

		// Ручная проверка пользователя: GLHF Pledge (UUID не в трекере —
		// добавлен в фикстуру руками).
		let image = resolve("glhf-pledge", "1").expect("GLHF Pledge в каталоге");
		assert!(image.url.contains("3158e758-3cb4-43c5-94b3-7639810451c5"));
		assert_eq!(image.title, "Glhf Pledge");

		// Ручная проверка пользователя: Raging Wolf Helm.
		let image = resolve("raging-wolf-helm", "1").expect("Raging Wolf Helm в каталоге");
		assert!(image.url.contains("3ff668be-59a3-4e3e-96af-e6b2908b3171"));
		assert_eq!(image.title, "Raging Wolf Helm");

		// Ручная проверка пользователя: Twitch Recap 2024 (в трекере у
		// набора пустой URL — добавлен в фикстуру руками).
		let image = resolve("twitch-recap-2024", "1").expect("Recap 2024 в каталоге");
		assert!(image.url.contains("72f2a6ac-3d9b-4406-b9e9-998b27182f61"));
		assert_eq!(image.title, "Twitch Recap 2024");

		// Глобальные роли с постоянными UUID (шпаргалка Schkullie +
		// проверка пользователя): moderator/broadcaster/premium —
		// официальные картинки вместо иконок, тултип локализован.
		let moderator = resolve("moderator", "1").expect("модератор в каталоге");
		assert!(
			moderator
				.url
				.contains("3267646d-33f0-4b17-b3df-f923a41db1d0")
		);
		assert_eq!(moderator.title, "Moderator");
		assert!(
			resolve("broadcaster", "1")
				.expect("broadcaster в каталоге")
				.url
				.contains("5527c58c")
		);
		assert!(
			resolve("premium", "1")
				.expect("premium в каталоге")
				.url
				.contains("bbbe0db0")
		);

		// Пользовательские находки: glitchcon2020, recap-2023, bot-badge.
		assert!(
			resolve("glitchcon2020", "1")
				.expect("glitchcon2020")
				.url
				.contains("1d4b03b9")
		);
		assert!(
			resolve("twitch-recap-2023", "1")
				.expect("recap-2023")
				.url
				.contains("4d9e9812")
		);
		let bot = resolve("bot-badge", "1").expect("bot-badge");
		assert!(bot.url.contains("3ffa9565"));
		assert_eq!(bot.title, "Bot");

		// Stream Database (2026-12-21): partner/turbo/vip/recap-2025 —
		// наборы, которых не было в срезa трекера.
		let partner = resolve("partner", "1").expect("partner в каталоге");
		assert!(partner.url.contains("d12a2e27-16f6-41d0-ab77-b780518f00a3"));
		assert_eq!(partner.title, "Twitch Partner");
		assert!(
			resolve("turbo", "1")
				.expect("turbo в каталоге")
				.url
				.contains("bd444ec6")
		);
		assert!(
			resolve("vip", "1")
				.expect("vip в каталоге")
				.url
				.contains("b817aba4")
		);
		assert!(
			resolve("twitch-recap-2025", "1")
				.expect("recap-2025")
				.url
				.contains("48b26ab3")
		);

		// Битсы: точная версия 1000000 и фолбэк на первую.
		assert!(resolve("bits", "1000000").is_some());
		assert!(resolve("bits", "2").is_some());

		// Неизвестная версия набора — деградация на первую версию.
		let image = resolve("ewc-2026-gold", "99").expect("фолбэк на первую версию");
		assert!(image.url.contains("aa891ef7"));

		// Незнакомый набор — None (остаётся иконка роли).
		assert!(resolve("такого-набора-нет", "1").is_none());
	}

	#[test]
	fn pretty_set_name_capitalizes_words_keeps_numbers() {
		assert_eq!(pretty_set_name("ewc-2026-gold"), "Ewc 2026 Gold");
		assert_eq!(pretty_set_name("glhf-pledge"), "Glhf Pledge");
		assert_eq!(pretty_set_name(""), "");
	}

	#[test]
	fn normalize_keeps_official_urls_and_drops_excluded_sets() {
		// Живой каталог (запрос 2026-12-21): официальный URL остаётся,
		// ibb-перезаливы отбраковываются, базовые наборы пропускаются.
		let tracker = serde_json::json!({
			"global": [
				{
					"set_id": "ewc-2026-gold",
					"versions": [{"id": "1", "image_url_2x":
						"https://static-cdn.jtvnw.net/badges/v1/aa891ef7/3"}]
				},
				{
					"set_id": "subscriber",
					"versions": [{"id": "1", "image_url_2x":
						"https://static-cdn.jtvnw.net/badges/v1/other/3"}]
				},
				{
					"set_id": "rehosted-only",
					"versions": [{"id": "1", "image_url_2x": "https://i.ibb.co/x.png"}]
				}
			]
		});
		let catalog = normalize(&tracker.to_string());
		assert!(catalog.contains_key("ewc-2026-gold"));
		assert!(
			!catalog.contains_key("subscriber"),
			"базовый набор исключён"
		);
		assert!(
			!catalog.contains_key("rehosted-only"),
			"перезалив отбракован"
		);
		assert_eq!(
			catalog["ewc-2026-gold"]["1"],
			"https://static-cdn.jtvnw.net/badges/v1/aa891ef7/3"
		);

		// Битый JSON — пустой каталог, не паника.
		assert!(normalize("<html>502</html>").is_empty());
	}

	#[test]
	fn runtime_lookup_reads_state_catalog() {
		// Картинка из живого каталога состояния: точная версия и фолбэк.
		let mut catalog: Catalog = HashMap::new();
		catalog.insert(
			"ewc-2026-gold".to_owned(),
			[(
				"1".to_owned(),
				"https://static-cdn.jtvnw.net/badges/v1/aa891ef7/3".to_owned(),
			)]
			.into_iter()
			.collect(),
		);
		let image = runtime_lookup(&catalog, "ewc-2026-gold", "1").expect("версия найдена");
		assert_eq!(image.title, "Ewc 2026 Gold");
		assert!(runtime_lookup(&catalog, "ewc-2026-gold", "99").is_some());
		assert!(runtime_lookup(&catalog, "нет", "1").is_none());
	}
}
