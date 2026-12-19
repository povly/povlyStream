//! Сборочные хуки povly-stream.
//!
//! Windows: вшить иконку и VERSIONINFO в exe из packaging/windows/*.rc
//! (rc.exe резолвит пути от корня репозитория — cwd сборочного скрипта).
//! На прочих целях проверка цели делает хук явным no-op.

fn main() {
	if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
		embed_resource::compile("packaging/windows/povly-stream.rc", embed_resource::NONE)
			.manifest_optional()
			.unwrap();
	}
}
