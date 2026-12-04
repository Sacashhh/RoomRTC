use std::{
    collections::{HashMap, HashSet},
    net::{SocketAddr, UdpSocket},
    sync::{mpsc::Sender, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::client::dcep::DcepMessage;
use crate::client::sctp_channel::{SctpChannelManager, SctpMessage};
use crate::client::sctp_transport::SctpTransport;
use crate::errors::Error;
use crate::sync_utils::secure_lock;
use crate::{
    client::{
        crypto::dtls::DtlsCertificateWrapper, crypto::srtp::SrtpContext, ice::IceAgent,
        rtcp::rr::RemoteRtcpStats, sdp::Sdp,
    },
    logger::Logger,
};
use dimpl::SrtpProfile;
use sctp_proto::{ClientConfig, Endpoint, EndpointConfig, ServerConfig};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerId(pub String);

#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub id: PeerId,
    pub remote_addr: SocketAddr,
    pub sctp_remote_addr: Option<SocketAddr>,
    pub ice_ufrag: String,
    pub last_seen: Instant,
    pub is_active: bool,

    /// Conjunto de SSRCs que este peer está enviando (puede ser audio y video).
    pub ssrcs: HashSet<u32>,

    pub ice_agent: Option<Arc<IceAgent>>,

    /// Estadísticas remotas por SSRC (key = SSRC).
    pub remote_stats: HashMap<u32, RemoteRtcpStats>,

    pub srtp_send: Arc<Mutex<Option<SrtpContext>>>,
    pub srtp_recv: Arc<Mutex<Option<SrtpContext>>>,

    pub dtls_tx: Option<std::sync::mpsc::Sender<Vec<u8>>>,

    /// Canal para enviar datos SCTP desencriptados al manager
    pub sctp_tx: Option<Sender<(SocketAddr, Vec<u8>)>>,

    /// Canal para enviar datos de aplicación (SCTP cifrado) al contexto DTLS
    pub dtls_app_tx: Option<Sender<Vec<u8>>>,

    pub sctp_manager: Option<Arc<SctpChannelManager>>,

    pub srtp_auth_failures: u32, // NUEVO: contador de fallos SRTP (uso de audio)
    pub srtp_video_auth_failures: u32, // Para fallos en video
    pub srtp_roc: u32,

    pub sctp_transport: Option<Arc<SctpTransport>>,
}

#[derive(Debug)]
pub struct PeerState {
    pub local_sdp: Sdp,
    pub socket: Arc<UdpSocket>,
    pub sctp_socket: Arc<UdpSocket>,
    pub peers: HashMap<PeerId, PeerInfo>,
    pub stun_tx: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    pub last_event: Option<(String, Instant)>,
    pub dtls_cert: DtlsCertificateWrapper,
    pub logger: Logger,
}

impl PeerState {
    pub fn new(
        local_sdp: Sdp,
        socket: Arc<UdpSocket>,
        sctp_socket: Arc<UdpSocket>,
        dtls_cert: DtlsCertificateWrapper,
        logger: Logger,
    ) -> Self {
        PeerState {
            local_sdp,
            socket,
            sctp_socket,
            peers: HashMap::new(),
            stun_tx: None,
            last_event: None,
            dtls_cert,
            logger,
        }
    }

    pub fn add_peer(
        &mut self,
        remote_sdp: &Sdp,
        sctp_rx: Sender<(SocketAddr, Vec<u8>)>,
        sctp_manager: Arc<SctpChannelManager>,
        peer_state_ref: Arc<Mutex<PeerState>>,
    ) -> Result<PeerId, Error> {
        let peer_id = PeerId(remote_sdp.ice_ufrag.clone());

        let (stun_tx, stun_rx) = std::sync::mpsc::channel();
        self.stun_tx = Some(stun_tx);

        let ice_agent = Arc::new(IceAgent::new_with_sockets(
            self.local_sdp.clone(),
            remote_sdp.clone(),
            true,
            self.socket.clone(),
            self.sctp_socket.clone(),
            self.logger.clone(),
        )?);

        ice_agent.set_stun_response_channel(stun_rx);

        ice_agent.generate_candidate_pairs()?;

        let remote_addr = remote_sdp
            .get_rtp_candidate_addr()
            .ok_or(Error::ConnectionFailed(
                "No hay candidatos remotos".to_string(),
            ))?;

        let srtp_send = Arc::new(Mutex::new(None));
        let srtp_recv = Arc::new(Mutex::new(None));

        let srtp_send_clone = srtp_send.clone();
        let srtp_recv_clone = srtp_recv.clone();

        //let srtp_context = Arc::new(Mutex::new(None));
        //let srtp_context_clone = srtp_context.clone();

        let (dtls_tx, dtls_rx) = std::sync::mpsc::channel();
        let (dtls_app_tx, _dtls_app_rx) = std::sync::mpsc::channel::<Vec<u8>>();

        let sctp_tx_for_peer = Some(sctp_rx.clone());

        let peer_info = PeerInfo {
            id: peer_id.clone(),
            remote_addr,
            sctp_remote_addr: None, // Se actualizará más adelante
            ice_ufrag: remote_sdp.ice_ufrag.clone(),
            last_seen: Instant::now(),
            is_active: false,
            ssrcs: HashSet::new(),
            ice_agent: Some(ice_agent.clone()),
            remote_stats: HashMap::new(),
            srtp_send,
            srtp_recv,
            dtls_tx: Some(dtls_tx),
            sctp_tx: sctp_tx_for_peer,
            dtls_app_tx: Some(dtls_app_tx),
            srtp_auth_failures: 0,
            srtp_video_auth_failures: 0,
            srtp_roc: 0,
            sctp_manager: Some(sctp_manager.clone()),
            sctp_transport: None,
        };

        self.peers.insert(peer_id.clone(), peer_info);
        self.logger.info(format!(
            "[Peer] Agregado peer '{}' ({})",
            remote_sdp.ice_ufrag, remote_addr
        ));

        let sctp_remote_addr = remote_sdp
            .get_sctp_candidate_addr()
            .unwrap_or_else(|| SocketAddr::new(remote_addr.ip(), remote_sdp.sctp_port));

        if let Some(peer_mut) = self.peers.get_mut(&peer_id) {
            peer_mut.sctp_remote_addr = Some(sctp_remote_addr);
        }

        let ice_agent_clone = ice_agent.clone();
        let remote_ufrag = remote_sdp.ice_ufrag.clone();
        let cert_wrapper = self.dtls_cert.clone();
        let logger_clone = self.logger.clone();
        let peer_state_clone = peer_state_ref.clone();
        let sctp_manager_clone = sctp_manager.clone();
        let sctp_socket_clone = self.sctp_socket.clone(); // Usar SCTP Socket para DTLS

        let _dtls_thread = thread::Builder::new()
            .name(format!("dtls-{}", remote_ufrag))
            .spawn(move || {
                // WRAPPER de pánico
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    logger_clone.info(format!(
                        "[ICE Background] Iniciando connectivity checks con '{}'",
                        remote_ufrag
                    ));

                    match ice_agent_clone.start_connectivity_checks() {
                        Ok(_) => {
                            logger_clone.info(format!(
                                "[ICE Background] Conectado con '{}'",
                                remote_ufrag
                            ));

                            let dtls_socket = match sctp_socket_clone.try_clone() {
                                Ok(s) => s,
                                Err(e) => {
                                    logger_clone.error(format!("[DTLS] No se pudo clonar el socket SCTP: {}", e));
                                    return;
                                }
                            };

                            let is_client = ice_agent_clone.local_sdp.ice_ufrag > remote_ufrag;

                            logger_clone.info(format!(
                                "[DTLS] Role: {}",
                                if is_client { "Client" } else { "Server" }
                            ));

                            use dimpl::{Config, Dtls, Output};

                            let config = Arc::new(Config::default());
                            let mut dtls = Dtls::new(config, cert_wrapper.cert);
                            dtls.set_active(is_client);

                            // FIX #1: Buffer de 64KB (NO 2KB)
                            let mut out_buf = vec![0u8; 65536];

                            // Configurar SCTP
                            let endpoint_cfg = Arc::new(EndpointConfig::new());
                            let endpoint = if is_client {
                                Endpoint::new(endpoint_cfg.clone(), None)
                            } else {
                                let server_cfg = Arc::new(ServerConfig::default());
                                Endpoint::new(endpoint_cfg.clone(), Some(server_cfg))
                            };

                            // Crear transport SCTP
                            let sctp_transport = Arc::new(SctpTransport::new(
                                logger_clone.clone(),
                                endpoint
                            ));

                            logger_clone.info(format!(
                                "[DTLS] SctpTransport creado para peer '{}'",
                                remote_ufrag
                            ));

                            // Guardar referencia en PeerInfo
                            if let Ok(mut state) = peer_state_clone.lock() {
                                if let Some(peer) = state.peers.values_mut()
                                    .find(|p| p.ice_ufrag == remote_ufrag)
                                {
                                    peer.sctp_transport = Some(sctp_transport.clone());

                                    logger_clone.info(format!(
                                        "[DTLS] ✓ sctp_transport guardado en peer '{}' (active={})",
                                        peer.ice_ufrag,
                                        peer.is_active
                                    ));
                                }
                            }

                            logger_clone.info("[DTLS] Iniciando handshake".to_string());

                            if let Err(e) = dtls.handle_timeout(Instant::now()) {
                                logger_clone.error(format!("[DTLS] Error en inicialización: {:?}", e));
                                return;
                            }


                            let mut fragment_buffer: Vec<u8> = Vec::new();
                            let mut fragment_timeout = Instant::now();
                            const FRAGMENT_TIMEOUT: Duration = Duration::from_millis(500);
                            let mut last_sctp_check = Instant::now();
                            const SCTP_POLL_INTERVAL: Duration = Duration::from_millis(2);


                            loop {
                                // ============================================================
                                // FASE 1: Procesar outputs de DTLS
                                // ============================================================
                                let next_timeout = loop {
                                    match dtls.poll_output(&mut out_buf) {
                                        Output::Packet(bytes) => {
                                            logger_clone.info(format!(
                                                "[DTLS] → Enviando {} bytes DTLS",
                                                bytes.len()
                                            ));

                                            if let Err(e) = dtls_socket.send_to(bytes, sctp_remote_addr) {
                                                logger_clone.error(format!(
                                                    "[DTLS] Error enviando: {:?}",
                                                    e
                                                ));
                                                return;
                                            }
                                        }

                                        Output::Timeout(instant) => {
                                            break Some(instant);
                                        }

                                        Output::Connected => {
                                            logger_clone.info(
                                                "[DTLS] ✓ Handshake completado".to_string()
                                            );

                                            if is_client {
                                                let mut endpoint = secure_lock(&sctp_transport.endpoint);
                                                let client_config = ClientConfig::default();
                                                match endpoint.connect(client_config, sctp_remote_addr) {
                                                    Ok((handle, assoc)) => {
                                                        sctp_transport.set_association(handle, assoc);
                                                        logger_clone.info("[SCTP] Iniciando proceso de handhshake SCTP (Client)".to_string());
                                                    }
                                                    Err(e) => {
                                                        logger_clone.error(format!("[SCTP] Error conectando SCTP: {:?}", e));
                                                    }
                                                }
                                            }
                                        }

                                        Output::ApplicationData(data) => {
                                            sctp_transport.handle_incoming(Instant::now(), sctp_remote_addr, data.to_vec());
                                        }

                                        Output::PeerCert(_) => {
                                            logger_clone.info(
                                                "[DTLS] Certificado del peer recibido".to_string()
                                            );
                                        }

                                        Output::KeyingMaterial(km, profile) => {
                                            logger_clone.info(format!(
                                                "[DTLS] SRTP keys extraídas (profile: {:?})",
                                                profile
                                            ));

                                            let (client_key, server_key, client_salt, server_salt) =
                                                match profile {
                                                    SrtpProfile::Aes128CmSha1_80 => {
                                                        (&km[0..16], &km[16..32], &km[32..46], &km[46..60])
                                                    }
                                                    SrtpProfile::AeadAes128Gcm => {
                                                        (&km[0..16], &km[16..32], &km[32..44], &km[44..56])
                                                    }
                                                    SrtpProfile::AeadAes256Gcm => {
                                                        (&km[0..32], &km[32..64], &km[64..76], &km[76..88])
                                                    }
                                                };

                                            let (local_key, local_salt, remote_key, remote_salt) =
                                                if is_client {
                                                    (
                                                        client_key.to_vec(),
                                                        client_salt.to_vec(),
                                                        server_key.to_vec(),
                                                        server_salt.to_vec(),
                                                    )
                                                } else {
                                                    (
                                                        server_key.to_vec(),
                                                        server_salt.to_vec(),
                                                        client_key.to_vec(),
                                                        client_salt.to_vec(),
                                                    )
                                                };

                                            // Crear contexto SRTP
                                            let send_ctx = match SrtpContext::new(
                                                local_key.clone(),
                                                local_salt.clone(),
                                                remote_key.clone(),
                                            remote_salt.clone(),
                                                logger_clone.clone(),
                                            ) {
                                                Ok(ctx) => ctx,
                                                Err(e) => {
                                                    logger_clone.error(format!("[SRTP] Error creando contexto send: {}", e));
                                                    return;
                                                }
                                            };

                                            let recv_ctx = match SrtpContext::new(
                                                local_key.clone(),
                                                local_salt.clone(),
                                                remote_key.clone(),
                                                remote_salt.clone(),
                                                logger_clone.clone(),
                                            ) {
                                                Ok(ctx) => ctx,
                                                Err(e) => {
                                                    logger_clone.error(format!("[SRTP] Error creando contexto recv: {}", e));
                                                    return;
                                                }
                                            };

                                            *secure_lock(&srtp_send_clone) = Some(send_ctx);
                                            *secure_lock(&srtp_recv_clone) = Some(recv_ctx);

                                            logger_clone.info("[DTLS] Contextos SRTP send/recv inicializados".to_string());

                                            /*let mut ctx_lock = srtp_context_clone.lock();
                                            *ctx_lock = Some(context);*/

                                            /*logger_clone.info(
                                                "[DTLS] Contexto SRTP guardado en PeerInfo".to_string(),
                                            );*/
                                        }
                                    }
                                };

                                // ============================================================
                                // FASE 2: Enviar datos SCTP con fragmentación manual
                                // ============================================================

                                if sctp_transport.has_pending_data() ||
                                    last_sctp_check.elapsed() >= SCTP_POLL_INTERVAL
                                    {
                                        last_sctp_check = Instant::now();

                                        let mut sent_count = 0;
                                        let mut total_bytes = 0;

                                        // REDUCIR límite para evitar saturación
                                        const MAX_PACKETS_PER_ROUND: usize = 20; // Antes: 100

                                        while sent_count < MAX_PACKETS_PER_ROUND {
                                            match sctp_transport.poll_outgoing() {
                                                Some(sctp_data) => {
                                                    total_bytes += sctp_data.len();

                                                    // CRÍTICO: Manejar TransmitQueueFull con retry
                                                    let mut retry_count = 0;
                                                    const MAX_RETRIES: usize = 10;

                                                    loop {
                                                        match dtls.send_application_data(&sctp_data) {
                                                            Ok(_) => {
                                                                // Enviado exitosamente
                                                                break;
                                                            }

                                                            Err(dimpl::Error::TransmitQueueFull) => {
                                                                retry_count += 1;

                                                                if retry_count > MAX_RETRIES {
                                                                    logger_clone.error(format!(
                                                                        "[DTLS] ❌ TransmitQueueFull persistente después de {} intentos",
                                                                        MAX_RETRIES
                                                                    ));

                                                                    // DEVOLVER el paquete a la cola SCTP
                                                                    sctp_transport.push_front(sctp_data);

                                                                    // Salir del loop de polling
                                                                    sent_count = MAX_PACKETS_PER_ROUND;
                                                                    break;
                                                                }

                                                                // Flush agresivo para vaciar la cola DTLS
                                                                let mut flushed = 0;
                                                                while let Output::Packet(bytes) = dtls.poll_output(&mut out_buf) {
                                                                    if dtls_socket.send_to(bytes, sctp_remote_addr).is_err() {
                                                                        break;
                                                                    }
                                                                    flushed += 1;
                                                                }

                                                                if flushed > 0 && retry_count % 3 == 0 {
                                                                    logger_clone.info(format!(
                                                                        "[DTLS] Queue full, flushed {} packets (retry {})",
                                                                        flushed, retry_count
                                                                    ));
                                                                }

                                                                // Espera creciente
                                                                std::thread::sleep(Duration::from_millis(retry_count as u64 * 2));
                                                            }

                                                            Err(e) => {
                                                                logger_clone.error(format!(
                                                                    "[DTLS] ❌ Error fatal enviando: {:?}",
                                                                    e
                                                                ));
                                                                break;
                                                            }
                                                        }
                                                    }

                                                    sent_count += 1;
                                                }
                                                None => break,
                                            }
                                        }

                                        if sent_count > 0 {
                                            // Flush OBLIGATORIO después de enviar
                                            let mut flushed = 0;

                                            while let Output::Packet(bytes) = dtls.poll_output(&mut out_buf) {
                                                if let Err(e) = dtls_socket.send_to(bytes, sctp_remote_addr) {
                                                    logger_clone.error(format!(
                                                        "[DTLS] Error flushing: {:?}",
                                                        e
                                                    ));
                                                    break;
                                                }
                                                flushed += 1;
                                            }

                                            // Logging solo si hay mucha actividad
                                            if sent_count >= 10 || total_bytes > 10_000 {
                                                logger_clone.info(format!(
                                                    "[DTLS] ✓ {} paquetes SCTP ({} KB, {} DTLS)",
                                                    sent_count,
                                                    total_bytes / 1024,
                                                    flushed
                                                ));
                                            }
                                        }
                                    }

                                // ============================================================
                                // ============================================================
                                // FASE 3: Recibir paquetes DTLS con manejo de fragmentos
                                // ============================================================

                                let now = Instant::now();
                                let timeout_duration = if let Some(timeout_instant) = next_timeout {
                                    let dtls_timeout = if timeout_instant > now {
                                        timeout_instant - now
                                    } else {
                                        Duration::from_millis(0)
                                    };
                                    dtls_timeout.min(Duration::from_millis(10))
                                } else {
                                    Duration::from_millis(10)
                                };

                                match dtls_rx.recv_timeout(timeout_duration) {
                                    Ok(packet) => {
                                        logger_clone.info(format!(
                                            "[DTLS] ← Paquete recibido: {} bytes",
                                            packet.len()
                                        ));

                                        // RESET timeout cuando llega un paquete
                                        fragment_timeout = Instant::now();

                                        match dtls.handle_packet(&packet) {
                                            Ok(_) => {
                                                // Paquete procesado - limpiar buffer
                                                if !fragment_buffer.is_empty() {
                                                    logger_clone.info(format!(
                                                        "[DTLS] ✓ Paquete completo procesado (descartando {} bytes de buffer)",
                                                        fragment_buffer.len()
                                                    ));
                                                    fragment_buffer.clear();
                                                }
                                            }

                                            Err(dimpl::Error::ParseIncomplete) => {
                                                logger_clone.info(format!(
                                                    "[DTLS] ParseIncomplete - Acumulando {} bytes (buffer: {} → {})",
                                                    packet.len(),
                                                    fragment_buffer.len(),
                                                    fragment_buffer.len() + packet.len()
                                                ));

                                                fragment_buffer.extend_from_slice(&packet);

                                                // Intentar procesar el buffer acumulado
                                                match dtls.handle_packet(&fragment_buffer) {
                                                    Ok(_) => {
                                                        logger_clone.info(format!(
                                                            "[DTLS] ✓ Fragmento reconstruido ({} bytes total)",
                                                            fragment_buffer.len()
                                                        ));
                                                        fragment_buffer.clear();
                                                    }
                                                    Err(dimpl::Error::ParseIncomplete) => {
                                                        logger_clone.info(
                                                            "[DTLS] Esperando más fragmentos...".to_string()
                                                        );

                                                        // Límite de seguridad
                                                        if fragment_buffer.len() > 65000 {
                                                            logger_clone.error(
                                                                "[DTLS] Buffer overflow, descartando".to_string()
                                                            );
                                                            fragment_buffer.clear();
                                                        }
                                                    }
                                                    Err(e) => {
                                                        logger_clone.error(format!(
                                                            "[DTLS] Error en buffer: {:?}",
                                                            e
                                                        ));
                                                        fragment_buffer.clear();
                                                    }
                                                }
                                            }

                                            Err(e) => {
                                                logger_clone.error(format!(
                                                    "[DTLS] Error procesando paquete: {:?}",
                                                    e
                                                ));
                                                fragment_buffer.clear();
                                            }
                                        }
                                    }

                                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                        // TIMEOUT: Limpiar buffer si pasó mucho tiempo
                                        if !fragment_buffer.is_empty() &&
                                        fragment_timeout.elapsed() > FRAGMENT_TIMEOUT
                                        {
                                            logger_clone.error(format!(
                                                "[DTLS TIMEOUT] Descartando {} bytes de buffer incompleto",
                                                fragment_buffer.len()
                                            ));
                                            fragment_buffer.clear();
                                        }

                                        // Manejar timeout DTLS normal
                                        if let Some(timeout_instant) = next_timeout {
                                            if now >= timeout_instant {
                                                if let Err(e) = dtls.handle_timeout(now) {
                                                    logger_clone.error(format!(
                                                        "[DTLS] Error en timeout: {:?}",
                                                        e
                                                    ));
                                                    return;
                                                }
                                            }
                                        }
                                    }

                                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                        logger_clone.error("[DTLS] Canal desconectado".to_string());
                                        return;
                                    }
                                }

                                // ============================================================
                                // FASE 4: Procesar SCTP Tick & Events
                                // ============================================================
                                sctp_transport.handle_timeout(Instant::now());
                                sctp_transport.handle_endpoint_event();

                                sctp_transport.poll_transmit(Instant::now());

                                while let Some(event) = sctp_transport.poll_events() {
                                    match event {
                                        sctp_proto::Event::Connected => {
                                            logger_clone.info("[SCTP] ✓ Handshake SCTP completado".to_string());
                                            logger_clone.info(format!(
                                                "[SCTP] Notificando al manager (dirección: {:p})",
                                                Arc::as_ptr(&sctp_manager_clone)
                                            ));

                                            if let Err(e) = sctp_manager_clone.on_channel_ready() {
                                                logger_clone.error(format!(
                                                    "[SCTP] Error notificando ready: {}",
                                                    e
                                                ));
                                            } else {
                                                logger_clone.info(
                                                    "[SCTP] ✓ Manager notificado exitosamente".to_string()
                                                );
                                            }
                                        }
                                        sctp_proto::Event::Stream(sctp_proto::StreamEvent::Readable { id }) => {
                                            let mut assoc_guard = secure_lock(&sctp_transport.assoc);
                                            if let Some(ref mut assoc) = *assoc_guard {
                                                if let Ok(mut stream) = assoc.stream(id) {
                                                    while let Ok(Some(chunks)) = stream.read_sctp() {
                                                        let ppi = chunks.ppi;
                                                        let mut local_buf = vec![0u8; chunks.len()];

                                                        if let Ok(amount) = chunks.read(&mut local_buf) {
                                                            let buf = &local_buf[..amount];
                                                            if buf.is_empty() { continue; }

                                                            if ppi == sctp_proto::PayloadProtocolIdentifier::Dcep {
                                                                match DcepMessage::from_bytes(buf) {
                                                                    DcepMessage::DataChannelOpen { .. } => {
                                                                        logger_clone.info("[DCEP] Recibido DATA_CHANNEL_OPEN. Enviando ACK...".to_string());

                                                                        let ack = DcepMessage::DataChannelAck.to_bytes();
                                                                        if let Err(e) = stream.write_sctp(&ack, sctp_proto::PayloadProtocolIdentifier::Dcep) {
                                                                            logger_clone.error(format!("[DCEP] Error enviando ACK: {:?}", e));
                                                                        } else {
                                                                            let mut dcep_guard = secure_lock(&sctp_transport.dcep_streams);
                                                                            dcep_guard.insert(id, true);
                                                                        }
                                                                    }
                                                                    DcepMessage::DataChannelAck => {
                                                                        logger_clone.info("[DCEP] Recibido DATA_CHANNEL_ACK. Canal establecido (DCEP Handshake Completado).".to_string());
                                                                        let mut dcep_guard = secure_lock(&sctp_transport.dcep_streams);
                                                                        dcep_guard.insert(id, true);
                                                                    }
                                                                    DcepMessage::Unknown(msg_type) => {
                                                                        logger_clone.error(format!("[DCEP] Recibido mensaje DCEP desconocido: 0x{:02x}", msg_type));
                                                                    }
                                                                }
                                                                continue;
                                                            }

                                                            match SctpMessage::from_bytes(buf) {
                                                                Ok(msg) => {
                                                                    SctpChannelManager::handle_incoming_message(
                                                                        msg,
                                                                        sctp_manager_clone.event_tx.clone(),
                                                                        logger_clone.clone(),
                                                                        sctp_manager_clone.active_receives.clone(),
                                                                        sctp_manager_clone.pending_sends.clone(),
                                                                        sctp_manager_clone.clone(),
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    logger_clone.error(format!("[SCTP] ❌ Error deserializando mensaje: {:?}", e));
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        sctp_proto::Event::HandshakeFailed { reason } => {
                                            logger_clone.error(format!("[SCTP] Handshake falló: {:?}", reason));
                                        }
                                        sctp_proto::Event::AssociationLost { reason, id } => {
                                            logger_clone.error(format!("[SCTP] Asociación perdida ({:?}): {:?}", id, reason));
                                        }
                                        _ => {}
                                    }
                                }
                            }

                        }

                        Err(e) => {
                            logger_clone.error(format!(
                                "[ICE Background] Falló conexión: {}",
                                e
                            ));
                        }
                    }
                }));

                // FIX #6: Manejar panic y reportar error
                if let Err(panic_info) = result {
                    logger_clone.error(format!(
                        "[DTLS PANIC] Thread crasheó para peer '{}': {:?}",
                        remote_ufrag,
                        panic_info
                    ));

                    // Mostrar mensaje más útil si es el panic conocido
                    if let Some(msg) = panic_info.downcast_ref::<String>() {
                        logger_clone.error(format!("[DTLS PANIC] Detalles: {}", msg));
                    } else if let Some(msg) = panic_info.downcast_ref::<&str>() {
                        logger_clone.error(format!("[DTLS PANIC] Detalles: {}", msg));
                    }
                }
            })
            .map_err(|e| Error::CriticalIO(format!("No se pudo lanzar el thread DTLS: {}", e)))?;

        Ok(peer_id)
    }

    pub fn mark_active(&mut self, peer_id: &PeerId) {
        if let Some(peer) = self.peers.get_mut(peer_id) {
            peer.is_active = true;
            peer.last_seen = Instant::now();
        }
    }

    pub fn update_last_seen(&mut self, peer_id: &PeerId) {
        if let Some(peer) = self.peers.get_mut(peer_id) {
            peer.last_seen = Instant::now();
        }
    }

    pub fn get_peer(&self, peer_id: &PeerId) -> Option<&PeerInfo> {
        self.peers.get(peer_id)
    }

    pub fn get_peer_by_addr(&self, addr: &SocketAddr) -> Option<&PeerInfo> {
        self.peers
            .values()
            .find(|p| p.remote_addr == *addr || p.sctp_remote_addr == Some(*addr))
    }

    pub fn get_peer_by_addr_mut(&mut self, addr: &SocketAddr) -> Option<&mut PeerInfo> {
        self.peers
            .values_mut()
            .find(|p| p.remote_addr == *addr || p.sctp_remote_addr == Some(*addr))
    }

    /// Busca un peer que tenga registrado el SSRC especificado.
    pub fn get_peer_by_ssrc(&self, ssrc: u32) -> Option<&PeerInfo> {
        self.peers.values().find(|p| p.ssrcs.contains(&ssrc))
    }

    /// Añade un SSRC al peer identificado por `peer_id`.
    /// Si el SSRC no existía, inicializa una entrada vacía de RemoteRtcpStats para ese SSRC.
    pub fn set_peer_ssrc(&mut self, peer_id: &PeerId, ssrc: u32) {
        if let Some(peer) = self.peers.get_mut(peer_id) {
            if peer.ssrcs.insert(ssrc) {
                // solo si fue insertado nuevo: inicializamos stats vacías para ese ssrc
                peer.remote_stats
                    .entry(ssrc)
                    .or_insert_with(|| RemoteRtcpStats {
                        base_seq: 0,
                        highest_seq: 0,
                        packets_received: 0,
                        cumulative_lost: 0,
                        jitter: 0,
                        transit: 0,
                        last_sr_ntp: 0,
                        last_sr_arrival: Instant::now(),
                        clock_rate: 90_000, // por defecto video (puedes ajustar luego si es audio)
                        first_arrival: Instant::now(),
                        first_rtp_timestamp: 0,
                    });
            }
        }
    }

    /// Obtiene mutable reference a las RemoteRtcpStats para un ssrc dado, si existe.
    pub fn get_remote_stats_mut(&mut self, ssrc: u32) -> Option<&mut RemoteRtcpStats> {
        // buscamos el peer que tenga ese ssrc
        if let Some(peer) = self.peers.values_mut().find(|p| p.ssrcs.contains(&ssrc)) {
            return peer.remote_stats.get_mut(&ssrc);
        }
        None
    }

    /// Obtiene referencia a RemoteRtcpStats para un ssrc dado, si existe.
    pub fn get_remote_stats(&self, ssrc: u32) -> Option<&RemoteRtcpStats> {
        if let Some(peer) = self.peers.values().find(|p| p.ssrcs.contains(&ssrc)) {
            return peer.remote_stats.get(&ssrc);
        }
        None
    }

    pub fn get_active_peers(&self) -> Vec<&PeerInfo> {
        self.peers.values().filter(|p| p.is_active).collect()
    }

    pub fn cleanup_inactive(&mut self, timeout: Duration) -> Vec<PeerId> {
        let now = Instant::now();
        let mut removed = Vec::new();

        self.peers.retain(|id, peer| {
            if peer.is_active && now.duration_since(peer.last_seen) > timeout {
                self.logger
                    .info(format!("[Peer] Timeout para peer '{}'", peer.ice_ufrag));
                removed.push(id.clone());
                false
            } else {
                true
            }
        });

        removed
    }

    pub fn remove_peer(&mut self, id: &PeerId) {
        if self.peers.remove(id).is_some() {
            self.logger.info(format!(
                "[PeerState] Peer '{}' eliminado correctamente",
                id.0
            ));
        } else {
            self.logger.info(format!(
                "[PeerState] Intento de eliminar peer inexistente: {}",
                id.0
            ));
        }
    }

    pub fn disconnect_from_all_peers(&mut self) {
        self.logger
            .info("[Peer] Desconectando todos los peers...".to_string());
        self.peers.clear();
    }
}

pub type SharedPeerState = Arc<Mutex<PeerState>>;

pub fn create_peer_state(
    local_sdp: Sdp,
    socket: Arc<UdpSocket>,
    sctp_socket: Arc<UdpSocket>,
    dlts_cert: DtlsCertificateWrapper,
    logger: Logger,
) -> SharedPeerState {
    Arc::new(Mutex::new(PeerState::new(
        local_sdp,
        socket,
        sctp_socket,
        dlts_cert,
        logger,
    )))
}

#[cfg(test)]
mod peer_tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn setup_peer_state() -> PeerState {
        let logger = Logger::new("test_logger", false).unwrap();
        let sdp = Sdp::default();
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
        let sctp_socket = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
        let cert = DtlsCertificateWrapper::generate().unwrap();
        PeerState::new(sdp, socket, sctp_socket, cert, logger)
    }

    fn insert_dummy_peer(state: &mut PeerState, id_str: &str, port: u16) -> PeerId {
        let peer_id = PeerId(id_str.to_string());
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), port);

        let info = PeerInfo {
            id: peer_id.clone(),
            remote_addr: addr,
            sctp_remote_addr: Some(addr),
            ice_ufrag: id_str.to_string(),
            last_seen: Instant::now(),
            is_active: false,
            ssrcs: HashSet::new(),
            ice_agent: None,
            remote_stats: HashMap::new(),
            srtp_send: Arc::new(Mutex::new(None)),
            srtp_recv: Arc::new(Mutex::new(None)),
            dtls_tx: None,
            sctp_tx: None,
            dtls_app_tx: None,
            sctp_manager: None,
            srtp_auth_failures: 0,
            srtp_video_auth_failures: 0,
            srtp_roc: 0,
            sctp_transport: None,
        };
        state.peers.insert(peer_id.clone(), info);
        peer_id
    }

    #[test]
    fn test_peer_state_creation() {
        let state = setup_peer_state();
        assert!(state.peers.is_empty());
        assert!(state.stun_tx.is_none());
    }

    #[test]
    fn test_mark_active_and_seen() {
        let mut state = setup_peer_state();
        let pid = insert_dummy_peer(&mut state, "peer1", 8000);

        assert!(!state.get_peer(&pid).unwrap().is_active);

        state.mark_active(&pid);
        assert!(state.get_peer(&pid).unwrap().is_active);

        let first_seen = state.get_peer(&pid).unwrap().last_seen;
        std::thread::sleep(Duration::from_millis(10));
        state.update_last_seen(&pid);

        assert!(state.get_peer(&pid).unwrap().last_seen > first_seen);
    }

    #[test]
    fn test_peer_retrieval() {
        let mut state = setup_peer_state();
        let pid = insert_dummy_peer(&mut state, "peer_a", 9000);
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), 9000);

        assert!(state.get_peer(&pid).is_some());
        assert!(state.get_peer_by_addr(&addr).is_some());
        assert!(state.get_peer_by_addr_mut(&addr).is_some());
        assert_eq!(state.get_peer(&pid).unwrap().remote_addr, addr);
    }

    #[test]
    fn test_peer_ssrc_and_stats() {
        let mut state = setup_peer_state();
        let pid = insert_dummy_peer(&mut state, "peer_ssrc", 9001);

        state.set_peer_ssrc(&pid, 12345);

        let peer = state.get_peer_by_ssrc(12345).unwrap();
        assert_eq!(peer.id, pid);
        assert!(peer.ssrcs.contains(&12345));
        assert!(state.get_remote_stats(12345).is_some());

        if let Some(stats) = state.get_remote_stats_mut(12345) {
            stats.packets_received += 10;
        }
        assert_eq!(state.get_remote_stats(12345).unwrap().packets_received, 10);
    }

    #[test]
    fn test_cleanup_inactive_and_remove() {
        let mut state = setup_peer_state();
        let pid1 = insert_dummy_peer(&mut state, "peer1", 9002);
        let pid2 = insert_dummy_peer(&mut state, "peer2", 9003);

        state.mark_active(&pid1);
        std::thread::sleep(Duration::from_millis(50));

        let removed = state.cleanup_inactive(Duration::from_millis(10));
        assert!(removed.contains(&pid1));
        assert!(!removed.contains(&pid2));

        assert!(state.get_peer(&pid1).is_none());
        assert!(state.get_peer(&pid2).is_some());

        state.remove_peer(&pid2);
        assert!(state.get_peer(&pid2).is_none());
    }

    #[test]
    fn test_disconnect_all() {
        let mut state = setup_peer_state();
        insert_dummy_peer(&mut state, "p1", 1000);
        insert_dummy_peer(&mut state, "p2", 1001);

        assert_eq!(state.peers.len(), 2);
        state.disconnect_from_all_peers();
        assert!(state.peers.is_empty());
    }
}
