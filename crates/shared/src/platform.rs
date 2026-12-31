use gpui_kit::SharedString;

#[derive(Clone, Debug)]
pub enum PlatformID {
    Twitch,
    YouTube,
    Kick,
    VKLive,
}

#[derive(Clone, Debug)]
pub struct PlatformInfo {
    pub id: PlatformID,
    pub channel: SharedString,
}
