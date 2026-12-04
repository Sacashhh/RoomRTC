// client/sctp_channel.rs
use crate::client::peer::SharedPeerState;
use crate::logger::Logger;
use crate::sync_utils::secure_lock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{mpsc::Sender, Arc, Mutex},
    time::Instant,
};

// ============================================================================
// EVENTOS PÚBLICOS (hacia UI)
// ============================================================================

#[derive(Debug, Clone)]
pub enum SctpEvent {
    ChannelReady,
    FileOfferReceived {
        file_id: String,
        filename: String,
        file_size: u64,
        mime_type: String,
    },
    FileTransferProgress {
        file_id: String,
        bytes_received: u64,
        total_bytes: u64,
    },
    FileTransferComplete {
        file_id: String,
        local_path: String,
    },
    FileTransferFailed {
        file_id: String,
        error: String,
    },
    TextMessageReceived {
        text: String,
    },
}

// ============================================================================
// MENSAJES INTERNOS DEL PROTOCOLO
// ============================================================================

#[derive(Debug, Clone)]
pub enum SctpMessage {
    FileOffer {
        file_id: String,
        filename: String,
        file_size: u64,
        mime_type: String,
    },
    FileAccept {
        file_id: String,
    },
    FileReject {
        file_id: String,
    },
    FileData {
        file_id: String,
        data: Vec<u8>,
    },
    FileComplete {
        file_id: String,
    },
    TextMessage {
        text: String,
    },
}

impl SctpMessage {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match self {
            SctpMessage::FileOffer {
                file_id,
                filename,
                file_size,
                mime_type,
            } => {
                bytes.push(0); // enum tag
                Self::write_string(&mut bytes, file_id);
                Self::write_string(&mut bytes, filename);
                bytes.extend_from_slice(&file_size.to_be_bytes());
                Self::write_string(&mut bytes, mime_type);
            }
            SctpMessage::FileAccept { file_id } => {
                bytes.push(1);
                Self::write_string(&mut bytes, file_id);
            }
            SctpMessage::FileReject { file_id } => {
                bytes.push(2);
                Self::write_string(&mut bytes, file_id);
            }
            SctpMessage::FileData { file_id, data } => {
                bytes.push(3);
                Self::write_string(&mut bytes, file_id);
                Self::write_bytes(&mut bytes, data);
            }
            SctpMessage::FileComplete { file_id } => {
                bytes.push(4);
                Self::write_string(&mut bytes, file_id);
            }
            SctpMessage::TextMessage { text } => {
                bytes.push(5);
                Self::write_string(&mut bytes, text);
            }
        }
        bytes
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        if data.is_empty() {
            return Err("Empty data".to_string());
        }
        let tag = data[0];
        let mut offset = 1;
        match tag {
            0 => {
                let file_id = Self::read_string(data, &mut offset)?;
                let filename = Self::read_string(data, &mut offset)?;
                let file_size = Self::read_u64(data, &mut offset)?;
                let mime_type = Self::read_string(data, &mut offset)?;
                Ok(SctpMessage::FileOffer {
                    file_id,
                    filename,
                    file_size,
                    mime_type,
                })
            }
            1 => {
                let file_id = Self::read_string(data, &mut offset)?;
                Ok(SctpMessage::FileAccept { file_id })
            }
            2 => {
                let file_id = Self::read_string(data, &mut offset)?;
                Ok(SctpMessage::FileReject { file_id })
            }
            3 => {
                let file_id = Self::read_string(data, &mut offset)?;
                let file_data = Self::read_bytes(data, &mut offset)?;
                Ok(SctpMessage::FileData {
                    file_id,
                    data: file_data,
                })
            }
            4 => {
                let file_id = Self::read_string(data, &mut offset)?;
                Ok(SctpMessage::FileComplete { file_id })
            }
            5 => {
                let text = Self::read_string(data, &mut offset)?;
                Ok(SctpMessage::TextMessage { text })
            }
            _ => Err(format!("Unknown SctpMessage tag: {}", tag)),
        }
    }

    fn write_string(buf: &mut Vec<u8>, s: &str) {
        Self::write_bytes(buf, s.as_bytes());
    }

    fn read_string(data: &[u8], offset: &mut usize) -> Result<String, String> {
        let bytes = Self::read_bytes(data, offset)?;
        String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8: {}", e))
    }

    fn write_bytes(buf: &mut Vec<u8>, b: &[u8]) {
        let len = b.len() as u32;
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(b);
    }

    fn read_bytes(data: &[u8], offset: &mut usize) -> Result<Vec<u8>, String> {
        if *offset + 4 > data.len() {
            return Err("Not enough data to read length".to_string());
        }
        let mut len_bytes = [0u8; 4];
        len_bytes.copy_from_slice(&data[*offset..*offset + 4]);
        let len = u32::from_be_bytes(len_bytes) as usize;
        *offset += 4;

        if *offset + len > data.len() {
            return Err("Not enough data to read contents".to_string());
        }
        let res = data[*offset..*offset + len].to_vec();
        *offset += len;
        Ok(res)
    }

    fn read_u64(data: &[u8], offset: &mut usize) -> Result<u64, String> {
        if *offset + 8 > data.len() {
            return Err("Not enough data to read u64".to_string());
        }
        let mut val_bytes = [0u8; 8];
        val_bytes.copy_from_slice(&data[*offset..*offset + 8]);
        *offset += 8;
        Ok(u64::from_be_bytes(val_bytes))
    }
}

