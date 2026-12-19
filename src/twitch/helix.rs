//! Helix REST-клиент Twitch (`api.twitch.tv/helix`) — данные досье
//! зрителя (Task 17, Фаза 4; контракты — `docs/integrations.md` §2.2).
//!
//! Аутентификация: `Client-Id` + app/user OAuth-токен из файла настроек
//! `<config_dir>/povly-stream/twitch.json` с правами 0600. Токен и
//! заголовки никогда не попадают в логи — маска `<redacted>`
//! (docs/integrations.md §9).
//!
//! Rate limit Helix (~800 очков/мин на токен): 429 — типизированная
//! ошибка [`HelixError::RateLimited`] с `Retry-After`; автоматических
//! повторов нет — решение о повторе за вызывающим кодом.
//!
//! Для `moderation/banned` нужен user-токен со scope
//! `moderator:read:banned_users` (пользователь — модератор канала);
//! для `users` и `chat/badges/*` (Task 18 — картинки бейджей) достаточно
//! любого валидного токена.
//!
//! Логирование (требования задачи): `[twitch.helix]` DEBUG запросы
//! (endpoint + числа параметров/результатов); WARN 429; ERROR HTTP.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::chat::models::{BadgeSet, BadgeVersion};

/// Базовый URL Helix REST API.
const HELIX_BASE: &str = "https://api.twitch.tv/helix";
/// Имя файла учётных данных внутри `<config_dir>/povly-stream/`.
const CREDENTIALS_FILE: &str = "twitch.json";
/// Максимум идентификаторов в одном запросе (доки Helix: `users` — до
/// 100 параметров login/id суммарно; `moderation/banned` — до 100 user_id).
const MAX_BATCH: usize = 100;

