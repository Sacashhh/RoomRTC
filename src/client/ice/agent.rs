use crate::client::sdp::Sdp;
use crate::errors::Error;
use crate::sync_utils::secure_lock;
use crate::{
    client::ice::{
        candidate::{CandidatePair, CheckState},
        state::IceState,
        stun,
    },
    logger::Logger,
};
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct IceAgent {
    pub state: Arc<Mutex<IceState>>,
    pub local_sdp: Sdp,
    pub remote_sdp: Sdp,
    pub candidate_pairs: Arc<Mutex<Vec<CandidatePair>>>,
    pub selected_pair: Arc<Mutex<Option<CandidatePair>>>,
    pub socket_rtp: Arc<UdpSocket>,
    pub socket_sctp: Arc<UdpSocket>,
    pub controlling: bool,
    pub stun_response_rx: Arc<Mutex<Option<std::sync::mpsc::Receiver<Vec<u8>>>>>,
    pub logger: Logger,
}

impl IceAgent {
    pub fn new_with_sockets(
        local_sdp: Sdp,
        remote_sdp: Sdp,
        controlling: bool,
        socket_rtp: Arc<UdpSocket>,
        socket_sctp: Arc<UdpSocket>,
        logger: Logger,
    ) -> Result<Self, Error> {
        let _local_addr = local_sdp
            .get_rtp_candidate_addr()
            .ok_or(Error::NoLocalCandidate)?;

        match socket_rtp.local_addr() {
            Ok(addr) => logger.info(format!("[ICE] Socket RTP existente en: {}", addr)),
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "cannot get local addr rtp: {}",
                    e
                )))
            }
        }
        match socket_sctp.local_addr() {
            Ok(addr) => logger.info(format!("[ICE] Socket SCTP existente en: {}", addr)),
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "cannot get local addr sctp: {}",
                    e
                )))
            }
        }

        Ok(Self {
            state: Arc::new(Mutex::new(IceState::New)),
            local_sdp,
            remote_sdp,
            candidate_pairs: Arc::new(Mutex::new(Vec::new())),
            selected_pair: Arc::new(Mutex::new(None)),
            socket_rtp,
            socket_sctp,
            controlling,
            stun_response_rx: Arc::new(Mutex::new(None)),
            logger,
        })
    }

    pub fn set_stun_response_channel(&self, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
        let mut guard = secure_lock(&self.stun_response_rx);
        *guard = Some(rx);
    }

    pub fn generate_candidate_pairs(&self) -> Result<(), Error> {
        let mut pairs = secure_lock(&self.candidate_pairs);
        pairs.clear();

        for local in &self.local_sdp.candidates {
            for remote in &self.remote_sdp.candidates {
                if local.component_id != remote.component_id {
                    continue;
                }

                let priority = self.calculate_pair_priority(local.priority, remote.priority);

                pairs.push(CandidatePair {
                    local: local.clone(),
                    remote: remote.clone(),
                    priority,
                    state: CheckState::Waiting,
                    nominated: false,
                });
            }
        }

        pairs.sort_by_key(|a| std::cmp::Reverse(a.priority));

        self.logger.info(format!(
            "[ICE] Generados {} pares de candidatos",
            pairs.len()
        ));
        Ok(())
    }

    fn calculate_pair_priority(&self, local_priority: u64, remote_priority: u64) -> u64 {
        let (g, d) = if self.controlling {
            (local_priority, remote_priority)
        } else {
            (remote_priority, local_priority)
        };

        let min = g.min(d);
        let max = g.max(d);
        (1u64 << 32) * min + 2 * max + if g > d { 1 } else { 0 }
    }

    pub fn start_connectivity_checks(&self) -> Result<(), Error> {
        {
            let mut state = secure_lock(&self.state);
            *state = IceState::Checking;
        }

        self.logger
            .info("[ICE] Iniciando connectivity checks...".to_string());

        let pairs = secure_lock(&self.candidate_pairs).clone();

        let mut rtp_connected = false;
        let mut sctp_connected = false;

        let has_sctp = pairs.iter().any(|p| p.local.component_id == 3);

        for (i, pair) in pairs.iter().enumerate() {
            if pair.local.component_id == 1 && rtp_connected {
                continue;
            }
            if pair.local.component_id == 3 && sctp_connected {
                continue;
            }

            self.logger.info(format!(
                "[ICE] Testeando par {}: {}:{} -> {}:{} (comp: {})",
                i,
                pair.local.address,
                pair.local.port,
                pair.remote.address,
                pair.remote.port,
                pair.local.component_id
            ));

            match self.perform_connectivity_check(pair) {
                Ok(true) => {
                    self.logger.info(format!(
                        "[ICE] Par {} funciona (comp {})",
                        i, pair.local.component_id
                    ));

                    if pair.local.component_id == 1 {
                        rtp_connected = true;
                        let mut selected = secure_lock(&self.selected_pair);
                        *selected = Some(pair.clone());
                    } else if pair.local.component_id == 3 {
                        sctp_connected = true;
                    }

                    if rtp_connected && (!has_sctp || sctp_connected) {
                        break;
                    }
                }
                Ok(false) => self.logger.info(format!("[ICE] Par {} falló", i)),
                Err(e) => self
                    .logger
                    .error(format!("[ICE] Error en par {}: {}", i, e)),
            }
        }

        if rtp_connected {
            let mut state = secure_lock(&self.state);
            *state = IceState::Connected;
            return Ok(());
        }

        {
            let mut state = secure_lock(&self.state);
            *state = IceState::Failed;
        }

        Err(Error::ConnectionFailed(
            "Todos los pares fallaron".to_string(),
        ))
    }

    fn perform_connectivity_check(&self, pair: &CandidatePair) -> Result<bool, Error> {
        let remote_addr = SocketAddr::new(pair.remote.address, pair.remote.port);
        let binding_request = stun::create_binding_request()?;

        self.logger.info(format!(
            "[ICE] Enviando STUN binding request a {}",
            remote_addr
        ));

        let socket = if pair.local.component_id == 3 {
            &self.socket_sctp
        } else {
            &self.socket_rtp
        };

        let n = socket
            .send_to(&binding_request, remote_addr)
            .map_err(|e| Error::CriticalIO(format!("Error enviando STUN request: {}", e)))?;

        self.logger
            .info(format!("[ICE] Enviado {} bytes a {}", n, remote_addr));

        let rx_guard = secure_lock(&self.stun_response_rx);
        let rx = rx_guard
            .as_ref()
            .ok_or_else(|| Error::ConnectionFailed("Canal STUN no configurado".to_string()))?;

        let start = Instant::now();
        let max_wait = Duration::from_secs(3);

        loop {
            if start.elapsed() >= max_wait {
                self.logger
                    .info("[ICE] Timeout esperando respuesta STUN".to_string());
                return Ok(false);
            }

            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => {
                    if stun::is_valid_binding_response(&data) {
                        self.logger
                            .info("[ICE] Respuesta STUN válida recibida".to_string());
                        return Ok(true);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Error::ConnectionFailed(
                        "Canal STUN desconectado".to_string(),
                    ));
                }
            }
        }
    }

    pub fn get_selected_socket(&self) -> Result<Arc<UdpSocket>, Error> {
        let guard = secure_lock(&self.selected_pair);
        if guard.is_none() {
            return Err(Error::ConnectionFailed(
                "No hay par de candidatos seleccionado".to_string(),
            ));
        }
        Ok(self.socket_rtp.clone())
    }

    pub fn get_remote_addr(&self) -> Result<SocketAddr, Error> {
        let guard = secure_lock(&self.selected_pair);
        guard
            .as_ref()
            .map(|p| SocketAddr::new(p.remote.address, p.remote.port))
            .ok_or_else(|| {
                Error::ConnectionFailed("No hay par de candidatos seleccionado".to_string())
            })
    }
}

