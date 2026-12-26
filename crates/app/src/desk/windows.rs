//! The editor's bigger windows.
use super::*;
impl Desk {
    pub fn pick_source(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    pub fn open_properties(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}
    pub fn open_filters(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}
    pub fn open_transform(&mut self, _: u32, _: &mut Window, _: &mut Context<Self>) {}
    pub fn open_audio(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    pub fn open_stats(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}
