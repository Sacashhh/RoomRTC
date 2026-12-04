use std::fmt::Display;

#[derive(Debug)]
pub enum Error {
    CriticalIO(String),
    InvalidSdp(String),
    NoLocalCandidate,
    NoRemoteCandidate,
    BindFailed(String),
    ConnectionFailed(String),
    InvalidMode(String),
    CodecError(String),
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::CriticalIO(msg) => write!(f, "Error de I/O critico: {}", msg),
            Error::InvalidSdp(msg) => write!(f, "SDP invalido: {}", msg),
            Error::NoLocalCandidate => write!(f, "No hay candidatos en el SDP local"),
            Error::NoRemoteCandidate => write!(f, "No hay candidatos en el SDP remoto"),
            Error::BindFailed(msg) => write!(f, "Fallo el bind: {}", msg),
            Error::ConnectionFailed(msg) => write!(f, "Fallo la conexion: {}", msg),
            Error::InvalidMode(msg) => write!(f, "Modo invalido: {}", msg),
            Error::CodecError(msg) => write!(f, "Error de codec: {}", msg),
        }
    }
}

impl std::error::Error for Error {}
