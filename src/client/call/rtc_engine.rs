use crate::client::threads::video_threads::{
    camera_thread, rtp_packetizer_thread, video_jitter_buffer_thread, vp8_decoder_thread,
    vp8_thread,
};
use crate::{
    client::{
        camera::{CameraController, RgbFrame, VideoConfig},
        connection::Connection,
        packets::{network::NetworkPacket, rtp::RtpPacket},
        peer::PeerState,
        rtcp::{packet::RtcpPacket, sr::LocalRtcpStats},
        sctp_channel::{SctpChannelManager, SctpEvent},
        sdp::Sdp,
        thread::{
            packet_router_thread, rtcp_handler_thread, rtcp_sender_thread, rtp_sender_thread,
            socket_reader_thread, stun_handler_thread,
        },
        threads::{
            audio_threads::{audio_jitter_buffer_thread, rtp_handler_audio_thread},
            video_threads::rtp_handler_video_thread,
        },
    },
    config_loader::Config,
    logger::Logger,
    sync_utils::secure_lock,
};

use crate::client::threads::audio_threads::{
    audio_capture_thread, audio_playback_thread, opus_decoder_thread, opus_encoder_thread,
    rtp_audio_packetizer_thread,
};

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
        Arc, Mutex,
    },
};

#[derive(Debug, Clone, PartialEq)]
pub enum RtcpSource {
    Sr, // Stats related to the Sender (Incoming stream)
    Rr, // Stats related to the Receiver (Outgoing stream)
}

#[derive(Debug, Clone, PartialEq)]
pub enum RtcpMediaKind {
    Audio,
    Video,
}

pub struct RtcpStats {
    pub fraction_lost: u8,
    pub cumulative_lost: i32,
    pub highest_seq: u32,
    pub jitter_ms: f64,
    pub source: RtcpSource,
    pub media: RtcpMediaKind,
}

pub enum EngineEvent {
    Bye(u32),
    RtcpStats(RtcpStats),
}

pub struct Receivers {
    pub rgb_rx_vp8: Receiver<RgbFrame>,
    pub vp8_rx: Receiver<Vec<u8>>,
    pub rtp_batch_rx: Receiver<Vec<RtpPacket>>,
    pub sender_rx: Receiver<(SocketAddr, NetworkPacket)>,
    pub audio_pcm_rx: Receiver<Vec<i16>>,
}

pub struct UiReceivers {
    pub local_rx: Receiver<RgbFrame>,
    pub remote_rx: Receiver<RgbFrame>,
}

pub struct RtcEngine {
    pub connection: Arc<Connection>,
    pub camera_control: Arc<CameraController>,
    pub running: Arc<AtomicBool>,
    pub peer_state: Arc<Mutex<PeerState>>,
    pub logger: Logger,

    // --- Channels principales (media out) ---
    rgb_tx_to_vp8: SyncSender<RgbFrame>,
    vp8_tx: Sender<Vec<u8>>,
    rtp_batch_tx: Sender<Vec<RtpPacket>>,
    sender_tx: Sender<(SocketAddr, NetworkPacket)>,
    event_tx: Sender<EngineEvent>,

    // --- Audio ---
    pub audio_muted: Arc<AtomicBool>,
    audio_pcm_tx: Sender<Vec<i16>>,

    pub sctp_manager: Arc<SctpChannelManager>,

    // --- Media ---
    pub decoders: Arc<Mutex<HashMap<u32, vpx_rs::Decoder>>>,

    // --- UI: 1 canal local, 1 canal remoto ---
    ui_tx_local: SyncSender<RgbFrame>,
    ui_tx_remote: SyncSender<RgbFrame>,

    // --- Para saber cuál SSRC es el remoto principal ---
    pub remote_ssrc: Arc<Mutex<Option<u32>>>,
    pub local_stats: Arc<Mutex<LocalRtcpStats>>,

    // --- Configuración (NUEVO) ---
    pub video_config: VideoConfig,
    pub jitter_delay_ms: u64,
    pub force_keyframe: Arc<AtomicBool>,
}