// ============================================================================
// ESTRUCTURAS INTERNAS
// ============================================================================

#[derive(Debug)]
pub struct PendingSend {
    file_path: PathBuf,
    file_size: u64,
    filename: String,
}

#[derive(Debug)]
pub struct ActiveReceive {
    pub filename: String,
    pub file_size: u64,
    pub _mime_type: String,
    pub data_received: Vec<u8>,
    pub _started_at: Instant,
}

use std::net::SocketAddr;

// ============================================================================
// MANAGER PRINCIPAL Y COMANDOS
// ============================================================================

pub enum SctpCommand {
    SendMessage(SctpMessage),
    AddPeer {
        remote_addr: SocketAddr,
        is_client: bool,
    },
}

pub struct SctpChannelManager {
    pub event_tx: Sender<SctpEvent>,
    pub peer_state: SharedPeerState,
    logger: Logger,
    pub pending_sends: Arc<Mutex<HashMap<String, PendingSend>>>,
    pub active_receives: Arc<Mutex<HashMap<String, ActiveReceive>>>,
    is_ready: Arc<AtomicBool>,
    pub command_tx: Sender<SctpCommand>,
}

impl std::fmt::Debug for SctpChannelManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SctpChannelManager")
            .field("event_tx", &self.event_tx)
            .field("peer_state", &"<SharedPeerState>")
            .field("logger", &self.logger)
            .field("data_channel", &"<RtcDataChannel>")
            .field("pending_sends", &self.pending_sends)
            .field("is_ready", &self.is_ready)
            .field("command_tx", &"<Sender>")
            .finish()
    }
}

impl SctpChannelManager {
    pub fn new(
        event_tx: Sender<SctpEvent>,
        peer_state: SharedPeerState,
        logger: Logger,
        command_tx: Sender<SctpCommand>,
    ) -> Self {
        logger.info("[SCTP] Creando SctpChannelManager...".to_string());

        let instance = Self {
            event_tx,
            peer_state,
            logger: logger.clone(),
            pending_sends: Arc::new(Mutex::new(HashMap::new())),
            active_receives: Arc::new(Mutex::new(HashMap::new())),
            is_ready: Arc::new(AtomicBool::new(false)),
            command_tx,
        };

        logger.info(format!(
            "[SCTP] Manager creado en dirección: {:p}",
            &instance as *const _
        ));

        instance
    }

    // ========================================================================
    // MANEJO DE MENSAJES ENTRANTES
    // ========================================================================

