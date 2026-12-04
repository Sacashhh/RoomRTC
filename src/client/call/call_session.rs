use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Receiver,
    Arc,
};

use crate::sync_utils::secure_lock;

use crate::{
    client::{
        call::rtc_engine::{EngineEvent, RtcEngine, UiReceivers},
        camera::CameraController,
        connection::Connection,
        peer::{create_peer_state, SharedPeerState},
        sctp_channel::{SctpChannelManager, SctpEvent},
        sdp::Sdp,
    },
    config_loader::Config,
    logger::Logger,
};
pub struct CallSession {
    pub engine: Arc<RtcEngine>,
    pub peer_state: SharedPeerState,
}

impl CallSession {
    pub fn new(
        connection: Arc<Connection>,
        camera: Arc<CameraController>,
        local_sdp: Sdp,
        remote_sdp: Sdp,
        logger: Logger,
        config: Arc<Config>,
    ) -> (
        Self,
        UiReceivers,
        Receiver<EngineEvent>,
        Receiver<SctpEvent>,
    ) {
        let peer_state = create_peer_state(
            local_sdp.clone(),
            connection.socket.clone(),
            connection.sctp_socket.clone(),
            connection.dtls_cert.clone(),
            logger.clone(),
        );

        let running = Arc::new(AtomicBool::new(true));

        // PASO 1: Crear UN SOLO SctpChannelManager
        let (sctp_event_tx, sctp_event_rx) = std::sync::mpsc::channel();
        let (command_tx, _command_rx) = std::sync::mpsc::channel();
        let sctp_manager = Arc::new(SctpChannelManager::new(
            sctp_event_tx,
            peer_state.clone(),
            logger.clone(),
            command_tx.clone(),
        ));

        logger.info(format!(
            "[CallSession] SctpChannelManager creado en dirección: {:p}",
            Arc::as_ptr(&sctp_manager)
        ));

        // PASO 2: Crear canal para datos SCTP
        let (sctp_rx_tx, _sctp_rx) = std::sync::mpsc::channel();

        // PASO 3: Agregar peer con el MISMO manager

        {
            let mut ps = secure_lock(&peer_state);

            let _ = match ps.add_peer(
                &remote_sdp,
                sctp_rx_tx,
                sctp_manager.clone(), // ← MISMO manager
                peer_state.clone(),
            ) {
                Ok(id) => id,
                Err(e) => {
                    logger.error(format!("[CallSession] Error agregando peer inicial: {}", e));
                    crate::client::peer::PeerId("error".to_string())
                }
            };
        }

        logger.info(format!(
            "[CallSession] Peer agregado con manager en dirección: {:p}",
            Arc::as_ptr(&sctp_manager)
        ));

        // PASO 4: Crear RtcEngine pasándole el MISMO manager y receiver
        let (engine, receivers, ui, event_rx, sctp_event_rx_out) = RtcEngine::new(
            connection.clone(),
            camera.clone(),
            running.clone(),
            (local_sdp.clone(), Some(remote_sdp.clone())),
            peer_state.clone(),
            (logger.clone(), config.clone()),
            (sctp_manager.clone(), sctp_event_rx),
        );
        let engine = Arc::new(engine);

        logger.info(format!(
            "[CallSession] RtcEngine creado con manager en dirección: {:p}",
            Arc::as_ptr(&engine.sctp_manager)
        ));

        logger.info("Spawneando threads del motor RTC...".to_string());
        engine.spawn_threads(receivers);
        engine.start_camera();

        let session = Self {
            engine: engine.clone(),
            peer_state,
        };

        (session, ui, event_rx, sctp_event_rx_out)
    }

    pub fn hangup(self) {
        self.engine.send_bye();
        self.engine.camera_control.stop_camera();
        self.engine.running.store(false, Ordering::SeqCst);
        secure_lock(&self.peer_state).disconnect_from_all_peers();
        secure_lock(&self.engine.decoders).clear();
        *secure_lock(&self.engine.remote_ssrc) = None;
    }
}
