//! Модели кадров WS GoodGame (v2): конверт `{type, data}` + данные кадров.
//!
//! Разбор двухступенчатый (как у Kick): конверт в `(kind, Value)`, затем
//! точечный разбор `data` нужного кадра — неизвестные типы не роняют
//! поток (контракт черновика, WARN «смена контракта» в транспорте).
//! Поля с плавающей формой (`premium: 1|true`, `message_id: число|строка`)
//! — толерантные обёртки [`Flag`]/[`JsonId`] с `#[serde(default)]`.

use std::collections::HashMap;

use serde::Deserialize;

/// Конверт кадра WS: `{"type": "...", "data": {...}}`.
pub(crate) struct Frame {
	pub kind: String,
	pub data: serde_json::Value,
}

impl Frame {
	/// Разбор текстового кадра; мусор → `None` (DEBUG в транспорте).
	pub fn parse(text: &str) -> Option<Self> {
		let value: serde_json::Value = serde_json::from_str(text).ok()?;
		let kind = value.get("type")?.as_str()?.to_owned();
		let data = value
			.get("data")
			.cloned()
			.unwrap_or(serde_json::Value::Null);
		Some(Self { kind, data })
	}
}

/// Толерантный флаг: JSON `true|1` → `true`, остальное → `false`
/// (v2 шлёт числа в одних кадрах и bool в других — проба 2026-12-25).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flag(pub bool);

impl<'de> Deserialize<'de> for Flag {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		let value = serde_json::Value::deserialize(deserializer)?;
		let flag = match value {
			serde_json::Value::Bool(b) => b,
			serde_json::Value::Number(n) => n.as_u64().unwrap_or(0) > 0,
			_ => false,
		};
		Ok(Flag(flag))
	}
}

/// Толерантный id: JSON число или строка → строка (`message_id`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct JsonId(pub String);

impl<'de> Deserialize<'de> for JsonId {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		let value = serde_json::Value::deserialize(deserializer)?;
		let id = match value {
			serde_json::Value::String(s) => s,
			serde_json::Value::Number(n) => n.to_string(),
			_ => String::new(),
		};
		Ok(JsonId(id))
	}
}

/// Данные кадра `message` (и элементов `channel_history.messages`).
/// Ненужные поля serde игнорирует; разбор только используемого.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct GgMessageData {
	#[serde(default)]
	pub channel_id: String,
	#[serde(default)]
	pub user_id: u64,
	#[serde(default)]
	pub user_name: String,
	#[serde(default)]
	pub user_rights: u32,
	#[serde(default)]
	pub premium: Flag,
	#[serde(default)]
	pub staff: Flag,
	/// Идентификатор супер-статуса (класс иконки веб-чата: top1, star, staff…).
	#[serde(default)]
	pub icon: Option<String>,
	/// Каналы, где пользователь премиум («0» — глобальный GG+).
	#[serde(default)]
	pub premiums: Vec<String>,
	/// Уровень поддержки по каналам (paymentsAll: channel → tier).
	#[serde(default, rename = "paymentsAll")]
	pub payments_all: HashMap<String, u64>,
	#[serde(default)]
	pub color: Option<String>,
	#[serde(default)]
	pub message_id: JsonId,
	#[serde(default)]
	pub text: String,
}

/// Данные кадра `success_join` ( handshake: канал подключён).
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct GgJoinData {
	#[serde(default)]
	pub channel_key: Option<String>,
	#[serde(default)]
	pub channel_name: Option<String>,
}

#[cfg(test)]
mod tests {
	use super::{Flag, Frame, GgMessageData, JsonId};

	/// Живой кадр (проба 2026-12-25, канал KinoZALL).
	const MESSAGE: &str = r#"{"type":"message","data":{"channel_id":"221231","user_id":1733464,"user_name":"bems_","user_rights":0,"premium":1,"premiums":["0"],"staff":0,"color":"premium","icon":"ggplus","role":"","mobile":0,"payments":0,"gg_plus_tier":4,"isStatus":0,"message_id":1798201897326,"timestamp":1798201896,"text":"ну по факту"}}"#;

	#[test]
	fn frame_parse_extracts_kind_and_data() {
		let frame = Frame::parse(MESSAGE).expect("кадр разобран");
		assert_eq!(frame.kind, "message");
		assert_eq!(frame.data["user_name"], "bems_");
	}

	#[test]
	fn frame_parse_rejects_garbage() {
		assert!(Frame::parse("not json").is_none());
		assert!(Frame::parse(r#"{"data":{}}"#).is_none(), "нет type");
	}

	#[test]
	fn message_data_maps_tolerant_fields() {
		let frame = Frame::parse(MESSAGE).expect("кадр разобран");
		let data: GgMessageData = serde_json::from_value(frame.data).expect("data разобран");
		assert_eq!(data.user_name, "bems_");
		assert_eq!(data.message_id, JsonId("1798201897326".to_owned()));
		assert_eq!(data.premium, Flag(true));
		assert_eq!(data.staff, Flag(false));
		assert_eq!(data.color.as_deref(), Some("premium"));
		assert_eq!(data.text, "ну по факту");
	}

	#[test]
	fn message_data_defaults_on_missing_fields() {
		let data: GgMessageData = serde_json::from_value(serde_json::json!({"text": "минимум"}))
			.expect("минимум разобран");
		assert_eq!(data.user_rights, 0);
		assert_eq!(data.premium, Flag(false));
		assert_eq!(data.message_id, JsonId(String::new()));
	}
}
