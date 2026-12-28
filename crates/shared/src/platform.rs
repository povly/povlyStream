use gpui_kit::SharedString;

pub enum PlatformID {
	Twitch,
	YouTube,
	Kick,
	VKLive
}

pub struct PlatformInfo {
	value: SharedString,
	id: PlatformID,
}