    pub fn handle_incoming_message(
        msg: SctpMessage,
        event_tx: Sender<SctpEvent>,
        logger: Logger,
        active_receives: Arc<Mutex<HashMap<String, ActiveReceive>>>,
        pending_sends: Arc<Mutex<HashMap<String, PendingSend>>>, //para manejar FileAccept
        manager: Arc<SctpChannelManager>,                        //Para spawnar thread
    ) {
        match msg {
            SctpMessage::FileOffer {
                file_id,
                filename,
                file_size,
                mime_type,
            } => {
                logger.info(format!(
                    "[SCTP] Oferta: {} ({:.2} MB, {})",
                    filename,
                    file_size as f64 / 1_048_576.0,
                    mime_type
                ));

                secure_lock(&active_receives).insert(
                    file_id.clone(),
                    ActiveReceive {
                        filename: filename.clone(),
                        file_size,
                        _mime_type: mime_type.clone(),
                        data_received: Vec::with_capacity(file_size as usize),
                        _started_at: Instant::now(),
                    },
                );

                let _ = event_tx.send(SctpEvent::FileOfferReceived {
                    file_id,
                    filename,
                    file_size,
                    mime_type,
                });
            }

            //Manejar FileAccept correctamente
            SctpMessage::FileAccept { file_id } => {
                logger.info(format!("[SCTP] ✓ FileAccept recibido: {}", file_id));

                // Verificar si somos el emisor
                let pending = {
                    let mut sends = secure_lock(&pending_sends);
                    sends.remove(&file_id)
                };

                if let Some(pending) = pending {
                    logger.info(format!(
                        "[SCTP] Iniciando envío de {} ({:.2} MB)",
                        pending.filename,
                        pending.file_size as f64 / 1_048_576.0
                    ));

                    //  Spawnar thread de envío
                    let manager_clone = manager.clone();
                    let logger_clone = logger.clone();

                    std::thread::spawn(move || {
                        if let Err(e) = SctpChannelManager::send_file_data_thread(
                            file_id.clone(),
                            pending,
                            manager_clone,
                            logger_clone.clone(),
                        ) {
                            logger_clone
                                .error(format!("[SCTP Thread] Error enviando archivo: {}", e));
                        }
                    });
                } else {
                    logger.error(format!(
                        "[SCTP] ⚠️ FileAccept para ID desconocido: {}",
                        file_id
                    ));
                }
            }

            SctpMessage::FileData { file_id, data } => {
                let mut receives = secure_lock(&active_receives);

                if let Some(transfer) = receives.get_mut(&file_id) {
                    transfer.data_received.extend_from_slice(&data);

                    let progress = transfer.data_received.len() as u64;
                    let total = transfer.file_size;

                    logger.info(format!(
                        "[SCTP] 📊 {}: {:.1}% ({} / {} bytes)",
                        file_id,
                        (progress as f64 / total as f64) * 100.0,
                        progress,
                        total
                    ));

                    let _ = event_tx.send(SctpEvent::FileTransferProgress {
                        file_id: file_id.clone(),
                        bytes_received: progress,
                        total_bytes: total,
                    });
                } else {
                    logger.error(format!(
                        "[SCTP] ⚠️ FileData para transferencia desconocida: {}",
                        file_id
                    ));
                }
            }

            SctpMessage::FileComplete { file_id } => {
                logger.info(format!("[SCTP] 🏁 Completo: {}", file_id));

                let mut receives = secure_lock(&active_receives);

                if let Some(transfer) = receives.remove(&file_id) {
                    if transfer.data_received.len() as u64 != transfer.file_size {
                        logger.error(format!(
                            "[SCTP] Tamaño incorrecto: {} bytes (esperado: {})",
                            transfer.data_received.len(),
                            transfer.file_size
                        ));

                        let _ = event_tx.send(SctpEvent::FileTransferFailed {
                            file_id,
                            error: "Tamaño de archivo incorrecto".to_string(),
                        });
                        return;
                    }

                    match SctpChannelManager::save_file(
                        &transfer.filename,
                        &transfer.data_received,
                        &logger,
                    ) {
                        Ok(path) => {
                            logger.info(format!("[SCTP] ✓ Guardado: {:?}", path));

                            let _ = event_tx.send(SctpEvent::FileTransferComplete {
                                file_id,
                                local_path: path.to_string_lossy().to_string(),
                            });
                        }
                        Err(e) => {
                            logger.error(format!("[SCTP] Error guardando: {}", e));

                            let _ =
                                event_tx.send(SctpEvent::FileTransferFailed { file_id, error: e });
                        }
                    }
                }
            }

            SctpMessage::FileReject { file_id } => {
                logger.info(format!("[SCTP] ✗ Rechazado: {}", file_id));

                // Limpiar ambos lados
                secure_lock(&pending_sends).remove(&file_id);
                secure_lock(&active_receives).remove(&file_id);
            }

            SctpMessage::TextMessage { text } => {
                logger.info(format!("[SCTP] Mensaje: {}", text));
                let _ = event_tx.send(SctpEvent::TextMessageReceived { text });
            }
        }
    }

    // ========================================================================
    // GUARDAR ARCHIVO EN DISCO
    // ========================================================================

