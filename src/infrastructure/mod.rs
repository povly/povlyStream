//! Кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest,
//! открытие ссылок в системном браузере, проверка обновлений.

pub mod http_client;
pub mod logging;
pub mod opener;
pub mod update_check;
pub mod updater;
