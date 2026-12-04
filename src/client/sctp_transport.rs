use crate::client::dcep::DcepMessage;
use crate::logger::Logger;
use crate::sync_utils::secure_lock;
use bytes::Bytes;
use sctp_proto::{Association, AssociationHandle, Endpoint, Event as SctpEvent, Payload};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Instant;

/// Transport layer para SCTP sobre DTLS
#[derive(Debug)]
pub struct SctpTransport {
    logger: Logger,
    pub endpoint: Mutex<Endpoint>,
    assoc_handle: Mutex<Option<AssociationHandle>>,
    pub assoc: Mutex<Option<Association>>,
    is_ready: Mutex<bool>,
    outgoing_dtls_queue: Mutex<VecDeque<Vec<u8>>>,
    pub dcep_streams: Mutex<std::collections::HashMap<u16, bool>>,
}

impl SctpTransport {
    pub fn new(logger: Logger, endpoint: Endpoint) -> Self {
        Self {
            logger,
            endpoint: Mutex::new(endpoint),
            assoc_handle: Mutex::new(None),
            assoc: Mutex::new(None),
            is_ready: Mutex::new(false),
            outgoing_dtls_queue: Mutex::new(VecDeque::new()),
            dcep_streams: Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub fn set_association(&self, handle: AssociationHandle, assoc: Association) {
        *secure_lock(&self.assoc_handle) = Some(handle);
        *secure_lock(&self.assoc) = Some(assoc);
        *secure_lock(&self.is_ready) = true;
    }

    pub fn is_ready(&self) -> bool {
        *secure_lock(&self.is_ready)
    }

    /// Enviar datos SCTP
    pub fn send(&self, data: Vec<u8>) -> Result<(), String> {
        let mut assoc_guard = secure_lock(&self.assoc);
        let mut dcep_guard = secure_lock(&self.dcep_streams);
        let is_dcep_ready = *dcep_guard.get(&0).unwrap_or(&false);

        if let Some(ref mut assoc) = *assoc_guard {
            let mut stream_res = assoc.stream(0);
            if stream_res.is_err() {
                if assoc
                    .open_stream(0, sctp_proto::PayloadProtocolIdentifier::Binary)
                    .is_ok()
                {
                    self.logger
                        .info("[SCTP SENDER] Stream 0 abierto exitosamente".to_string());
                } else {
                    self.logger.error(
                        "[SCTP SENDER] Error al intentar abrir stream 0 por primera vez"
                            .to_string(),
                    );
                }
                stream_res = assoc.stream(0);
            }

            match stream_res {
                Ok(mut stream) => {
                    // Si el DCEP Handshake no ha sucedido en el stream 0 para envíos, lo mandamos
                    if !is_dcep_ready {
                        self.logger
                            .info("[DCEP] Enviando DATA_CHANNEL_OPEN por Stream 0".to_string());

                        let dcep_open = DcepMessage::DataChannelOpen {
                            channel_type: 0x00, // Reliable
                            priority: 0,
                            reliability_param: 0,
                            label: String::new(),
                            protocol: String::new(),
                        }
                        .to_bytes();

                        if let Err(e) = stream
                            .write_sctp(&dcep_open, sctp_proto::PayloadProtocolIdentifier::Dcep)
                        {
                            self.logger
                                .error(format!("[DCEP] Error enviando OPEN: {:?}", e));
                        }

                        dcep_guard.insert(0, true);
                    }

                    let ppi = sctp_proto::PayloadProtocolIdentifier::Binary;
                    if let Err(e) = stream.write_sctp(&Bytes::from(data), ppi) {
                        return Err(format!("Error escribiendo en SCTP stream: {:?}", e));
                    }
                    Ok(())
                }
                Err(e) => Err(format!("Error obteniendo SCTP stream 0: {:?}", e)),
            }
        } else {
            Err("Asociación SCTP no está lista".to_string())
        }
    }

    pub fn handle_incoming(&self, now: Instant, remote: SocketAddr, data: Vec<u8>) {
        self.log_sctp_chunks(&data, true);

        let mut endpoint = secure_lock(&self.endpoint);
        if let Some((handle, event)) = endpoint.handle(now, remote, None, None, Bytes::from(data)) {
            match event {
                sctp_proto::DatagramEvent::NewAssociation(assoc) => {
                    self.logger.info(format!(
                        "[SCTP] Nueva asociación SCTP establecida desde {}",
                        remote
                    ));
                    self.set_association(handle, assoc);
                }
                sctp_proto::DatagramEvent::AssociationEvent(assoc_evt) => {
                    let mut assoc_guard = secure_lock(&self.assoc);
                    if let Some(ref mut assoc) = *assoc_guard {
                        assoc.handle_event(assoc_evt);
                    }
                }
            }
        }
    }

    pub fn has_pending_data(&self) -> bool {
        !secure_lock(&self.outgoing_dtls_queue).is_empty()
    }

    pub fn poll_outgoing(&self) -> Option<Vec<u8>> {
        secure_lock(&self.outgoing_dtls_queue).pop_front()
    }

    pub fn push_front(&self, data: Vec<u8>) {
        secure_lock(&self.outgoing_dtls_queue).push_front(data);
    }

    fn log_sctp_chunks(&self, data: &[u8], is_recv: bool) {
        if data.len() < 12 {
            return;
        }

        let direction = if is_recv { "Recepción" } else { "Envío" };
        let mut offset = 12;
        let mut chunks_found = Vec::new();

        while offset + 4 <= data.len() {
            let chunk_type = data[offset];
            let chunk_len = u16::from_be_bytes([data[offset + 2], data[offset + 3]]) as usize;

            let chunk_name = match chunk_type {
                0 => "DATA",
                1 => "INIT",
                2 => "INIT_ACK",
                3 => "SACK",
                4 => "HEARTBEAT",
                5 => "HEARTBEAT_ACK",
                6 => "ABORT",
                7 => "SHUTDOWN",
                8 => "SHUTDOWN_ACK",
                10 => "COOKIE_ECHO",
                11 => "COOKIE_ACK",
                14 => "SHUTDOWN_COMPLETE",
                _ => "UNK",
            };

            if chunk_name != "UNK" && chunk_name != "DATA" && chunk_name != "SACK" {
                chunks_found.push(chunk_name.to_string());
            }

            let padding = if chunk_len.is_multiple_of(4) {
                0
            } else {
                4 - (chunk_len % 4)
            };
            offset += chunk_len + padding;
        }

        if !chunks_found.is_empty() {
            self.logger.info(format!(
                "[SCTP Tracker] {} de control: {}",
                direction,
                chunks_found.join(", ")
            ));
        }
    }

    pub fn poll_transmit(&self, now: Instant) {
        let mut assoc_guard = secure_lock(&self.assoc);
        if let Some(ref mut assoc) = *assoc_guard {
            while let Some(transmit) = assoc.poll_transmit(now) {
                if let Payload::RawEncode(vec_bytes) = transmit.payload {
                    for b in vec_bytes {
                        self.log_sctp_chunks(&b, false);
                        secure_lock(&self.outgoing_dtls_queue).push_back(b.to_vec());
                    }
                }
            }
        }

        let mut endpoint = secure_lock(&self.endpoint);
        while let Some(transmit) = endpoint.poll_transmit() {
            if let Payload::RawEncode(vec_bytes) = transmit.payload {
                for b in vec_bytes {
                    self.log_sctp_chunks(&b, false);
                    secure_lock(&self.outgoing_dtls_queue).push_back(b.to_vec());
                }
            }
        }
    }

    pub fn poll_events(&self) -> Option<SctpEvent> {
        let mut assoc_guard = secure_lock(&self.assoc);
        if let Some(ref mut assoc) = *assoc_guard {
            assoc.poll()
        } else {
            None
        }
    }

    pub fn handle_timeout(&self, now: Instant) {
        let mut assoc_guard = secure_lock(&self.assoc);
        if let Some(ref mut assoc) = *assoc_guard {
            if let Some(wakeup) = assoc.poll_timeout() {
                if now >= wakeup {
                    assoc.handle_timeout(now);
                }
            }
        }
    }

    pub fn handle_endpoint_event(&self) {
        let mut assoc_guard = secure_lock(&self.assoc);
        let handle_guard = secure_lock(&self.assoc_handle);

        if let (Some(ref mut assoc), Some(handle)) = (&mut *assoc_guard, *handle_guard) {
            while let Some(event) = assoc.poll_endpoint_event() {
                let mut endpoint = secure_lock(&self.endpoint);
                if let Some(assoc_event) = endpoint.handle_event(handle, event) {
                    assoc.handle_event(assoc_event);
                }
            }
        }
    }
}