#[cfg(test)]
mod ice_agent_tests {
    use crate::logger::Logger;

    use super::*;
    use std::net::{IpAddr, UdpSocket};
    use std::sync::Arc;

    fn create_test_sdp(username: &str, port: u16) -> Sdp {
        let ip: IpAddr = "127.0.0.1".parse().expect("IP válida");
        Sdp::generate(ip, port, port + 100, username, "test".into())
    }

    fn create_test_socket() -> Arc<UdpSocket> {
        Arc::new(UdpSocket::bind("127.0.0.1:0").expect("Socket bind failed"))
    }

    fn create_test_logger() -> Logger {
        Logger::new("test_ice", true).expect("Logger failed")
    }

    #[test]
    fn test_ice_agent_creation_controlling() {
        let local_sdp = create_test_sdp("a", 5000);
        let remote_sdp = create_test_sdp("b", 6000);
        let socket = create_test_socket();
        let socket_sctp = create_test_socket();
        let logger = create_test_logger();

        let result =
            IceAgent::new_with_sockets(local_sdp, remote_sdp, true, socket, socket_sctp, logger);
        assert!(result.is_ok());

        let agent = result.unwrap();
        assert!(agent.controlling);
    }

    #[test]
    fn test_ice_agent_creation_controlled() {
        let local_sdp = create_test_sdp("a", 5000);
        let remote_sdp = create_test_sdp("b", 6000);
        let socket = create_test_socket();
        let socket_sctp = create_test_socket();
        let logger = create_test_logger();

        let result =
            IceAgent::new_with_sockets(local_sdp, remote_sdp, false, socket, socket_sctp, logger);
        assert!(result.is_ok());

        let agent = result.unwrap();
        assert!(!agent.controlling);
    }

    #[test]
    fn test_ice_agent_initial_state() {
        let local_sdp = create_test_sdp("a", 5000);
        let remote_sdp = create_test_sdp("b", 6000);
        let socket = create_test_socket();
        let socket_sctp = create_test_socket();
        let logger = create_test_logger();

        let agent =
            IceAgent::new_with_sockets(local_sdp, remote_sdp, true, socket, socket_sctp, logger)
                .unwrap();
        let state = secure_lock(&agent.state);
        assert!(matches!(*state, IceState::New));
    }

    #[test]
    fn test_ice_agent_generate_candidate_pairs() {
        let local_sdp = create_test_sdp("a", 5000);
        let remote_sdp = create_test_sdp("b", 6000);
        let socket = create_test_socket();
        let socket_sctp = create_test_socket();
        let logger = create_test_logger();

        let agent =
            IceAgent::new_with_sockets(local_sdp, remote_sdp, true, socket, socket_sctp, logger)
                .unwrap();
        let result = agent.generate_candidate_pairs();

        assert!(result.is_ok());
        let pairs = secure_lock(&agent.candidate_pairs);
        assert!(!pairs.is_empty());
    }

    #[test]
    fn test_ice_agent_no_local_candidate() {
        let mut local_sdp = create_test_sdp("a", 5000);
        local_sdp.candidates.clear();
        let remote_sdp = create_test_sdp("b", 6000);
        let socket = create_test_socket();
        let socket_sctp = create_test_socket();
        let logger = create_test_logger();

        let result =
            IceAgent::new_with_sockets(local_sdp, remote_sdp, true, socket, socket_sctp, logger);
        assert!(result.is_err());
    }
}
