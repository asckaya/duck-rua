//! Robot protocol, guards and closed-loop skills.
//!
//! Layering this workspace keeps: nothing in here knows what an HTTP request, a language model
//! or an MCP tool is. It knows `robotd`'s wire format, what "safe to move" means, and how to
//! hold a heading. That is what makes the whole thing testable against a fake robot and
//! runnable on a board with no network.

pub mod depth;
pub mod duck;
pub mod guard;
pub mod ipc;
pub mod lease;
pub mod map;
pub mod motion;
pub mod observe;
pub mod speaker;
pub mod tof;
pub mod voice;

pub use depth::Band;
pub use duck::{Duck, DuckOptions};
pub use guard::{Facts, Guard, Stop};
pub use ipc::{Event, IpcError, RpcClient};
pub use lease::{Lease, Resource};
pub use map::Map;
pub use motion::{Law, Limits, Report, Target};
pub use observe::{Observation, Pose};
pub use speaker::Speaker;
pub use tof::{Health as TofHealth, Reading as TofReading, Tof, Zone as TofZone};
pub use voice::{Capability, Voice};
