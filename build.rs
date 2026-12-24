//! Сборочные хуки povly-stream.
//!
//! Windows: вшить иконку и VERSIONINFO в exe из packaging/windows/*.rc
//! (rc.exe резолвит пути от корня репозитория — cwd сборочного скрипта).
//! На прочих целях проверка цели делает хук явным no-op.

fn main() {
	// Ассеты оверлея вшиваются rust-embed (src/assets.rs): без этого
	// указания cargo не пересобирает крейт при правке overlay-ui/*.html|css|js
	// и assets/overlay/presets/*.json — в бинарнике оставался старый контент
	// (фидбек 2026-12-24: «перез собрал и всё также»).
	println!("cargo:rerun-if-changed=assets");
	println!("cargo:rerun-if-changed=overlay-ui");

	if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
		embed_resource::compile("packaging/windows/povly-stream.rc", embed_resource::NONE)
			.manifest_optional()
			.unwrap();
	}
}
