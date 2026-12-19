//! Кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest,
//! открытие ссылок в системном браузере.

pub mod http_client;
pub mod logging;
pub mod opener;
