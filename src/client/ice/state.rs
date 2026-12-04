#[derive(Debug, Clone, PartialEq)]
pub enum IceState {
    New,
    Checking,
    Connected,
    Completed,
    Failed,
    Closed,
}
