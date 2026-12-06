//! Shared hosted orchestration and scheduling runtime.

use hotsheet_coordination as coordination;
use hotsheet_launch::{external_launch, setup};

mod orchestration;

pub use orchestration::*;
