use crate::ui::platforms::Platform::Twitch;

#[derive(Debug, Clone, Copy)]
pub enum Platform {
	Twitch,
	YouTube,
	Kick,
	VkLive,
}

impl Platform {
	pub const ALL: [Self; 4] = [Self::Twitch, Self::YouTube, Self::Kick, Self::VkLive];

	pub fn label(&self) -> &'static str {
		match self {
			Platform::Twitch => "Twitch",
			Platform::YouTube => "YouTube",
			Platform::Kick => "Kick",
			Platform::VkLive => "VkLive",
		}
	}

	pub fn icon(&self) {
		match self {
			Platform::Twitch => "Twitch",
			Platform::YouTube => "YouTube",
			Platform::Kick => "Kick",
			Platform::VkLive => "VkLive",
		}
	}
}
