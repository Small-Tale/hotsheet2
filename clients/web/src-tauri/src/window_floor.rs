//! HS2-Z2ZZ40: the desktop window's smallest web content. The width is the phone layout's
//! narrowest; the height is the AppShell's 600 px floor (HS2-K0DMGD, docs/ux-components.md 2.1).
//!
//! On macOS Tauri's visible title bar uses a full-size content view, so the window builder's
//! "inner" minimum bounds the whole frame. The title bar then covered 32 of the 600 px and the
//! web content stopped at 568. The frame minimum adds what the title bar covers.

pub const MIN_INNER_WIDTH: f64 = 360.0;
pub const MIN_INNER_HEIGHT: f64 = 600.0;

/// The smallest frame height whose unobscured content is [`MIN_INNER_HEIGHT`]: the floor plus
/// what the title bar covers of a `frame_height` frame whose content layout rect is
/// `layout_height` tall. A layout rect taller than the frame never lowers the floor.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // HS2-Z2ZZ40: only macOS overlays its title bar
pub fn min_frame_height(frame_height: f64, layout_height: f64) -> f64 {
    MIN_INNER_HEIGHT + (frame_height - layout_height).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_z2zz40_the_frame_floor_adds_the_title_bar_to_the_content_floor() {
        // Measured on macOS 27: an 840 px frame lays content out in 808 px under a 32 px title bar.
        assert_eq!(min_frame_height(840.0, 808.0), 632.0);
        // Whatever the frame's current height, only the covered part is added.
        assert_eq!(min_frame_height(600.0, 568.0), 632.0);
        // A window without an overlaid title bar keeps the content floor itself.
        assert_eq!(min_frame_height(700.0, 700.0), MIN_INNER_HEIGHT);
        assert_eq!(min_frame_height(700.0, 720.0), MIN_INNER_HEIGHT);
        assert_eq!((MIN_INNER_WIDTH, MIN_INNER_HEIGHT), (360.0, 600.0));
    }
}
