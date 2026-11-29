//! The wire protocol, shared with `auuki-service`.
//!
//! The types live in `auuki-protocol`. This module stays so existing imports
//! (`auuki_ui::protocol::...`) and tests keep working; it adds the UI-side alias
//! [`UiCommand`] and re-exports everything else unchanged.
//!
//! The service owns every piece of authoritative state; this crate only mirrors
//! it. Change the protocol in `auuki-protocol`, never here.

pub use auuki_protocol::*;

/// The UI's name for [`auuki_protocol::Command`].
pub use auuki_protocol::Command as UiCommand;