    fn save_file(filename: &str, data: &[u8], logger: &Logger) -> Result<PathBuf, String> {
        let downloads_dir = match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            Ok(home_path) => {
                let h = PathBuf::from(home_path);
                let descargas = h.join("Descargas");
                if descargas.exists() {
                    descargas
                } else {
                    h.join("Downloads")
                }
            }
            Err(_) => PathBuf::from("./downloads"),
        };

        logger.info(format!("[SCTP] Directorio: {:?}", downloads_dir));

        std::fs::create_dir_all(&downloads_dir)
            .map_err(|e| format!("Error creando directorio: {}", e))?;

        let mut path = downloads_dir.join(filename);
        let mut counter = 1;
        let filename_path = PathBuf::from(filename);

        while path.exists() {
            let mut stem = "file";
            if let Some(s) = filename_path.file_stem() {
                if let Some(s_str) = s.to_str() {
                    stem = s_str;
                }
            }

            let mut ext = "";
            if let Some(e) = filename_path.extension() {
                if let Some(e_str) = e.to_str() {
                    ext = e_str;
                }
            }

            let new_name = if ext.is_empty() {
                format!("{} ({})", stem, counter)
            } else {
                format!("{} ({}).{}", stem, counter, ext)
            };

            path = downloads_dir.join(&new_name);
            counter += 1;

            if counter > 1000 {
                return Err("Demasiados archivos duplicados".to_string());
            }
        }

        std::fs::write(&path, data).map_err(|e| format!("Error escribiendo archivo: {}", e))?;