/// Ошибки Helix-клиента. Типизированные (Task 17): вызывающий код
/// различает 401/429/прочие статусы без парсинга строк.
#[derive(Debug, Error)]
pub enum HelixError {
	#[error("учётные данные не настроены: не задано поле «{0}»")]
	MissingCredentials(&'static str),
	/// Только unix: файл с токеном читается группой/прочими.
	#[error("небезопасные права файла {0}: нужны 0600 (доступ только у владельца)")]
	InsecurePermissions(PathBuf),
	#[error("не удалось определить каталог конфигурации (dirs::config_dir)")]
	NoConfigDir,
	#[error("пустой запрос: укажите хотя бы один идентификатор")]
	EmptyQuery,
	#[error("слишком большой пакет: {got} (лимит Helix {max})")]
	BatchTooLarge { max: usize, got: usize },
	#[error("требуется авторизация (401): токен недействителен или не хватает scope")]
	Unauthorized,
	#[error("rate limit Helix (429){}", retry_note(.retry_after))]
	RateLimited { retry_after: Option<Duration> },
	#[error("HTTP {status}: {body}")]
	Api { status: u16, body: String },
	#[error("ошибка сети: {0}")]
	Network(String),
	#[error("не удалось разобрать ответ Helix: {0}")]
	Parse(String),
	#[error("ошибка файловой системы: {0}")]
	Io(#[from] std::io::Error),
	#[error("ошибка разбора файла учётных данных: {0}")]
	Serialization(#[from] serde_json::Error),
}

/// Дополнение текста ошибки 429: срок повторной попытки, если известен.
fn retry_note(retry_after: &Option<Duration>) -> String {
	retry_after
		.map(|delay| format!(", повторить через {delay:?}"))
		.unwrap_or_default()
}

/// Нормализация токена: снять пробелы по краям и ведущий префикс
/// `oauth:` (формат IRC-логинов; заголовку Bearer он не нужен).
/// Чистая функция — покрывается тестами (Task 20).
fn normalize_token(raw: &str) -> String {
	let trimmed = raw.trim();
	trimmed.strip_prefix("oauth:").unwrap_or(trimmed).to_owned()
}

/// JSON-файл учётных данных. Содержимое секрета — не логировать и
/// не печатать (serde-структура без Debug).
#[derive(Serialize, Deserialize)]
struct CredentialsFile {
	client_id: String,
	token: String,
}

/// Учётные данные Helix: `Client-Id` + OAuth-токен (app или user).
///
/// Токен — секрет: `Debug` и логи показывают маску `<redacted>`;
/// хранение — файл 0600 ([`HelixCredentials::load`]/[`HelixCredentials::save`]).
/// `Clone` — для клиентов-потребителей (EventSub держит свою копию).
#[derive(Clone)]
pub struct HelixCredentials {
	client_id: String,
	token: String,
}

impl HelixCredentials {
	/// Данные из уже полученных значений (поля не логировать).
	pub fn new(client_id: impl Into<String>, token: impl Into<String>) -> Self {
		Self {
			client_id: client_id.into(),
			token: token.into(),
		}
	}

	pub fn client_id(&self) -> &str {
		&self.client_id
	}

	/// OAuth-токен для заголовка `Authorization: Bearer …`.
	/// Назначение — только HTTP-запросы; никогда не логировать.
	pub fn token(&self) -> &str {
		&self.token
	}

	/// Путь файла учётных данных.
	fn path() -> Result<PathBuf, HelixError> {
		let dir = dirs::config_dir().ok_or(HelixError::NoConfigDir)?;
		Ok(dir.join("povly-stream").join(CREDENTIALS_FILE))
	}

	/// Проверка прав файла (unix): владелец — чтение/запись, группа и
	/// прочие — ничего. Нарушение — отказ использовать токен.
	#[cfg(unix)]
	fn check_permissions(path: &Path) -> Result<(), HelixError> {
		use std::os::unix::fs::PermissionsExt as _;

		let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
		if mode & 0o077 != 0 {
			let mode_octal = format!("{mode:o}");
			tracing::warn!(
				path = %path.display(),
				mode = %mode_octal,
				"[twitch.helix] права файла учётных данных шире 0600 — отказ"
			);
			return Err(HelixError::InsecurePermissions(path.to_owned()));
		}
		Ok(())
	}

	/// Не-unix платформы (Windows/macOS-файловые права иные): без проверки.
	#[cfg(not(unix))]
	fn check_permissions(_path: &Path) -> Result<(), HelixError> {
		Ok(())
	}

	/// Прочитать учётные данные из файла настроек (0600).
	/// Ведущий префикс `oauth:` у токена снимается: он встречается в
	/// IRC-форматах логинов, заголовку Bearer не нужен.
	pub fn load() -> Result<Self, HelixError> {
		let path = Self::path()?;
		Self::check_permissions(&path)?;

		let raw = std::fs::read_to_string(&path)?;
		let file: CredentialsFile = serde_json::from_str(&raw)?;

		let client_id = file.client_id.trim().to_owned();
		let token = normalize_token(&file.token);

		if client_id.is_empty() {
			return Err(HelixError::MissingCredentials("client_id"));
		}
		if token.is_empty() {
			return Err(HelixError::MissingCredentials("token"));
		}

		tracing::debug!(
			path = %path.display(),
			"[twitch.helix] учётные данные загружены (токен: <redacted>)"
		);
		Ok(Self { client_id, token })
	}

	/// Сохранить учётные данные в файл настроек с правами 0600 (unix;
	/// на прочих платформах — стандартные права файла). Каталогу — 0700.
	pub fn save(&self) -> Result<PathBuf, HelixError> {
		let path = Self::path()?;
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)?;
			#[cfg(unix)]
			{
				// Task 12: широкий каталог с токеном — заметная дыра;
				// не глотаем ошибку выставления 0700.
				use std::os::unix::fs::PermissionsExt as _;
				if let Err(err) =
					std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
				{
					tracing::warn!(
						path = %parent.display(),
						%err,
						"[twitch.helix] не удалось выставить 0700 на каталог с токеном"
					);
				}
			}
		}

		let json = serde_json::to_string_pretty(&CredentialsFile {
			client_id: self.client_id.clone(),
			token: self.token.clone(),
		})?;

		#[cfg(unix)]
		{
			use std::io::Write as _;
			use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

			let mut file = std::fs::OpenOptions::new()
				.write(true)
				.create(true)
				.truncate(true)
				.mode(0o600)
				.open(&path)?;
			file.write_all(json.as_bytes())?;
			// mode() применяется только при создании: существующий файл
			// с более широкими правами принудительно сужаем.
			std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
		}
		#[cfg(not(unix))]
		std::fs::write(&path, json)?;

		tracing::info!(
			path = %path.display(),
			"[twitch.helix] учётные данные сохранены (0600)"
		);
		Ok(path)
	}
}

/// Маска токена в Debug: секрет не должен попадать в дампы/паники.
impl fmt::Debug for HelixCredentials {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("HelixCredentials")
			.field("client_id", &self.client_id)
			.field("token", &"<redacted>")
			.finish()
	}
}

