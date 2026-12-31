// SPDX-License-Identifier: AGPL-3.0-only

//! Reusable Fog widgets: virtual list, springs, elided text and drag and drop
//! (FOG §Performance model). Glass is the compositor's: see `ec_ui::glass`.

pub mod dnd;
pub mod elide;
pub mod grid;
pub mod pointed;
pub mod rubber;
pub mod spring;
pub mod tick;
pub mod virtual_list;

pub use dnd::{draggable, Draggable};
pub use elide::{elide, Elide};
pub use grid::Grid;
pub use pointed::{right_press, RightPress};
pub use rubber::{rubber_band, BandStyle, Covered, Gesture, Items, Rows, RubberBand};
pub use spring::{Params, Spring};
pub use virtual_list::{
    reveal_offset, reveal_span, scroll_into_view, scroll_span_into_view, virtual_list,
    visible_range, Tiles, VirtualList,
};
