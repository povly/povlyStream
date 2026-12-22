//! Кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest,
//! открытие ссылок в системном браузере, проверка обновлений,
//! спавн дочерних процессов без консольных окон (Windows).

pub mod http_client;
pub mod logging;
pub mod opener;
pub mod process;
pub mod update_check;
pub mod updater;

pub use process::{no_window, no_window_tokio};