/// Профиль пользователя Twitch: элемент `data` ответа `GET /helix/users`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TwitchUser {
	pub id: String,
	pub login: String,
	#[serde(rename = "display_name")]
	pub display: String,
	/// Дата создания аккаунта (RFC3339, например `2016-12-14T20:32:28Z`).
	#[serde(rename = "created_at")]
	pub created_at: String,
	#[serde(default)]
	pub description: String,
	#[serde(rename = "profile_image_url", default)]
	pub profile_image_url: String,
}

impl TwitchUser {
	/// Дата создания `YYYY-MM-DD` — первые 10 символов RFC3339.
	/// Возвращается только строка формы `####-##-##`: неожиданный
	/// формат (короткая/не-датная метка) даёт пустую строку, а не мусор.
	/// Полная метка — [`Self::created_at`].
	pub fn created_date(&self) -> &str {
		let candidate = self.created_at.get(..10).unwrap_or_default();
		let bytes = candidate.as_bytes();
		let looks_like_date = bytes.len() == 10
			&& bytes.iter().enumerate().all(|(index, byte)| match index {
				4 | 7 => *byte == b'-',
				_ => byte.is_ascii_digit(),
			});
		if looks_like_date { candidate } else { "" }
	}
}

/// Бан/таймаут: элемент `data` ответа `GET /helix/moderation/banned`
/// (нужен user-токен модератора: подключение банов в карточке зрителя —
/// фаза авторизации; типизированный API остаётся в клиенте).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BannedUser {
	/// Забаненный пользователь.
	#[serde(rename = "user_id")]
	pub user_id: String,
	#[serde(rename = "user_login")]
	pub login: String,
	#[serde(rename = "user_name")]
	pub display: String,
	/// Конец таймаута (RFC3339); пустая строка — постоянный бан.
	#[serde(rename = "expires_at", default)]
	pub expires_at: String,
	/// Когда выдан (RFC3339).
	#[serde(rename = "created_at", default)]
	pub created_at: String,
	#[serde(default)]
	pub reason: String,
}

impl BannedUser {
	/// Постоянный бан (срока окончания нет).
	#[allow(dead_code)]
	pub fn is_permanent(&self) -> bool {
		self.expires_at.is_empty()
	}
}

/// Ответ `GET /helix/users`: массив `data` (пагинация досье пока не
/// нужна — фильтры запросов покрывают карточку зрителя).
#[derive(Debug, Deserialize)]
struct UsersResponse {
	data: Vec<TwitchUser>,
}

/// Ответ `GET /helix/moderation/banned` (фаза авторизации — см.
/// `BannedUser`).
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
struct BannedResponse {
	data: Vec<BannedUser>,
}

/// Ответ `GET /helix/chat/badges/{global,broadcaster}` (Task 18).
#[derive(Debug, Deserialize)]
struct BadgesResponse {
	data: Vec<BadgeSetWire>,
}

/// Набор бейджей: элемент `data` ответа `chat/badges/*`.
#[derive(Debug, Deserialize)]
struct BadgeSetWire {
	set_id: String,
	versions: Vec<BadgeVersionWire>,
}

/// Версия бейджа: картинки трёх масштабов + тултип (`title`).
#[derive(Debug, Deserialize)]
struct BadgeVersionWire {
	id: String,
	#[serde(rename = "image_url_1x")]
	_image_url_1x: String,
	#[serde(rename = "image_url_2x")]
	image_url_2x: String,
	#[serde(rename = "image_url_4x")]
	_image_url_4x: String,
	#[serde(default)]
	title: String,
}

/// Маппинг провода → доменный набор (chat::models, Task 18): URL
/// рендер-масштаба 2x (строка чата 28px — хватает и на HiDPI, паттерн
/// смайлов `emote_element`).
impl From<BadgeSetWire> for BadgeSet {
	fn from(wire: BadgeSetWire) -> Self {
		Self {
			set_id: wire.set_id,
			versions: wire
				.versions
				.into_iter()
				.map(|version| BadgeVersion {
					id: version.id,
					url: version.image_url_2x,
					title: version.title,
				})
				.collect(),
		}
	}
}

/// Helix REST-клиент: `reqwest::Client` + учётные данные.
/// Методы сетевые — вызывать из фоновых tokio-задач, не из render().
pub struct HelixClient {
	http: reqwest::Client,
	credentials: HelixCredentials,
}

