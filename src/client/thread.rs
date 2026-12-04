use crate::{
    client::{
        call::rtc_engine::EngineEvent,
        packets::{
            network::NetworkPacket,
            rtp::{RtpPacket, RtpSession},
        },
        peer::{PeerInfo, PeerState, SharedPeerState},
        rtcp::{
            packet::{
                build_reception_reports, now_ntp, update_remote_rtcp_stats, RtcpHeader, RtcpPacket,
                RtcpPacketType,
            },
            rr::{RemoteRtcpStats, RrPacket},
            sr::{LocalRtcpStats, RtcpSenderInfo, SrPacket},
        },
    },
    logger::Logger,
    sync_utils::secure_lock,
};
use std::{
    net::{SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub struct JitterBufferConfig {
    pub jitter_delay_ms: u64,
    pub local_ssrc: u32,
    pub peer_state: SharedPeerState,
    pub sender_tx: Sender<(SocketAddr, NetworkPacket)>,
}

fn activate_peer(state: &mut PeerState, addr: &std::net::SocketAddr) {
    if let Some(peer) = state.get_peer_by_addr(addr) {
        let peer_id = peer.id.clone();
        let was_active = peer.is_active;
        let ice_ufrag = peer.ice_ufrag.clone();

        state.mark_active(&peer_id);

        if !was_active {
            state.logger.info(format!(
                "[ICE] Conexión establecida con '{}' ({})",
                ice_ufrag, addr
            ));
        }
    }
}

pub fn rtp_sender_thread(
    receiver: Receiver<(SocketAddr, NetworkPacket)>,
    socket: Arc<UdpSocket>,
    local_stats: Arc<Mutex<LocalRtcpStats>>,
    logger: Logger,
) {
    use std::collections::VecDeque;
    use std::sync::mpsc;

    let (sctp_internal_tx, sctp_internal_rx) =
        mpsc::sync_channel::<(SocketAddr, NetworkPacket)>(2000);

    // Thread dedicado exclusivamente a SCTP

    {
        let socket_sctp = socket.clone();
        let logger_sctp = logger.clone();

        thread::spawn(move || {
            let mut sctp_sent = 0u64;
            let mut sctp_failed = 0u64;

            logger_sctp.info("[SCTP SENDER] Thread dedicado iniciado".to_string());

            for (addr, packet) in sctp_internal_rx {
                let bytes = packet.to_bytes();

                match socket_sctp.send_to(&bytes, addr) {
                    Ok(_) => {
                        sctp_sent += 1;
                        if sctp_sent.is_multiple_of(500) {
                            logger_sctp
                                .info(format!("[SCTP SENDER] {} chunks enviados", sctp_sent));
                        }
                    }
                    Err(e) => {
                        sctp_failed += 1;
                        if sctp_failed % 50 == 1 {
                            logger_sctp.error(format!(
                                "[SCTP SENDER] Error enviando chunk: {} \
                                 (fallos acumulados: {})",
                                e, sctp_failed
                            ));
                        }
                    }
                }
            }

            logger_sctp.info(format!(
                "[SCTP SENDER] Thread finalizado — \
                 enviados={}, fallos={}",
                sctp_sent, sctp_failed
            ));
        });
    }

    // Thread principal: solo maneja RTCP, Audio y Video

    let mut rtcp_queue: VecDeque<(SocketAddr, NetworkPacket)> = VecDeque::new();
    let mut audio_queue: VecDeque<(SocketAddr, NetworkPacket)> = VecDeque::new();
    let mut video_queue: VecDeque<(SocketAddr, NetworkPacket)> = VecDeque::new();

    const MAX_RTCP: usize = 50;
    const MAX_AUDIO: usize = 100;
    const MAX_VIDEO: usize = 300;

    const BUDGET_RTCP: usize = 5;
    const BUDGET_AUDIO: usize = 15;
    const BUDGET_VIDEO: usize = 15;

    let mut audio_dropped = 0u64;
    let mut video_dropped = 0u64;
    let mut sctp_blocked = 0u64;
    let mut stats_counter = 0u64;

    for (addr, packet) in &receiver {
        match &packet {
            NetworkPacket::Rtcp(_) => {
                if rtcp_queue.len() >= MAX_RTCP {
                    rtcp_queue.pop_front(); // descartar el más viejo
                }
                rtcp_queue.push_back((addr, packet));
            }

            NetworkPacket::Rtp(rtp) => {
                if rtp.header.payload_type == 111 {
                    // Audio: descartar frame viejo si cola llena
                    if audio_queue.len() >= MAX_AUDIO {
                        audio_queue.pop_front();
                        audio_dropped += 1;
                        if audio_dropped % 50 == 1 {
                            logger.error(format!(
                                "[SENDER] Audio: {} frames dropeados",
                                audio_dropped
                            ));
                        }
                    }
                    audio_queue.push_back((addr, packet));
                } else {
                    // Video: descartar si cola llena
                    if video_queue.len() >= MAX_VIDEO {
                        video_queue.pop_front();
                        video_dropped += 1;
                        if video_dropped % 100 == 1 {
                            logger.info(format!(
                                "[SENDER] Video: {} paquetes dropeados",
                                video_dropped
                            ));
                        }
                    }
                    video_queue.push_back((addr, packet));
                }
            }

            // consume continuamente.
            NetworkPacket::DataChannel(_) => match sctp_internal_tx.try_send((addr, packet)) {
                Ok(_) => {}

                Err(mpsc::TrySendError::Full((failed_addr, failed_packet))) => {
                    sctp_blocked += 1;

                    logger.info(format!(
                        "[SENDER] SCTP cola llena, esperando \
                            (bloqueados: {})",
                        sctp_blocked
                    ));

                    thread::sleep(Duration::from_millis(2));

                    if let Err(e) = sctp_internal_tx.send((failed_addr, failed_packet)) {
                        logger.error(format!(
                            "[SENDER] SCTP chunk perdido definitivamente \
                                (bloqueados: {}): {:?}",
                            sctp_blocked, e
                        ));
                    }
                }

                Err(mpsc::TrySendError::Disconnected(_)) => {
                    logger.error("[SENDER] SCTP thread desconectado".to_string());
                }
            },
        }

        let mut sent_rtcp = 0;
        while sent_rtcp < BUDGET_RTCP {
            match rtcp_queue.pop_front() {
                Some((a, p)) => {
                    let bytes = p.to_bytes();
                    let _ = socket.send_to(&bytes, a);
                    sent_rtcp += 1;
                }
                None => break,
            }
        }

        let mut sent_audio = 0;
        while sent_audio < BUDGET_AUDIO {
            match audio_queue.pop_front() {
                Some((a, p)) => {
                    if let NetworkPacket::Rtp(ref rtp) = p {
                        if let Ok(mut stats) = local_stats.lock() {
                            stats.packets_sent = stats.packets_sent.wrapping_add(1);
                            stats.bytes_sent =
                                stats.bytes_sent.wrapping_add(rtp.payload.len() as u32);
                        }
                    }
                    let bytes = p.to_bytes();
                    let _ = socket.send_to(&bytes, a);
                    sent_audio += 1;
                }
                None => break,
            }
        }

        let mut sent_video = 0;
        while sent_video < BUDGET_VIDEO {
            match video_queue.pop_front() {
                Some((a, p)) => {
                    if let NetworkPacket::Rtp(ref rtp) = p {
                        if let Ok(mut stats) = local_stats.lock() {
                            stats.packets_sent = stats.packets_sent.wrapping_add(1);
                            stats.bytes_sent =
                                stats.bytes_sent.wrapping_add(rtp.payload.len() as u32);
                            stats.last_rtp_timestamp = rtp.header.timestamp;
                        }
                    }
                    let bytes = p.to_bytes();
                    let _ = socket.send_to(&bytes, a);
                    sent_video += 1;
                }
                None => break,
            }
        }

        stats_counter += 1;
        if stats_counter.is_multiple_of(2000) {
            let total = rtcp_queue.len() + audio_queue.len() + video_queue.len();

            if total > 30 || sctp_blocked > 0 {
                logger.info(format!(
                    "[SENDER] Colas → RTCP:{} Audio:{} Video:{} \
                     | SCTP bloqueados={} \
                     | Drop: audio={} video={}",
                    rtcp_queue.len(),
                    audio_queue.len(),
                    video_queue.len(),
                    sctp_blocked,
                    audio_dropped,
                    video_dropped,
                ));
            }

            if audio_queue.len() > 50 {
                logger.error(format!(
                    "[SENDER] Audio crítico: {} frames (~{}ms retraso)",
                    audio_queue.len(),
                    audio_queue.len() * 20
                ));
            }
        }

        if audio_queue.len() > 30 {
            // Audio muy acumulado: procesar sin pausa
            continue;
        } else if video_queue.len() > 200 {
            // Video saturado: pequeña pausa para dejar que
            // el encoder reduzca su tasa
            thread::sleep(Duration::from_micros(200));
        }
    }

    logger.info(format!(
        "[SENDER] Thread finalizado — \
         Audio drop={}, Video drop={}",
        audio_dropped, video_dropped
    ));
}

pub fn socket_reader_thread(
    running: Arc<AtomicBool>,
    socket: Arc<UdpSocket>,
    route_tx: Sender<(SocketAddr, Vec<u8>)>,
    logger: Logger,
) {
    let mut buf = [0u8; 65536];
    while running.load(Ordering::SeqCst) {
        match socket.recv_from(&mut buf) {
            Ok((n, addr)) => {
                let _ = route_tx.send((addr, buf[..n].to_vec()));
            }
            Err(e) => {
                if e.kind() == std::io::ErrorKind::WouldBlock {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        }
    }
    logger.info("[THREAD] Thread de lectura del socket finalizado correctamente".to_string());
}

pub fn packet_router_thread(
    route_rx: Receiver<(SocketAddr, Vec<u8>)>,
    rtp_video_tx: Sender<(SocketAddr, Vec<u8>)>,
    rtp_audio_tx: Sender<(SocketAddr, Vec<u8>)>,
    rtcp_tx: Sender<(SocketAddr, Vec<u8>)>,
    stun_tx: Sender<(SocketAddr, Vec<u8>)>,
    peer_state: SharedPeerState,
    logger: Logger,
) {
    for (addr, data) in route_rx {
        // ---------------- STUN ----------------
        if data.len() >= 20 {
            let c0 = data[0];
            let c1 = data[1];
            if (c0 == 0x01 || c0 == 0x00) && c1 == 0x01 {
                let _ = stun_tx.send((addr, data));
                continue;
            }
        }
        // ---------------- DTLS ----------------
        if !data.is_empty() && data[0] >= 20 && data[0] <= 63 {
            if let Ok(state) = peer_state.lock() {
                if let Some(peer) = state.get_peer_by_addr(&addr) {
                    if let Some(tx) = &peer.dtls_tx {
                        let _ = tx.send(data);
                    }
                }
            }
            continue;
        }
        // ---------------- RTCP ----------------
        if RtcpPacket::is_rtcp(&data) {
            let _ = rtcp_tx.send((addr, data));
            continue;
        }
        // ---------------- RTP (DEMUX AUDIO / VIDEO) ----------------
        if RtpPacket::is_rtp(&data) {
            if let Ok(rtp) = RtpPacket::from_bytes(&data) {
                match rtp.header.payload_type {
                    111 => {
                        // Opus → AUDIO
                        let _ = rtp_audio_tx.send((addr, data));
                    }
                    _ => {
                        // Todo lo demás → VIDEO
                        let _ = rtp_video_tx.send((addr, data));
                    }
                }
            } else {
                // Si no se puede parsear, lo mandamos a video para no romper compatibilidad
                let _ = rtp_video_tx.send((addr, data));
            }
            continue;
        }
        logger.info(format!("[Router] Paquete desconocido de {}", addr));
    }
    logger.info("[THREAD] Thread del router finalizado correctamente".to_string());
}

pub fn rtcp_sender_thread(
    running: Arc<AtomicBool>,
    peer_state: SharedPeerState,
    local_stats: Arc<Mutex<LocalRtcpStats>>,
    sender_tx: Sender<(SocketAddr, NetworkPacket)>,
    rtp_session: Arc<RtpSession>,
    _logger: Logger,
) {
    while running.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(1000));
        let local_ssrc = rtp_session.ssrc();
        let peers: Vec<PeerInfo> = {
            let state = secure_lock(&peer_state);
            state.get_active_peers().into_iter().cloned().collect()
        };

        if peers.is_empty() {
            continue;
        }

        let stats = secure_lock(&local_stats);
        let _send_sr = stats.packets_sent > 0;

        for peer in peers {
            let report_blocks = build_reception_reports(&peer);

            // 1. SIEMPRE enviamos RR
            if !report_blocks.is_empty() {
                let rr = RrPacket {
                    header: RtcpHeader {
                        version: 2,
                        padding: false,
                        report_count: report_blocks.len() as u8,
                        packet_type: RtcpPacketType::Rr,
                        length: 0,
                    },
                    ssrc: local_ssrc,
                    reports: report_blocks.clone(),
                };

                let _ = sender_tx.send((peer.remote_addr, NetworkPacket::Rtcp(RtcpPacket::Rr(rr))));
            }

            // 2. SOLO enviamos SR si efectivamente somos sender
            if stats.packets_sent > 0 {
                let sr = SrPacket {
                    header: RtcpHeader {
                        version: 2,
                        padding: false,
                        report_count: report_blocks.len() as u8,
                        packet_type: RtcpPacketType::Sr,
                        length: 0,
                    },
                    ssrc: local_ssrc,
                    sender_info: RtcpSenderInfo {
                        ntp_timestamp: now_ntp(),
                        rtp_timestamp: stats.last_rtp_timestamp,
                        packet_count: stats.packets_sent,
                        octet_count: stats.bytes_sent,
                    },
                    reports: report_blocks,
                };

                let _ = sender_tx.send((peer.remote_addr, NetworkPacket::Rtcp(RtcpPacket::Sr(sr))));
            }
        }
    }
}

pub fn rtcp_handler_thread(
    rtcp_rx: Receiver<(SocketAddr, Vec<u8>)>,
    peer_state: SharedPeerState,
    event_tx: Sender<EngineEvent>,
    logger: Logger,
    force_keyframe: Arc<AtomicBool>,
) {
    for (addr, data) in rtcp_rx {
        let packet = RtcpPacket::from_bytes(&data, &logger);
        match packet {
            RtcpPacket::Bye(bye) => {
                let ssrc = bye.ssrc;
                logger.info(format!(
                    "[RTCP] BYE recibido desde {:?} (ssrc {})",
                    addr, ssrc
                ));

                if let Ok(mut state) = peer_state.lock() {
                    // 1) intentamos por SSRC primero
                    if let Some(peer) = state.peers.values_mut().find(|p| p.ssrcs.contains(&ssrc)) {
                        peer.is_active = false;
                        peer.last_seen = Instant::now();
                        let _ = event_tx.send(EngineEvent::Bye(ssrc));
                        continue;
                    }

                    // 2) fallback por dirección
                    if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                        peer.is_active = false;
                        peer.last_seen = Instant::now();
                        // si tenía algún ssrc conocido, avisamos el primero (si existe)
                        if let Some(&some_ssrc) = peer.ssrcs.iter().next() {
                            let _ = event_tx.send(EngineEvent::Bye(some_ssrc));
                        }
                    }
                }
            }

            RtcpPacket::Sr(sr) => {
                if let Ok(mut state) = peer_state.lock() {
                    if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                        let sender_ssrc = sr.ssrc;

                        // Aseguramos que exista una entrada RemoteRtcpStats para este SSRC
                        let stats = peer.remote_stats.entry(sender_ssrc).or_insert_with(|| {
                            RemoteRtcpStats {
                                base_seq: 0,
                                highest_seq: 0,
                                packets_received: 0,
                                cumulative_lost: 0,
                                jitter: 0,
                                transit: 0,
                                last_sr_ntp: 0,
                                last_sr_arrival: Instant::now(),
                                clock_rate: 90_000, // por defecto video, si detecta audio ajustar a 48_000
                                first_arrival: Instant::now(),
                                first_rtp_timestamp: 0,
                            }
                        });

                        // Actualizamos información del SR
                        stats.last_sr_ntp = (sr.sender_info.ntp_timestamp >> 16) as u32;
                        stats.last_sr_arrival = Instant::now();

                        logger.info(format!(
                            "[RTCP] SR recibido de {}: jitter ~ {:.2} ms, lost={}, highest_seq={}",
                            addr,
                            (stats.jitter as f64 / stats.clock_rate as f64) * 1000.0,
                            stats.cumulative_lost,
                            stats.highest_seq,
                        ));

                        let jitter_ms = (stats.jitter as f64 / stats.clock_rate as f64) * 1000.0;

                        let media = if stats.clock_rate == 48_000 {
                            crate::client::call::rtc_engine::RtcpMediaKind::Audio
                        } else {
                            crate::client::call::rtc_engine::RtcpMediaKind::Video
                        };

                        let _ = event_tx.send(EngineEvent::RtcpStats(
                            crate::client::call::rtc_engine::RtcpStats {
                                fraction_lost: 0,
                                cumulative_lost: stats.cumulative_lost,
                                highest_seq: stats.highest_seq,
                                jitter_ms,
                                source: crate::client::call::rtc_engine::RtcpSource::Sr,
                                media,
                            },
                        ));
                    }
                }
            }

            RtcpPacket::Rr(rr) => {
                if let Ok(mut state) = peer_state.lock() {
                    if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                        for report in &rr.reports {
                            let report_ssrc = report.ssrc;

                            // Aseguramos que exista RemoteRtcpStats para el SSRC del reporte
                            let stats = peer.remote_stats.entry(report_ssrc).or_insert_with(|| {
                                RemoteRtcpStats {
                                    base_seq: 0,
                                    highest_seq: report.highest_seq,
                                    packets_received: 0,
                                    cumulative_lost: report.cumulative_lost,
                                    jitter: report.jitter,
                                    transit: 0,
                                    last_sr_ntp: 0,
                                    last_sr_arrival: Instant::now(),
                                    clock_rate: 90_000, // fallback: video 90k, si detects audio ajustar a 48_000
                                    first_arrival: Instant::now(),
                                    first_rtp_timestamp: 0,
                                }
                            });

                            // Actualizamos campos a partir del RR
                            stats.jitter = report.jitter;
                            stats.cumulative_lost = report.cumulative_lost;
                            stats.highest_seq = report.highest_seq;

                            // Calculamos jitter en ms usando el clock_rate guardado
                            let jitter_ms =
                                (report.jitter as f64 / stats.clock_rate as f64) * 1000.0;

                            let media = if stats.clock_rate == 48_000 {
                                crate::client::call::rtc_engine::RtcpMediaKind::Audio
                            } else {
                                crate::client::call::rtc_engine::RtcpMediaKind::Video
                            };

                            let _ = event_tx.send(EngineEvent::RtcpStats(
                                crate::client::call::rtc_engine::RtcpStats {
                                    fraction_lost: report.fraction_lost,
                                    cumulative_lost: report.cumulative_lost,
                                    highest_seq: report.highest_seq,
                                    jitter_ms,
                                    source: crate::client::call::rtc_engine::RtcpSource::Rr,
                                    media,
                                },
                            ));
                        }
                    }
                }
            }

            RtcpPacket::Pli(pli) => {
                logger.info(format!(
                    "[RTCP] PLI recibido de {:?} (Sender SSRC: {}, Media SSRC: {})",
                    addr, pli.sender_ssrc, pli.media_ssrc
                ));
                // Avisamos al encoder que genere un Keyframe pronto
                force_keyframe.store(true, Ordering::Relaxed);
            }
        }
    }
    logger.info("[THREAD] Thread de rtcp_handler finalizado correctamente".to_string());
}

