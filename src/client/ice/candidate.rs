use crate::client::sdp::sdp_struct::IceCandidate;

#[derive(Debug, Clone, PartialEq)]
pub enum CandidateType {
    Host,
    ServerReflexive,
    PeerReflexive,
    Relay,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CheckState {
    Waiting,
    InProgress,
    Succeeded,
    Failed,
    Frozen,
}

#[derive(Debug, Clone)]
pub struct CandidatePair {
    pub local: IceCandidate,
    pub remote: IceCandidate,
    pub priority: u64,
    pub state: CheckState,
    pub nominated: bool,
}