/// Маска учётных данных в Debug (как у [`HelixCredentials`]).
impl fmt::Debug for HelixClient {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("HelixClient")
			.field("credentials", &"<redacted>")
			.finish()
	}
}

impl HelixClient {
	/// Клиент с UA приложения и таймаутом на запрос (паттерн
	/// провайдеров смайлов, `emotes/bttv.rs`). Прод использует
	/// `with_client` с общим HTTP-клиентом из Composition Root.
	#[allow(dead_code)]
	pub fn new(credentials: HelixCredentials) -> Result<Self, HelixError> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build()
			.map_err(|err| {
				tracing::error!(%err, "[twitch.helix] не удалось собрать reqwest::Client");
				HelixError::Network(format!("client: {err}"))
			})?;
		Ok(Self { http, credentials })
	}

	/// Подменить HTTP-клиент (переиспользование, тесты).
	pub fn with_client(http: reqwest::Client, credentials: HelixCredentials) -> Self {
		Self { http, credentials }
	}

	/// GET с заголовками аутентификации → разобранный JSON-ответ.
	/// Статусы 401/429 — типизированные ошибки; прочие не-2xx —
	/// [`HelixError::Api`]. В логи — только endpoint и числа: токен и
	/// заголовки не логируются.
	///
	/// Параметры адресуются через `Url::query_pairs_mut`: в reqwest 0.13
	/// метод `.query()` спрятан за feature `query`, которую проект не
	/// включает (`default-features = false`).
	async fn get_json<T: serde::de::DeserializeOwned>(
		&self,
		endpoint: &str,
		query: &[(&str, &str)],
	) -> Result<T, HelixError> {
		tracing::debug!(endpoint, params = query.len(), "[twitch.helix] запрос");

		let mut url = reqwest::Url::parse(&format!("{HELIX_BASE}{endpoint}")).map_err(|err| {
			tracing::error!(endpoint, %err, "[twitch.helix] не удалось собрать URL");
			HelixError::Network(format!("GET {endpoint}: {err}"))
		})?;
		{
			let mut pairs = url.query_pairs_mut();
			for (key, value) in query {
				pairs.append_pair(key, value);
			}
		}

		let response = self
			.http
			.get(url)
			.header("Client-Id", self.credentials.client_id())
			.header(
				"Authorization",
				format!("Bearer {}", self.credentials.token()),
			)
			.send()
			.await
			.map_err(|err| {
				tracing::error!(endpoint, %err, "[twitch.helix] ошибка сети");
				HelixError::Network(format!("GET {endpoint}: {err}"))
			})?;

		let status = response.status();

		if status.as_u16() == 429 {
			let retry_after = response
				.headers()
				.get("Retry-After")
				.and_then(|value| value.to_str().ok())
				.and_then(|value| value.trim().parse::<u64>().ok())
				.map(Duration::from_secs);
			tracing::warn!(
				endpoint,
				retry_after = ?retry_after,
				"[twitch.helix] 429 rate-limit"
			);
			return Err(HelixError::RateLimited { retry_after });
		}

		let body = response.text().await.map_err(|err| {
			tracing::error!(endpoint, %err, "[twitch.helix] не удалось прочитать тело ответа");
			HelixError::Network(format!("GET {endpoint}: {err}"))
		})?;

		if status.as_u16() == 401 {
			tracing::error!(
				endpoint,
				"[twitch.helix] 401 — токен недействителен или не хватает scope"
			);
			return Err(HelixError::Unauthorized);
		}
		if !status.is_success() {
			// Тело ошибки Twitch содержит причину — в лог уходит укороченный
			// фрагмент (заголовки с токеном в логи не попадают никогда).
			let fragment: String = body.chars().take(200).collect();
			tracing::error!(
				endpoint,
				status = status.as_u16(),
				body = %fragment,
				"[twitch.helix] HTTP-ошибка"
			);
			return Err(HelixError::Api {
				status: status.as_u16(),
				body: fragment,
			});
		}

		let parsed = serde_json::from_str::<T>(&body).map_err(|err| {
			tracing::error!(endpoint, %err, "[twitch.helix] не удалось разобрать JSON");
			HelixError::Parse(format!("GET {endpoint}: {err}"))
		})?;

		Ok(parsed)
	}

	/// Профили пользователей: `GET /helix/users` по логинам и/или id
	/// (суммарно до [`MAX_BATCH`]). Возвращает найденных — несуществующие
	/// Helix просто не включает в `data`.
	pub async fn users(
		&self,
		logins: &[&str],
		ids: &[&str],
	) -> Result<Vec<TwitchUser>, HelixError> {
		if logins.is_empty() && ids.is_empty() {
			return Err(HelixError::EmptyQuery);
		}
		let total = logins.len() + ids.len();
		if total > MAX_BATCH {
			return Err(HelixError::BatchTooLarge {
				max: MAX_BATCH,
				got: total,
			});
		}

		let mut query = Vec::with_capacity(total);
		for login in logins {
			query.push(("login", *login));
		}
		for id in ids {
			query.push(("id", *id));
		}

		let users = self
			.get_json::<UsersResponse>("/helix/users", &query)
			.await?
			.data;
		tracing::debug!(count = users.len(), "[twitch.helix] профили получены");
		Ok(users)
	}

	/// Владелец токена: `GET /helix/users` без параметров возвращает
	/// пользователя самого токена. Нужен как `moderator_user_id` в
	/// подписках EventSub (Task 18).
	pub async fn me(&self) -> Result<TwitchUser, HelixError> {
		let users = self
			.get_json::<UsersResponse>("/helix/users", &[])
			.await?
			.data;
		let user = users
			.into_iter()
			.next()
			.ok_or_else(|| HelixError::Parse("GET /helix/users: пустой data".to_owned()))?;
		tracing::debug!(login = %user.login, "[twitch.helix] владелец токена определён");
		Ok(user)
	}

	/// Баны/таймауты канала: `GET /helix/moderation/banned`.
	/// Нужен user-токен со scope `moderator:read:banned_users` —
	/// пользователь должен быть модератором канала `broadcaster_id`.
	/// `user_ids` пуст → первая страница всех банов канала; иначе —
	/// фильтр по указанным (до [`MAX_BATCH`]). Вызывается с фазы
	/// авторизации (см. [`BannedUser`]).
	#[allow(dead_code)]
	pub async fn banned_users(
		&self,
		broadcaster_id: &str,
		user_ids: &[&str],
	) -> Result<Vec<BannedUser>, HelixError> {
		if broadcaster_id.trim().is_empty() {
			return Err(HelixError::EmptyQuery);
		}
		if user_ids.len() > MAX_BATCH {
			return Err(HelixError::BatchTooLarge {
				max: MAX_BATCH,
				got: user_ids.len(),
			});
		}

		let mut query = vec![("broadcaster_id", broadcaster_id)];
		for user_id in user_ids {
			query.push(("user_id", *user_id));
		}

		let banned = self
			.get_json::<BannedResponse>("/helix/moderation/banned", &query)
			.await?
			.data;
		tracing::debug!(count = banned.len(), "[twitch.helix] bans получены");
		Ok(banned)
	}

	/// Глобальные наборы бейджей: `GET /helix/chat/badges/global`
	/// (Task 18) — общие для всех каналов (moderator, vip, subscriber…).
	pub async fn global_chat_badges(&self) -> Result<Vec<BadgeSet>, HelixError> {
		let data = self
			.get_json::<BadgesResponse>("/helix/chat/badges/global", &[])
			.await?
			.data;
		let sets: Vec<BadgeSet> = data.into_iter().map(Into::into).collect();
		tracing::debug!(
			count = sets.len(),
			"[twitch.helix] глобальные бейджи загружены"
		);
		Ok(sets)
	}

	/// Канальные наборы бейджей: `GET /helix/chat/badges/broadcaster`
	/// (Task 18) — канальные перекрывают глобальные (контракт Helix).
	pub async fn channel_chat_badges(
		&self,
		broadcaster_id: &str,
	) -> Result<Vec<BadgeSet>, HelixError> {
		if broadcaster_id.trim().is_empty() {
			return Err(HelixError::EmptyQuery);
		}
		let query = [("broadcaster_id", broadcaster_id)];
		let data = self
			.get_json::<BadgesResponse>("/helix/chat/badges/broadcaster", &query)
			.await?
			.data;
		let sets: Vec<BadgeSet> = data.into_iter().map(Into::into).collect();
		tracing::debug!(
			broadcaster_id,
			count = sets.len(),
			"[twitch.helix] канальные бейджи загружены"
		);
		Ok(sets)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const USERS: &str = include_str!("tests/fixtures/helix-users.json");
	/// Фикстура `chat/badges/global` (Task 18): глобальные наборы с
	/// тирами сабов и неизвестным набором (`hype-train`) — толерантность.
	const BADGES: &str = include_str!("tests/fixtures/helix-badges.json");

	#[test]
	fn users_fixture_parses_and_maps_fields() {
		let response: UsersResponse = serde_json::from_str(USERS).expect("фикстура валидна");
		assert_eq!(response.data.len(), 2, "обе записи разобраны");

		let first = &response.data[0];
		assert_eq!(first.id, "141981764");
		assert_eq!(first.login, "twitchdev");
		assert_eq!(first.display, "TwitchDev");
		assert_eq!(first.created_at, "2016-12-14T20:32:28Z");
		assert_eq!(
			first.created_date(),
			"2016-12-14",
			"первые 10 символов RFC3339"
		);

		// Необязательные поля могут быть пустыми; лишние поля API
		// (view_count, broadcaster_type) serde молча отбрасывает.
		let second = &response.data[1];
		assert_eq!(second.login, "povly");
		assert_eq!(second.profile_image_url, "");
		assert_eq!(second.description, "");
	}

	#[test]
	fn created_date_survives_short_timestamp() {
		let user = TwitchUser {
			id: "1".to_owned(),
			login: "x".to_owned(),
			display: "X".to_owned(),
			created_at: "коротко".to_owned(),
			description: String::new(),
			profile_image_url: String::new(),
		};
		assert_eq!(user.created_date(), "", "не-датный формат → пустая строка");
	}

	#[test]
	fn token_normalization_strips_oauth_prefix_and_spaces() {
		assert_eq!(normalize_token(" oauth:abc123 "), "abc123");
		assert_eq!(normalize_token("abc123"), "abc123");
		assert_eq!(normalize_token("oauth:"), "");
		assert_eq!(normalize_token("  "), "");
	}

	#[test]
	fn typed_error_texts_mention_status() {
		let unauthorized = HelixError::Unauthorized;
		assert!(unauthorized.to_string().contains("401"), "{unauthorized}");

		let limited = HelixError::RateLimited {
			retry_after: Some(Duration::from_secs(7)),
		};
		let text = limited.to_string();
		assert!(text.contains("429"), "{text}");
		assert!(text.contains("7"), "текст содержит Retry-After: {text}");

		let limited_unknown = HelixError::RateLimited { retry_after: None };
		assert!(limited_unknown.to_string().contains("429"));
	}

	#[test]
	fn badges_fixture_parses_and_maps_to_domain() {
		// Task 18: фикстура Helix-ответа → провод → доменный BadgeSet;
		// маппинг берёт image_url_2x и тултип `title`.
		let response: BadgesResponse = serde_json::from_str(BADGES).expect("фикстура валидна");
		let sets: Vec<BadgeSet> = response.data.into_iter().map(Into::into).collect();

		let subscriber = sets
			.iter()
			.find(|set| set.set_id == "subscriber")
			.expect("набор subscriber в фикстуре");
		// Тир саба 12 месяцев — точная версия с тултипом платформы.
		let twelve = subscriber.version("12").expect("версия 12 есть");
		assert_eq!(twelve.title, "Subscriber (Tier 2)");
		let url = &twelve.url;
		assert!(
			url.starts_with("https://static-cdn.jtvnw.net/badges/v1/"),
			"URL 2x из фикстуры: {url}"
		);
		assert!(url.ends_with("/2"), "маппинг берёт масштаб 2x");

		// Неизвестные наборы API не ломают маппинг.
		assert!(sets.iter().any(|set| set.set_id == "hype-train"));
	}

	#[test]
	fn badges_wire_missing_title_defaults_empty() {
		// `title` — необязательное поле провода: без него — пустая строка.
		let wire: BadgesResponse = serde_json::from_str(
			r#"{"data":[{"set_id":"moderator","versions":[{"id":"1",
			"image_url_1x":"https://cdn/m/1","image_url_2x":"https://cdn/m/2",
			"image_url_4x":"https://cdn/m/4"}]}]}"#,
		)
		.expect("минимальный провод разбирается");
		let sets: Vec<BadgeSet> = wire.data.into_iter().map(Into::into).collect();
		let version = &sets[0].versions[0];
		assert_eq!(version.title, "");
		assert_eq!(version.url, "https://cdn/m/2");
	}
}