pub fn stun_handler_thread(
    stun_rx: Receiver<(SocketAddr, Vec<u8>)>,
    socket: Arc<UdpSocket>,
    peer_state: SharedPeerState,
    logger: Logger,
) {
    for (addr, data) in stun_rx {
        if data.len() >= 20 && data[0] == 0x00 && data[1] == 0x01 {
            let mut response = Vec::new();
            response.extend_from_slice(&[0x01, 0x01, 0x00, 0x00]);
            response.extend_from_slice(&data[4..20]);
            if socket.send_to(&response, addr).is_ok() {
                if let Ok(mut state) = peer_state.lock() {
                    activate_peer(&mut state, &addr);
                }
            }
            continue;
        } else if data.len() >= 20 && data[0] == 0x01 && data[1] == 0x01 {
            let state_result = peer_state.lock();
            if let Ok(state) = state_result {
                if let Some(ref stun_tx) = state.stun_tx {
                    let _ = stun_tx.send(data.clone());
                }
            }
            if let Ok(mut state) = peer_state.lock() {
                activate_peer(&mut state, &addr);
            }
            continue;
        }
    }
    logger.info("[THREAD] thread del stun finalizado correctamente".to_string());
}

pub fn rtp_handler_thread(
    rtp_rx: Receiver<(SocketAddr, Vec<u8>)>,
    jitter_tx: Sender<(u32, RtpPacket)>,
    peer_state: SharedPeerState,
    remote_ssrc: Arc<Mutex<Option<u32>>>,
    logger: Logger,
) {
    for (addr, data) in rtp_rx {
        // --- Parse RTP ---
        let mut pkt = match RtpPacket::from_bytes(&data) {
            Ok(p) => p,
            Err(_) => continue,
        };

        let ssrc = pkt.header.ssrc;
        let seq = pkt.header.sequence_number;
        let timestamp = pkt.header.timestamp;
        let arrival = Instant::now();

        {
            let mut r = secure_lock(&remote_ssrc);
            if r.is_none() {
                *r = Some(ssrc);
                logger.info(format!("[RTP] SSRC remoto asignado: {}", ssrc));
            }
        }

        // --- Actualizar estado del peer ---
        {
            let mut state = secure_lock(&peer_state);

            if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                peer.ssrcs.insert(ssrc);

                // Asegurar entrada en remote_stats para este SSRC
                let stats = peer
                    .remote_stats
                    .entry(ssrc)
                    .or_insert_with(|| RemoteRtcpStats {
                        base_seq: seq as u32,
                        highest_seq: seq as u32,
                        packets_received: 0,
                        cumulative_lost: 0,
                        jitter: 0,
                        transit: 0,
                        last_sr_ntp: 0,
                        last_sr_arrival: arrival,
                        clock_rate: 90_000, // VIDEO
                        first_arrival: arrival,
                        first_rtp_timestamp: timestamp,
                    });

                // Actualizar estadísticas RTP → RTCP
                update_remote_rtcp_stats(stats, seq, timestamp, arrival);

                // --- SRTP ---
                if let Ok(mut ctx_opt) = peer.srtp_recv.lock() {
                    if let Some(ctx) = ctx_opt.as_mut() {
                        let header_bytes = pkt.header.to_bytes();
                        if ctx.unprotect_rtp(&mut pkt.payload, &header_bytes).is_err() {
                            logger.error("[SRTP] ERROR al desencriptar paquete RTP".to_string());
                            continue;
                        }
                    }
                }
            }
        }

        let _ = jitter_tx.send((ssrc, pkt));
    }

    logger.info("[THREAD] Thread rtp_handler finalizado".to_string());
}
