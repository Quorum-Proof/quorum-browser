//! The wall between block/inline flow (which implements `Flow`) and flex, grid and table (which call it).
use anvil_types::*;
use std::sync::Arc;
/// A box in the box tree before it has a position.
pub(crate) type ItemId = usize;
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Avail { Px(f32), MinContent, MaxContent }
/// Known border-box sizes win over available space.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Constraint { pub width: Option<f32>, pub height: Option<f32>, pub avail_width: Avail, pub avail_height: Avail }
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Measured { /** border box */ pub size: Size, pub baseline: Option<f32> }
pub(crate) trait Flow {
    fn style(&self, item: ItemId) -> Arc<ComputedStyle>;
    /// In-flow children, text already wrapped in anonymous boxes. `order` is not applied.
    fn items(&self, container: ItemId) -> Vec<ItemId>;
    fn measure(&mut self, item: ItemId, c: Constraint) -> Measured;
    /// Final border box, relative to the container's content box. Lays out what is inside.
    fn place(&mut self, item: ItemId, rect: Rect);
    /// Build the track vectors only when the engine accepts final placement.
    fn record_grid_tracks(&mut self, _item: ItemId, _make: &dyn Fn() -> crate::GridTracks) {}
    /// Shifts an already-placed item's in-flow content down (for table cell vertical-align).
    fn shift_content(&mut self, _item: ItemId, _dy: f32) {}
    /// Marks an item as collapsed (`visibility: collapse` on table rows/columns or flex items).
    fn set_collapsed(&mut self, _item: ItemId, _collapsed: bool) {}
    /// colspan, rowspan and the like.
    fn attr(&self, item: ItemId, name: &str) -> Option<String>;
}
