use gpui::{Div, Stateful, div, prelude::*};

pub mod dashboard_modal;
pub mod edit_images_modal;
pub mod edit_metadata_modal;
pub mod media_info_modal;
pub mod profile_switcher_modal;
pub mod search_modal;
pub mod seerr_modal;
pub mod settings_modal;
pub mod wizard_modal;

/// Block the view underneath without handling clicks. A text selection or slider
/// drag can start inside the panel and finish anywhere on this backdrop.
fn modal_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .absolute()
        .inset_0()
        .bg(crate::ui::theme::colors::overlay_backdrop())
        .flex()
        .justify_center()
}
