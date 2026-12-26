//! Кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest,
//! общие пути и сборка HTTP-клиентов, открытие ссылок в системном
//! браузере, проверка обновлений, спавн дочерних процессов без
//! консольных окон (Windows), авто-тюнинг glibc malloc (Linux).

pub(crate) mod config;
pub mod http;
pub mod http_client;
pub mod logging;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod malloc_tune;
pub mod opener;
pub mod paths;
pub mod process;
pub mod update_check;
pub mod updater;
pub(crate) mod ws;

pub use process::{no_window, no_window_tokio};
