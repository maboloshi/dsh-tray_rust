//! Server state machine shared by the tray and the menu.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Nothing is listening and no child process is owned.
    Stopped,
    /// A child was spawned and is still warming up.
    Starting,
    /// A child is running and serving (with or without a captured token).
    Running,
    /// Something else holds the port; we did not start it.
    External,
    /// Our child exited and a replacement may appear within the restart window.
    #[allow(dead_code)] // constructed by the P1 restart supervisor
    Restarting,
    /// Spawn, timeout or crash ended the attempt.
    Failed,
}

impl ServerState {
    /// The tray owns a live child in these states.
    pub fn is_owned(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Restarting)
    }

    /// Anything other than a clean stop counts as "in use".
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Stopped | Self::Failed)
    }
}
