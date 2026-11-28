//! Server state machine shared by the tray and the menu.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Nothing is listening and no child process is owned.
    Stopped,
    /// A child was spawned and is still warming up.
    Starting,
    /// A child is running and serving (with or without a captured token).
    Running,
    /// A dsh we did not start, adopted read-only because `dsh.allow_external`
    /// is on.
    External,
    /// A dsh is listening on the configured port, but `dsh.allow_external` is
    /// off, so the tray does not manage it. "Open Web UI" still works.
    Unmanaged,
    /// Our child exited and a replacement may appear within the restart window.
    Restarting,
    /// Spawn, timeout or crash ended the attempt; the port may also belong to
    /// another program.
    Failed,
}

impl ServerState {
    /// The tray owns a live child in these states.
    pub fn is_owned(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Restarting)
    }

    /// Anything other than a clean stop or a failed attempt counts as "in use".
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Stopped | Self::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmanaged_is_active_but_not_owned() {
        assert!(ServerState::Unmanaged.is_active());
        assert!(ServerState::External.is_active());
        assert!(!ServerState::Unmanaged.is_owned());
        assert!(!ServerState::External.is_owned());
        assert!(!ServerState::Failed.is_active());
        assert!(ServerState::Restarting.is_owned());
    }
}
