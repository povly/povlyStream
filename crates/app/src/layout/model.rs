use shared::platform::PlatformInfo;

pub struct LayoutModel {
    pub platforms: Vec<PlatformInfo>,
}

impl LayoutModel {
    pub fn new() -> Self {
        Self {
            platforms: Vec::new(),
        }
    }
}