impl RtcEngine {
    pub fn new(
        connection: Arc<Connection>,
        camera_control: Arc<CameraController>,
        running: Arc<AtomicBool>,
        sdps: (Sdp, Option<Sdp>),
        peer_state: Arc<Mutex<PeerState>>,
        deps: (Logger, Arc<Config>),
        sctp: (Arc<SctpChannelManager>, Receiver<SctpEvent>),
    ) -> (
        Self,
        Receivers,
        UiReceivers,
        Receiver<EngineEvent>,
        Receiver<SctpEvent>,
    ) {
        let (_local_sdp, _remote_sdp) = sdps;
        let (logger, config) = deps;
        let (sctp_manager, sctp_event_rx) = sctp;
        // Cargar parámetros
        let video_config = VideoConfig::from_config(&config);
        let jitter_delay_ms = config.get_int("jitter_buffer_ms", 500) as u64;

        logger.info(format!(
            "[ENGINE] Configurado Video: {}x{} @ {}fps",
            video_config.width, video_config.height, video_config.fps
        ));

        // Log dirección del manager recibido
        logger.info(format!(
            "[ENGINE] Usando SctpChannelManager en dirección: {:p}",
            Arc::as_ptr(&sctp_manager)
        ));

        let (rgb_tx_to_vp8, rgb_rx_vp8) = mpsc::sync_channel(5);
        let (vp8_tx, vp8_rx) = mpsc::channel();
        let (rtp_batch_tx, rtp_batch_rx) = mpsc::channel();
        let (sender_tx, sender_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (audio_pcm_tx, audio_pcm_rx) = mpsc::channel();

        // Audio PCM channel

        // UI: local
        let (ui_tx_local, ui_rx_local_raw) = mpsc::sync_channel(3 /*10 antes */);
        // UI: remoto
        let (ui_tx_remote, ui_rx_remote_raw) = mpsc::sync_channel(3);

        let ui_receivers = UiReceivers {
            local_rx: ui_rx_local_raw,
            remote_rx: ui_rx_remote_raw,
        };

        let engine = Self {
            connection,
            camera_control,
            running,
            peer_state,
            logger: logger.clone(),
            rgb_tx_to_vp8,
            vp8_tx,
            rtp_batch_tx,
            sender_tx: sender_tx.clone(),
            event_tx,
            audio_muted: Arc::new(AtomicBool::new(false)),
            audio_pcm_tx,
            sctp_manager, // USAR el manager que nos pasaron
            decoders: Arc::new(Mutex::new(HashMap::new())),
            ui_tx_local,
            ui_tx_remote,
            remote_ssrc: Arc::new(Mutex::new(None)),
            local_stats: Arc::new(Mutex::new(LocalRtcpStats::default())),
            video_config,
            jitter_delay_ms,
            force_keyframe: Arc::new(AtomicBool::new(false)),
        };

        let receivers = Receivers {
            rgb_rx_vp8,
            vp8_rx,
            rtp_batch_rx,
            sender_rx,
            audio_pcm_rx,
        };

        (engine, receivers, ui_receivers, event_rx, sctp_event_rx)
    }

    pub fn get_sctp_manager(&self) -> Arc<SctpChannelManager> {
        self.sctp_manager.clone()
    }

    pub fn start_camera(&self) {
        let tx_ui = self.ui_tx_local.clone();
        let tx_to_vp8 = self.rgb_tx_to_vp8.clone();
        let camera = self.camera_control.clone();
        let ssrc = self.connection.rtp_session_video.ssrc();

        // Pasamos video_config al hilo de la cámara
        camera_thread(
            self.running.clone(),
            camera,
            tx_to_vp8,
            tx_ui,
            ssrc,
            self.video_config,
        );
    }

    pub fn start_audio(&self) {
        let tx = self.audio_pcm_tx.clone();
        let running = self.running.clone();
        let logger = self.logger.clone();

        audio_capture_thread(running, self.audio_muted.clone(), tx, logger);
    }

    pub fn set_audio_mute(&self, muted: bool) {
        self.audio_muted.store(muted, Ordering::SeqCst);

        if muted {
            self.logger.info("[AUDIO] Micrófono muteado".to_string());
        } else {
            self.logger.info("[AUDIO] Micrófono habilitado".to_string());
        }
    }

    pub fn toggle_audio_mute(&self) -> bool {
        let new_state = !self.audio_muted.load(Ordering::SeqCst);
        self.audio_muted.store(new_state, Ordering::SeqCst);

        if new_state {
            self.logger.info("[AUDIO] Micrófono muteado".to_string());
        } else {
            self.logger.info("[AUDIO] Micrófono habilitado".to_string());
        }

        new_state
    }

    pub fn is_audio_muted(&self) -> bool {
        self.audio_muted.load(Ordering::SeqCst)
    }

    pub fn send_bye(&self) {
        let peers = {
            let state = secure_lock(&self.peer_state);
            state
                .get_active_peers()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>()
        };

        let bye_packet = RtcpPacket::new_bye(
            self.connection.rtp_session_video.ssrc(),
            Some("End call".to_string()),
        );

        for peer in peers {
            let _ = self
                .sender_tx
                .send((peer.remote_addr, NetworkPacket::Rtcp(bye_packet.clone())));

            self.logger
                .info(format!("[RTCP] Enviando Bye a: {:?}", peer.remote_addr));

            for ssrc in &peer.ssrcs {
                self.logger
                    .info(format!("[EVENT] Enviando evento BYE para SSRC {}", ssrc));
                let _ = self.event_tx.send(EngineEvent::Bye(*ssrc));
            }
        }
    }

    pub fn spawn_threads(&self, receivers: Receivers) {
        let running = self.running.clone();
        let socket = self.connection.socket.clone();
        let peer_state = self.peer_state.clone();
        let decoders = self.decoders.clone();
        let remote_ssrc = self.remote_ssrc.clone();
        let ui_tx_remote = self.ui_tx_remote.clone();
        let event_tx = self.event_tx.clone();
        let logger = self.logger.clone();

        // Extraemos configuración para los closures
        let video_config = self.video_config;
        let jitter_delay = self.jitter_delay_ms;
        let force_keyframe = self.force_keyframe.clone();

        // =========================================================
        // ======================= ENVÍO ===========================
        // =========================================================

        // ---------------------- AUDIO ----------------------------

        let (pcm_tx, pcm_rx) = mpsc::channel();
        let (opus_tx, opus_rx) = mpsc::channel();

        // Captura mic
        audio_capture_thread(
            self.running.clone(),
            self.audio_muted.clone(),
            pcm_tx,
            logger.clone(),
        );

        // Encoder Opus
        opus_encoder_thread(pcm_rx, opus_tx, logger.clone());

        // Packetizer RTP Audio
        {
            let tx = self.rtp_batch_tx.clone();
            let rtp_session = self.connection.rtp_session_audio.clone();
            let muted = self.audio_muted.clone();
            let l = logger.clone();

            std::thread::spawn(move || {
                rtp_audio_packetizer_thread(opus_rx, tx, rtp_session, muted, l)
            });
        }

        // ---------------------- VIDEO ----------------------------

        {
            let tx = self.vp8_tx.clone();
            let l = logger.clone();
            let fk = force_keyframe.clone();
            std::thread::spawn(move || vp8_thread(receivers.rgb_rx_vp8, tx, l, video_config, fk));
        }

        {
            let tx = self.rtp_batch_tx.clone();
            let rtp_session = self.connection.rtp_session_video.clone();
            let l = logger.clone();
            std::thread::spawn(move || {
                rtp_packetizer_thread(receivers.vp8_rx, tx, rtp_session, l, video_config)
            });
        }

        // Routing RTP → peers
        {
            let rtp_rx = receivers.rtp_batch_rx;
            let sender_tx = self.sender_tx.clone();
            let peer_state = peer_state.clone();

            std::thread::spawn(move || {
                for batch in rtp_rx {
                    let peers: Vec<_> = {
                        let state = secure_lock(&peer_state);
                        state.get_active_peers().into_iter().cloned().collect()
                    };

                    for peer in peers {
                        for pkt in &batch {
                            let mut pkt = pkt.clone();
                            if let Ok(mut ctx) = peer.srtp_send.lock() {
                                if let Some(ctx) = ctx.as_mut() {
                                    let hdr = pkt.header.to_bytes();
                                    if ctx.protect_rtp(&mut pkt.payload, &hdr).is_err() {
                                        continue;
                                    }
                                }
                            }

                            let _ = sender_tx.send((peer.remote_addr, NetworkPacket::Rtp(pkt)));
                        }
                    }
                }
            });
        }

        // RTCP sender
        {
            let running = self.running.clone();
            let peer_state = self.peer_state.clone();
            let local_stats = self.local_stats.clone();
            let sender_tx = self.sender_tx.clone();
            let rtp_session = self.connection.rtp_session_video.clone();
            let l = logger.clone();

            std::thread::spawn(move || {
                rtcp_sender_thread(running, peer_state, local_stats, sender_tx, rtp_session, l);
            });
        }

        // Socket sender
        {
            let socket = socket.clone();
            let local_stats = self.local_stats.clone();
            let logger = self.logger.clone();
            std::thread::spawn(move || {
                rtp_sender_thread(receivers.sender_rx, socket, local_stats, logger)
            });
        }

        // =========================================================
        // ===================== RECEPCIÓN =========================
        // =========================================================

        let (route_tx, route_rx) = mpsc::channel();
        let (rtp_video_tx, rtp_video_rx) = mpsc::channel();
        let (rtp_audio_tx, rtp_audio_rx) = mpsc::channel();

        let (audio_jitter_tx, audio_jitter_rx) = mpsc::channel::<(u32, RtpPacket)>();
        let (opus_rx_tx, opus_rx) = mpsc::channel::<Vec<u8>>();
        let (pcm_out_tx, pcm_out_rx) = mpsc::channel();

        let (rtcp_tx, rtcp_rx) = mpsc::channel();
        let (stun_tx, stun_rx) = mpsc::channel();
        let (video_jitter_tx, video_jitter_rx) = mpsc::channel();
        let (frame_tx, frame_rx) = mpsc::sync_channel(3);

        // Socket → router
        {
            let running = running.clone();
            let socket = socket.clone();
            let l = logger.clone();
            let route_tx_clone = route_tx.clone();
            std::thread::spawn(move || socket_reader_thread(running, socket, route_tx_clone, l));
        }

        // SCTP Socket → router
        {
            let running = running.clone();
            let sctp_socket = self.connection.sctp_socket.clone();
            let l = logger.clone();
            let route_tx_clone = route_tx.clone();
            std::thread::spawn(move || {
                socket_reader_thread(running, sctp_socket, route_tx_clone, l)
            });
        }

        // Router → RTP / RTCP / STUN
        {
            let peer_state = peer_state.clone();
            let l = logger.clone();
            std::thread::spawn(move || {
                packet_router_thread(
                    route_rx,
                    rtp_video_tx,
                    rtp_audio_tx,
                    rtcp_tx,
                    stun_tx,
                    peer_state,
                    l,
                )
            });
        }

        // STUN
        {
            let socket = socket.clone();
            let peer_state = peer_state.clone();
            let l = logger.clone();
            std::thread::spawn(move || stun_handler_thread(stun_rx, socket, peer_state, l));
        }

        // RTP handler VIDEO
        {
            let peer_state = self.peer_state.clone();
            let remote_ssrc = remote_ssrc.clone();
            let l = logger.clone();
            std::thread::spawn(move || {
                rtp_handler_video_thread(rtp_video_rx, video_jitter_tx, peer_state, remote_ssrc, l)
            });
        }

        // RTP handler AUDIO
        {
            let peer_state = self.peer_state.clone();
            let l = logger.clone();
            std::thread::spawn(move || {
                rtp_handler_audio_thread(rtp_audio_rx, audio_jitter_tx, peer_state, l)
            });
        }

        // Audio jitter buffer → Opus
        {
            let running = running.clone();
            let l = logger.clone();
            std::thread::spawn(move || {
                audio_jitter_buffer_thread(audio_jitter_rx, opus_rx_tx, running, l, jitter_delay)
            });
        }

        // Opus decoder → PCM
        {
            let l = logger.clone();
            std::thread::spawn(move || opus_decoder_thread(opus_rx, pcm_out_tx, l));
        }

        // Audio playback
        {
            let running = running.clone();
            let l = logger.clone();
            std::thread::spawn(move || audio_playback_thread(pcm_out_rx, running, l));
        }

        // RTCP handler
        {
            let peer_state = self.peer_state.clone();
            let event_tx = event_tx.clone();
            let l = logger.clone();
            let fk = force_keyframe.clone();
            std::thread::spawn(move || rtcp_handler_thread(rtcp_rx, peer_state, event_tx, l, fk));
        }

        // Video jitter buffer
        {
            let running = running.clone();
            let l = logger.clone();
            let peer_state = self.peer_state.clone();
            let sender_tx = self.sender_tx.clone();
            let local_ssrc = self.connection.rtp_session_video.ssrc();

            std::thread::spawn(move || {
                video_jitter_buffer_thread(
                    video_jitter_rx,
                    frame_tx,
                    running,
                    l,
                    crate::client::thread::JitterBufferConfig {
                        jitter_delay_ms: jitter_delay,
                        local_ssrc,
                        peer_state,
                        sender_tx,
                    },
                )
            });
        }

        // VP8 decoder
        {
            let l = logger.clone();
            std::thread::spawn(move || {
                vp8_decoder_thread(
                    frame_rx,
                    decoders,
                    ui_tx_remote,
                    remote_ssrc,
                    l,
                    video_config,
                )
            });
        }

        logger.info("[ENGINE] Todos los threads iniciados correctamente".to_string());
    }
}
