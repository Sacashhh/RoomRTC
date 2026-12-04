use local_ip_address::local_ip;
use std::net::SocketAddr;
use std::time::Duration;
use std::{net::UdpSocket, sync::Arc};

use crate::client::crypto::dtls::DtlsCertificateWrapper;
use crate::client::packets::rtp::RtpSession;
use crate::config_loader::Config;
use crate::logger::Logger;
use crate::{client::sdp::Sdp, errors::Error};

#[derive(Clone)]
pub struct Connection {
    pub sdp_local: Sdp,

    pub rtp_session_video: Arc<RtpSession>,
    pub rtp_session_audio: Arc<RtpSession>,

    pub socket: Arc<UdpSocket>,
    pub sctp_socket: Arc<UdpSocket>,
    pub username: String,
    pub dtls_cert: DtlsCertificateWrapper,
    pub logger: Logger,
}

impl Connection {
    pub fn new_for_gui(
        username: String,
        config: Arc<Config>,
        logger: Logger,
    ) -> Result<Self, Error> {
        Self::create_connection(username, config, logger)
    }

    pub fn create_connection(
        username: String,
        config: Arc<Config>,
        logger: Logger,
    ) -> Result<Self, Error> {
        let stun_server = config.get_string("stun_server", "stun.l.google.com:19302");

        let local_ip = match local_ip() {
            Ok(ip) => ip,
            Err(_) => match "127.0.0.1".parse() {
                Ok(fallback_ip) => fallback_ip,
                Err(_) => {
                    logger.error(
                        "[SDP] Advertencia: no se pudo obtener IP local. Usando 0.0.0.0"
                            .to_string(),
                    );
                    std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
                }
            },
        };

        let socket_addr = SocketAddr::new(local_ip, 0);
        let socket = match UdpSocket::bind(socket_addr) {
            Ok(s) => s,
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "No se pudo bindear el socket: {}",
                    e
                )));
            }
        };

        let local_addr = match socket.local_addr() {
            Ok(a) => a,
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "No se pudo obtener dirección local: {}",
                    e
                )));
            }
        };

        let local_port = local_addr.port();
        logger.info(format!(
            "[SDP] Socket RTP binded en {}:{}",
            local_addr.ip(),
            local_port
        ));

        let sctp_socket = match UdpSocket::bind(socket_addr) {
            Ok(s) => s,
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "No se pudo bindear el socket SCTP: {}",
                    e
                )));
            }
        };

        let sctp_local_addr = match sctp_socket.local_addr() {
            Ok(a) => a,
            Err(e) => {
                return Err(Error::BindFailed(format!(
                    "No se pudo obtener dirección local SCTP: {}",
                    e
                )));
            }
        };

        let sctp_local_port = sctp_local_addr.port();
        logger.info(format!(
            "[SDP] Socket SCTP binded en {}:{}",
            sctp_local_addr.ip(),
            sctp_local_port
        ));

        let socket_timeout = config.get_int("socket_timeout_ms", 200) as u64;
        socket
            .set_read_timeout(Some(Duration::from_millis(socket_timeout)))
            .map_err(|e| {
                Error::BindFailed(format!("No se pudo setear timeout al socket RTP: {}", e))
            })?;

        sctp_socket
            .set_read_timeout(Some(Duration::from_millis(socket_timeout)))
            .map_err(|e| {
                Error::BindFailed(format!("No se pudo setear timeout al socket SCTP: {}", e))
            })?;

        let socket = Arc::new(socket);
        let sctp_socket = Arc::new(sctp_socket);
        let dtls_cert = DtlsCertificateWrapper::generate().map_err(Error::CriticalIO)?;

        let mut sdp_local = Sdp::generate(
            local_ip,
            local_port,
            sctp_local_port,
            &username,
            dtls_cert.fingerprint.clone(),
        );

        let srflx_candidate =
            match Self::get_public_addr_from_socket(&socket, &stun_server, &logger) {
                Ok((pub_ip, pub_port)) => {
                    logger.info(format!(
                        "[STUN] Candidato srflx obtenido: {}:{}",
                        pub_ip, pub_port
                    ));
                    Some((pub_ip, pub_port))
                }
                Err(e) => {
                    logger.error(format!("[STUN] No se pudo obtener candidato srflx: {}", e));
                    None
                }
            };

        if let Some((pub_ip, pub_port)) = srflx_candidate {
            logger.info("[SDP] Agregando candidato srflx RTP al SDP…".to_string());
            sdp_local.add_srflx_candidate(pub_ip, pub_port, 1, &logger);
        }

        let sctp_srflx_candidate =
            match Self::get_public_addr_from_socket(&sctp_socket, &stun_server, &logger) {
                Ok((pub_ip, pub_port)) => {
                    logger.info(format!(
                        "[STUN] Candidato srflx SCTP obtenido: {}:{}",
                        pub_ip, pub_port
                    ));
                    Some((pub_ip, pub_port))
                }
                Err(e) => {
                    logger.error(format!(
                        "[STUN] No se pudo obtener candidato srflx SCTP: {}",
                        e
                    ));
                    None
                }
            };

        if let Some((pub_ip, pub_port)) = sctp_srflx_candidate {
            logger.info("[SDP] Agregando candidato srflx SCTP al SDP…".to_string());
            sdp_local.add_srflx_candidate(pub_ip, pub_port, 3, &logger);
        }

        // SSRC independiente para video y audio
        let video_ssrc = RtpSession::generate_ssrc();
        let audio_ssrc = RtpSession::generate_ssrc();

        // Video usa clock 90kHz (estándar RTP video)
        let rtp_session_video = Arc::new(RtpSession::new(video_ssrc, 90_000));

        // Audio usa clock 48kHz (Opus)
        let rtp_session_audio = Arc::new(RtpSession::new(audio_ssrc, 48_000));

        logger.info(format!("[RTP] SSRC Video: {}", video_ssrc));
        logger.info(format!("[RTP] SSRC Audio: {}", audio_ssrc));

        logger.info("\n╔═══════════════════════════════════════════════════════════╗".to_string());
        logger.info("║          TU SDP LOCAL (Generado automáticamente)          ║".to_string());
        logger.info("╚═══════════════════════════════════════════════════════════╝\n".to_string());
        logger.info(format!("\nSDP local generado:\n{}", sdp_local));
        logger.info(format!("[RTP] SSRC Video generado: {}\n", video_ssrc));
        logger.info(format!("[RTP] SSRC Audio generado: {}\n", audio_ssrc));

        Ok(Connection {
            sdp_local,
            rtp_session_video,
            rtp_session_audio,
            socket,
            sctp_socket,
            username,
            dtls_cert,
            logger,
        })
    }

    pub fn set_username(&mut self, username: String) {
        self.username = username.clone();
        let old_candidates = self.sdp_local.candidates.clone();

        let local_addr = match self.socket.local_addr() {
            Ok(a) => a,
            Err(e) => {
                self.logger.error(format!(
                    "[SDP] No se pudo obtener dirección local del socket RTP: {}",
                    e
                ));
                return;
            }
        };

        let sctp_local_addr = match self.sctp_socket.local_addr() {
            Ok(a) => a,
            Err(e) => {
                self.logger.error(format!(
                    "[SDP] No se pudo obtener dirección local del socket SCTP: {}",
                    e
                ));
                return;
            }
        };

        self.sdp_local = Sdp::generate(
            local_addr.ip(),
            local_addr.port(),
            sctp_local_addr.port(),
            &username,
            self.dtls_cert.fingerprint.clone(),
        );
        self.sdp_local.candidates = old_candidates;

        self.logger.info(format!(
            "[Connection] Username actualizado a: {} (Candidatos preservados)",
            username
        ));
    }

    pub fn get_public_addr_from_socket(
        socket: &UdpSocket,
        stun_server_addr: &str,
        logger: &Logger,
    ) -> Result<(std::net::IpAddr, u16), Error> {
        use std::net::ToSocketAddrs;

        let stun_addr = stun_server_addr
            .to_socket_addrs()
            .map_err(|_| {
                Error::ConnectionFailed(format!("No se pudo resolver STUN: {}", stun_server_addr))
            })?
            .next()
            .ok_or_else(|| Error::ConnectionFailed("STUN sin dirección válida".into()))?;

        let (request, tx_id) = crate::client::stun::create_binding_request()?;

        socket
            .send_to(&request, stun_addr)
            .map_err(|e| Error::CriticalIO(format!("Error enviando STUN: {}", e)))?;

        let mut buf = [0u8; 1024];
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .ok();

        match socket.recv_from(&mut buf) {
            Ok((n, _)) => {
                let data = &buf[..n];

                if !crate::client::stun::is_valid_binding_response(data, &tx_id, logger) {
                    return Err(Error::ConnectionFailed("STUN response inválido".into()));
                }

                if let Some((ip, port)) =
                    crate::client::stun::parse_xor_mapped_address(data, logger)
                {
                    return Ok((ip, port));
                }

                Err(Error::ConnectionFailed(
                    "STUN: no se pudo leer XOR-MAPPED-ADDRESS".into(),
                ))
            }
            Err(_) => Err(Error::ConnectionFailed("Timeout STUN".into())),
        }
    }
}
