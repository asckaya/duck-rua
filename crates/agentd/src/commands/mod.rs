//! The verbs, one file each, so a command's body sits beside the feature gate that compiles it.
//!
//! `main` keeps the parse, the top-level `match` and the glue every verb shares; what each arm
//! does lives here.

mod one_shot;
mod serve;
#[cfg(feature = "think")]
mod think;
#[cfg(feature = "wake")]
mod wake;

pub(crate) use one_shot::{act, goto, observe, step, stop, walk, where_is};
pub(crate) use serve::{Faces, serve};
#[cfg(feature = "think")]
pub(crate) use think::think;
#[cfg(feature = "wake")]
pub(crate) use wake::{Listening, listen, wake};
