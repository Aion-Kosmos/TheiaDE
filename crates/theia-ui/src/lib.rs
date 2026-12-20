//! theia-ui: Drawing kit, theme tokens, widget trait, and layer-shell client runtime.

pub mod draw;
pub mod layer;
pub mod lineedit;
pub mod link;
pub mod modal;
pub mod theme;
pub mod widget;

pub use draw::*;
pub use layer::{LayerOptions, LayerShellClient, OutputFilter, SurfacePosition, UiInputEvent};
pub use lineedit::LineEdit;
// Re-exported so a client picks its anchor, layer and keyboard mode without
// depending on smithay-client-toolkit itself.
pub use smithay_client_toolkit::seat::keyboard::Keysym;
pub use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
pub use theme::{Theme, ThemeTokens};
pub use widget::{Action, Metrics, Widget};

// Re-export theia-text for convenience
pub use theia_text::{FontConfig, Role, TextSystem};