        Ok(path)
    }

    // ========================================================================
    // API PÚBLICA: ENVIAR ARCHIVO
    // ========================================================================

    pub fn send_file(&self, file_path: PathBuf) -> Result<String, String> {
        //  Log para debugging
        self.logger.info(format!(
            "[SCTP] send_file() llamado en manager {:p}",
            self as *const _
        ));

        // Generar un ID "único" basado en tiempo y un poco de entropía local en vez de UUID
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or(Duration::from_secs(0))
            .as_nanos();
        let file_id = format!("{:x}", timestamp);

        self.logger
            .info(format!("[SCTP] Preparando: {:?}", file_path));

        let filename = file_path
            .file_name()
            .ok_or("Nombre de archivo inválido")?
            .to_string_lossy()
            .to_string();

        let metadata =
            std::fs::metadata(&file_path).map_err(|e| format!("Error leyendo metadata: {}", e))?;

        let file_size = metadata.len();

        if file_size > 500_000_000 {
            return Err(format!(
                "Archivo demasiado grande: {:.2} MB (máximo 100 MB)",
                file_size as f64 / 1_048_576.0
            ));
        }

        let mime_type = mime_guess::from_path(&file_path)
            .first_or_octet_stream()
            .to_string();

        self.logger.info(format!(
            "[SCTP] Archivo: {} ({:.2} MB, {})",
            filename,
            file_size as f64 / 1_048_576.0,
            mime_type
        ));

        secure_lock(&self.pending_sends).insert(
            file_id.clone(),
            PendingSend {
                file_path,
                file_size,
                filename: filename.clone(),
            },
        );

        let offer = SctpMessage::FileOffer {
            file_id: file_id.clone(),
            filename,
            file_size,
            mime_type,
        };

        self.send_message(offer)?;

        self.logger
            .info(format!("[SCTP] ✓ Oferta enviada: {}", file_id));

        Ok(file_id)
    }

    // ========================================================================
    // API PÚBLICA: ACEPTAR ARCHIVO
    // ========================================================================

    pub fn accept_file(&self, file_id: String) {
        self.logger
            .info(format!("[SCTP] 👍 Aceptando: {}", file_id));

        let accept = SctpMessage::FileAccept {
            file_id: file_id.clone(),
        };

        if let Err(e) = self.send_message(accept) {
            self.logger
                .error(format!("[SCTP] Error enviando accept: {}", e));
            return;
        }

        //  FIX CRÍTICO: Verificar DÓNDE está el archivo
        // - Si estamos RECIBIENDO (active_receives): solo marcar como aceptado
        // - Si estamos ENVIANDO (pending_sends): iniciar thread de envío

        let is_sender = {
            let sends = secure_lock(&self.pending_sends);
            sends.contains_key(&file_id)
        };

        let is_receiver = {
            let receives = secure_lock(&self.active_receives);
            receives.contains_key(&file_id)
        };

        self.logger.info(format!(
            "[SCTP] Estado de archivo {}: sender={}, receiver={}",
            file_id, is_sender, is_receiver
        ));

        // ========================================================================
        // CASO 1: Somos el EMISOR - Iniciar envío de datos
        // ========================================================================
        if is_sender {
            self.logger.info(format!(
                "[SCTP] Iniciando envío como SENDER para: {}",
                file_id
            ));

            let pending_sends = self.pending_sends.clone();
            let manager = Arc::new(self.clone());
            let logger = self.logger.clone();

            std::thread::spawn(move || {
                let pending = {
                    let mut sends = secure_lock(&pending_sends);
                    sends.remove(&file_id)
                };

                if let Some(pending) = pending {
                    logger.info(format!(
                        "[SCTP Thread] ✓ Archivo encontrado: {} ({} bytes)",
                        pending.filename, pending.file_size
                    ));

                    if let Err(e) = Self::send_file_data_thread(
                        file_id.clone(),
                        pending,
                        manager,
                        logger.clone(),
                    ) {
                        logger.error(format!("[SCTP] Error enviando: {}", e));
                    }
                } else {
                    logger.error(format!(
                        "[SCTP] No se encontró archivo pendiente: {}",
                        file_id
                    ));
                }
            });

            return;
        }

        // ========================================================================
        // CASO 2: Somos el RECEPTOR - Solo confirmar (datos llegarán por RX)
        // ========================================================================
        if is_receiver {
            self.logger.info(format!(
                "[SCTP] Esperando datos como RECEIVER para: {}",
                file_id
            ));
            return;
        }

        // ========================================================================
        // CASO 3: ERROR - Archivo no encontrado en ningún lado
        // ========================================================================
        self.logger.error(format!(
            "[SCTP] CRÍTICO: accept_file() llamado para ID desconocido: {}",
            file_id
        ));
    }

    // ========================================================================
    // THREAD DE ENVÍO DE DATOS
    // ========================================================================

    fn send_file_data_thread(
        file_id: String,
        pending: PendingSend,
        manager: Arc<SctpChannelManager>,
        logger: Logger,
    ) -> Result<(), String> {
        logger.info(format!(
            "[SCTP] → Iniciando envío: {} ({:.2} MB)",
            pending.filename,
            pending.file_size as f64 / 1_048_576.0
        ));

        let file_data = std::fs::read(&pending.file_path)
            .map_err(|e| format!("Error leyendo archivo: {}", e))?;

        const CHUNK_SIZE: usize = 1024;
        let chunks: Vec<&[u8]> = file_data.chunks(CHUNK_SIZE).collect();
        let total_chunks = chunks.len();

        let start = Instant::now();
        let mut bytes_sent = 0u64;

        for (i, chunk) in chunks.iter().enumerate() {
            let msg = SctpMessage::FileData {
                file_id: file_id.clone(),
                data: chunk.to_vec(),
            };

            //  Backpressure con timeout más largo
            let mut attempts = 0;
            let max_attempts = 200; // Aumentar de 100 a 200

            loop {
                match manager.send_message(msg.clone()) {
                    Ok(_) => {
                        bytes_sent += chunk.len() as u64;
                        break;
                    }

                    Err(e) if e.contains("llena") => {
                        attempts += 1;

                        if attempts >= max_attempts {
                            logger.error(format!(
                                "[SCTP] Timeout en chunk {}/{} después de {} intentos",
                                i + 1,
                                total_chunks,
                                max_attempts
                            ));
                            return Err(format!(
                                "Cola saturada en chunk {}/{}",
                                i + 1,
                                total_chunks
                            ));
                        }

                        //  Espera más larga para dejar que DTLS vacíe su cola
                        let wait_ms = if attempts < 10 {
                            20 // 20ms primeros 10 intentos
                        } else if attempts < 50 {
                            50 // 50ms siguientes 40 intentos
                        } else {
                            100 // 100ms después de 50 intentos
                        };

                        if attempts % 20 == 0 {
                            logger.info(format!(
                                "[SCTP] Cola llena, esperando {}ms (intento {}, chunk {}/{})",
                                wait_ms,
                                attempts,
                                i + 1,
                                total_chunks
                            ));
                        }

                        std::thread::sleep(Duration::from_millis(wait_ms));
                    }

                    Err(e) => {
                        logger.error(format!(
                            "[SCTP] Error enviando chunk {}/{}: {}",
                            i + 1,
                            total_chunks,
                            e
                        ));
                        return Err(e);
                    }
                }
            }

            //  Logging de progreso
            if (i + 1) % (total_chunks / 10).max(1) == 0 {
                let progress = ((i + 1) as f64 / total_chunks as f64) * 100.0;
                let elapsed = start.elapsed().as_secs_f64();
                let speed_kbps = if elapsed > 0.0 {
                    (bytes_sent as f64 / 1024.0) / elapsed
                } else {
                    0.0
                };

                logger.info(format!(
                    "[SCTP] → {:.1}% ({}/{} chunks, {:.1} KB/s)",
                    progress,
                    i + 1,
                    total_chunks,
                    speed_kbps
                ));
            }

            //  CRÍTICO: Yield cada 10 chunks (antes era cada 50)
            if (i + 1) % 10 == 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        // Resto del código igual (enviar FileComplete)...

        let complete = SctpMessage::FileComplete {
            file_id: file_id.clone(),
        };

        let mut attempts = 0;
        loop {
            match manager.send_message(complete.clone()) {
                Ok(_) => break,
                Err(e) if e.contains("llena") => {
                    attempts += 1;
                    if attempts > 100 {
                        return Err("Timeout enviando FileComplete".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e),
            }
        }

        let duration = start.elapsed();
        let speed_kbps = (bytes_sent as f64 / 1024.0) / duration.as_secs_f64();

        logger.info(format!(
            "[SCTP] ✓ Transferencia completa en {:.2}s ({:.1} KB/s, {} chunks)",
            duration.as_secs_f64(),
            speed_kbps,
            total_chunks
        ));

        Ok(())
    }

    // ========================================================================
    // API PÚBLICA: RECHAZAR ARCHIVO
    // ========================================================================

    pub fn reject_file(&self, file_id: String) {
        self.logger.info(format!("[SCTP] Rechazando: {}", file_id));

        let reject = SctpMessage::FileReject {
            file_id: file_id.clone(),
        };

        let _ = self.send_message(reject);

        secure_lock(&self.pending_sends).remove(&file_id);
        secure_lock(&self.active_receives).remove(&file_id);
    }

    pub fn on_channel_ready(&self) -> Result<(), String> {
        //  Log dirección para confirmar que es la misma instancia
        self.logger.info(format!(
            "[SCTP] on_channel_ready() llamado en manager {:p}",
            self as *const _
        ));

        self.is_ready.store(true, Ordering::SeqCst);

        self.logger
            .info("[SCTP] ✓ is_ready = true establecido".to_string());

        self.event_tx.send(SctpEvent::ChannelReady).map_err(|e| {
            self.logger
                .error(format!("[SCTP] Error enviando ChannelReady: {}", e));
            format!("Error enviando evento: {}", e)
        })?;

        self.logger
            .info("[SCTP] ✓✓✓ Evento ChannelReady enviado a UI".to_string());

        Ok(())
    }

    // ========================================================================
    // ENVIAR MENSAJE GENÉRICO
    // ========================================================================

    fn send_message(&self, msg: SctpMessage) -> Result<(), String> {
        let is_ready = self.is_ready.load(Ordering::SeqCst);
        if !is_ready {
            self.logger
                .error("[SCTP] send_message: Canal NO está listo".to_string());
            return Err("Canal SCTP no está listo".to_string());
        }

        let bytes = msg.to_bytes();
        let state = crate::sync_utils::secure_lock(&self.peer_state);
        let active_peers = state.get_active_peers();
        let mut sent = false;

        for peer in active_peers {
            if let Some(transport) = &peer.sctp_transport {
                if let Err(e) = transport.send(bytes.clone()) {
                    self.logger.error(format!(
                        "[SCTP] Error sending message to {} : {}",
                        peer.remote_addr, e
                    ));
                } else {
                    sent = true;
                }
            }
        }

        if !sent {
            self.logger
                .error("[SCTP] send_message falló: No active sender transports found.".to_string());
            return Err("Error enviando SCTP message a los peers".to_string());
        }

        Ok(())
    }
}

impl Clone for SctpChannelManager {
    fn clone(&self) -> Self {
        Self {
            event_tx: self.event_tx.clone(),
            peer_state: self.peer_state.clone(),
            logger: self.logger.clone(),
            pending_sends: self.pending_sends.clone(),
            active_receives: self.active_receives.clone(),
            is_ready: self.is_ready.clone(),
            command_tx: self.command_tx.clone(),
        }
    }
}
