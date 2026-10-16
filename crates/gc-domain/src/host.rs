//! Machines that agents and processes run on.

use crate::id::HostId;

/// A machine, such as one of the three Macs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Host {
    /// Its identifier.
    pub id: HostId,
    /// Whether it is reachable right now.
    pub online: bool,
}
