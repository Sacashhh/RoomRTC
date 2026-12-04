use crate::client::call::rtc_engine::{EngineEvent, RtcEngine, RtcpSource, RtcpStats};
use crate::client::camera::{CameraController, RgbFrame};
use crate::client::peer::SharedPeerState;
use crate::client::sctp_channel::SctpEvent;
use crate::logger::Logger;
use eframe::egui;
use std::{
    sync::{mpsc::Receiver, Arc},
    time::Instant,
};

pub struct VideoScreen {
    peer_state: SharedPeerState,

    camera_controller: Arc<CameraController>,
    status: String,
    local_rx: Receiver<RgbFrame>,
    remote_rx: Receiver<RgbFrame>,

    local_texture: Option<egui::TextureHandle>,
    remote_texture: Option<egui::TextureHandle>,

    event_rx: Receiver<EngineEvent>,
    sctp_event_rx: Receiver<SctpEvent>,
    last_notification: Option<(String, Instant)>,

    engine: Arc<RtcEngine>,
    is_muted: bool,

    close_requested: bool,
    logger: Logger,
    sr_stats: Option<RtcpStats>,
    rr_stats: Option<RtcpStats>,

    pending_file_offers: Vec<PendingFileOffer>,
    active_transfers: Vec<FileTransferProgress>,

    //NUEVO: Estado del canal SCTP
    sctp_ready: bool,
}

#[derive(Clone)]
struct PendingFileOffer {
    file_id: String,
    filename: String,
    file_size: u64,
    mime_type: String,
}

#[derive(Clone)]
struct FileTransferProgress {
    file_id: String,
    filename: String,
    bytes_received: u64,
    total_bytes: u64,
}

impl VideoScreen {
    pub fn new(
        peer_state: SharedPeerState,
        camera_controller: Arc<CameraController>,
        ui_receivers: crate::client::call::rtc_engine::UiReceivers,
        event_rx: Receiver<EngineEvent>,
        sctp_event_rx: Receiver<SctpEvent>,
        engine: Arc<RtcEngine>,
        logger: Logger,
    ) -> Self {
        Self {
            peer_state,
            camera_controller,
            status: "Transmisión activa".into(),

            local_rx: ui_receivers.local_rx,
            remote_rx: ui_receivers.remote_rx,
            local_texture: None,
            remote_texture: None,

            event_rx,
            sctp_event_rx,
            last_notification: None,

            engine: engine.clone(),
            is_muted: false,

            close_requested: false,
            logger,
            sr_stats: None,
            rr_stats: None,
            pending_file_offers: Vec::new(),
            active_transfers: Vec::new(),
            sctp_ready: false, //NUEVO
        }
    }

    pub fn update(&mut self, ctx: &egui::Context) -> bool {
        self.process_engine_events(ctx);
        self.process_sctp_events(ctx);
        self.show_notifications(ctx);
        self.show_stats(ctx);
        self.show_file_offers(ctx);
        self.show_active_transfers(ctx);
        self.process_rgb_frames(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Bogosoft - Videollamada");
            ui.separator();

            self.show_controls(ui, ctx);
            self.show_videos(ui);

            ui.separator();
            ui.label(&self.status);
        });

        self.close_requested
    }

    fn process_sctp_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.sctp_event_rx.try_recv() {
            match event {
                SctpEvent::ChannelReady => {
                    self.sctp_ready = true; // ACTUALIZAR ESTADO
                    self.logger
                        .info("[UI] ✓✓✓ SCTP listo para enviar archivos".to_string());
                    self.status = "✓ Canal SCTP conectado - Listo para enviar archivos".to_string();

                    // Notificación visual prominente
                    self.last_notification = Some((
                        "✅ Sistema de archivos activado".to_string(),
                        Instant::now(),
                    ));

                    ctx.request_repaint();
                }
                SctpEvent::FileOfferReceived {
                    file_id,
                    filename,
                    file_size,
                    mime_type,
                } => {
                    self.logger.info(format!(
                        "[UI] Oferta: {} ({:.2} MB)",
                        filename,
                        file_size as f64 / 1_048_576.0
                    ));

                    self.pending_file_offers.push(PendingFileOffer {
                        file_id,
                        filename,
                        file_size,
                        mime_type,
                    });

                    ctx.request_repaint();
                }

                SctpEvent::FileTransferProgress {
                    file_id,
                    bytes_received,
                    total_bytes,
                } => {
                    if let Some(transfer) = self
                        .active_transfers
                        .iter_mut()
                        .find(|t| t.file_id == file_id)
                    {
                        transfer.bytes_received = bytes_received;
                    } else {
                        self.active_transfers.push(FileTransferProgress {
                            file_id: file_id.clone(),
                            filename: format!("Archivo {}", file_id),
                            bytes_received,
                            total_bytes,
                        });
                    }

                    ctx.request_repaint();
                }

                SctpEvent::FileTransferComplete {
                    file_id,
                    local_path,
                } => {
                    self.logger.info(format!("[UI] ✓ Completo: {}", local_path));

                    self.status = format!("Archivo recibido: {}", local_path);
                    self.active_transfers.retain(|t| t.file_id != file_id);

                    self.last_notification =
                        Some((format!("✓ Guardado en: {}", local_path), Instant::now()));

                    ctx.request_repaint();
                }

                SctpEvent::FileTransferFailed { file_id, error } => {
                    self.logger
                        .error(format!("[UI] Error {}: {}", file_id, error));

                    self.status = format!("Error: {}", error);
                    self.active_transfers.retain(|t| t.file_id != file_id);
                    self.pending_file_offers.retain(|o| o.file_id != file_id);

                    self.last_notification = Some((format!("✗ Error: {}", error), Instant::now()));

                    ctx.request_repaint();
                }

                SctpEvent::TextMessageReceived { text } => {
                    self.logger.info(format!("[UI] Mensaje: {}", text));
                    self.last_notification = Some((format!("Mensaje: {}", text), Instant::now()));
                    ctx.request_repaint();
                }
            }
        }
    }

    fn show_file_offers(&mut self, ctx: &egui::Context) {
        if !self.pending_file_offers.is_empty() {
            egui::Window::new("Archivos entrantes")
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .resizable(false)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.heading("Recibiendo archivo");
                    ui.separator();

                    let mut to_remove = Vec::new();

                    for (idx, offer) in self.pending_file_offers.iter().enumerate() {
                        ui.group(|ui| {
                            ui.label(egui::RichText::new(&offer.filename).size(16.0).strong());

                            ui.label(format!(
                                "Tamaño: {:.2} MB",
                                offer.file_size as f64 / 1_048_576.0
                            ));

                            ui.label(format!("Tipo: {}", offer.mime_type));

                            ui.horizontal(|ui| {
                                if ui.button("✓ Aceptar").clicked() {
                                    self.engine.sctp_manager.accept_file(offer.file_id.clone());

                                    self.status = format!("Recibiendo: {}", offer.filename);
                                    to_remove.push(idx);

                                    self.active_transfers.push(FileTransferProgress {
                                        file_id: offer.file_id.clone(),
                                        filename: offer.filename.clone(),
                                        bytes_received: 0,
                                        total_bytes: offer.file_size,
                                    });
                                }

                                if ui.button("✗ Rechazar").clicked() {
                                    self.engine.sctp_manager.reject_file(offer.file_id.clone());

                                    self.status = format!("Rechazado: {}", offer.filename);
                                    to_remove.push(idx);
                                }
                            });
                        });

                        ui.separator();
                    }

                    for idx in to_remove.iter().rev() {
                        self.pending_file_offers.remove(*idx);
                    }
                });
        }
    }

    fn show_active_transfers(&self, ctx: &egui::Context) {
        if !self.active_transfers.is_empty() {
            egui::Window::new("Transferencias activas")
                .anchor(egui::Align2::RIGHT_BOTTOM, [-10.0, -80.0])
                .resizable(false)
                .show(ctx, |ui| {
                    for transfer in &self.active_transfers {
                        ui.group(|ui| {
                            ui.label(&transfer.filename);

                            let progress = if transfer.total_bytes > 0 {
                                transfer.bytes_received as f32 / transfer.total_bytes as f32
                            } else {
                                0.0
                            };

                            ui.add(
                                egui::ProgressBar::new(progress)
                                    .text(format!("{:.1}%", progress * 100.0)),
                            );

                            ui.label(format!(
                                "{:.2} MB / {:.2} MB",
                                transfer.bytes_received as f64 / 1_048_576.0,
                                transfer.total_bytes as f64 / 1_048_576.0
                            ));
                        });
                    }
                });
        }
    }

    fn process_engine_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                EngineEvent::Bye(ssrc) => {
                    self.logger
                        .info(format!("[VideoScreen] Recibido BYE de {}", ssrc));
                    self.status = format!("Peer {} finalizó la llamada", ssrc);
                    self.close_requested = true;
                    self.camera_controller.stop_camera();
                    ctx.request_repaint();
                }
                EngineEvent::RtcpStats(stats) => match stats.source {
                    RtcpSource::Sr => self.sr_stats = Some(stats),
                    RtcpSource::Rr => self.rr_stats = Some(stats),
                },
            }
        }
    }

    fn show_notifications(&mut self, ctx: &egui::Context) {
        if let Some((msg, time)) = &self.last_notification {
            if time.elapsed().as_secs() < 5 {
                egui::Window::new("Notificación")
                    .anchor(egui::Align2::RIGHT_TOP, [-10.0, 10.0])
                    .title_bar(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label(
                            egui::RichText::new(msg)
                                .color(egui::Color32::LIGHT_GREEN)
                                .size(16.0)
                                .strong(),
                        );
                    });
            } else {
                self.last_notification = None;
            }
        }

        if let Ok(state) = self.peer_state.lock() {
            if let Some((msg, ts)) = &state.last_event {
                if ts.elapsed().as_secs() < 4 {
                    egui::Window::new("Evento del sistema")
                        .anchor(egui::Align2::RIGHT_TOP, [-10.0, 70.0])
                        .title_bar(false)
                        .resizable(false)
                        .show(ctx, |ui| ui.label(msg));
                }
            }
        }
    }

    fn show_controls(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        ui.horizontal(|ui| {
            // -------- CAMARA ON / OFF --------
            if ui.button("Camara ON").clicked() {
                self.camera_controller.start_camera();
                self.status = "Camara: ON".to_string();
            }

            if ui.button("Camara OFF").clicked() {
                self.camera_controller.stop_camera();
                self.status = "Camara: OFF".to_string();
            }

            // -------- MUTE / UNMUTE --------
            let mute_label = if self.is_muted { "Unmute" } else { "Mute" };

            if ui.button(mute_label).clicked() {
                self.is_muted = !self.is_muted;
                self.engine.set_audio_mute(self.is_muted);

                if self.is_muted {
                    self.status = "Micrófono muteado".to_string();
                } else {
                    self.status = "Micrófono activo".to_string();
                }
            }

            // BOTÓN MEJORADO con feedback de estado
            ui.add_enabled_ui(self.sctp_ready, |ui| {
                let btn = ui.button(if self.sctp_ready {
                    "📎 Enviar archivo"
                } else {
                    "⏳ Esperando conexión..."
                });

                if btn.clicked() {
                    let sctp_mgr = self.engine.sctp_manager.clone();
                    let logger = self.logger.clone();

                    std::thread::spawn(move || {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("Seleccionar archivo")
                            .pick_file()
                        {
                            logger.info(format!("[UI] Seleccionado: {:?}", path));

                            match sctp_mgr.send_file(path) {
                                Ok(file_id) => {
                                    logger.info(format!("[UI] ✓ Oferta enviada: {}", file_id));
                                }
                                Err(e) => {
                                    logger.error(format!("[UI] Error: {}", e));
                                }
                            }
                        }
                    });

                    self.status = "Seleccionando archivo...".to_string();
                }

                // Tooltip explicativo
                if !self.sctp_ready {
                    btn.on_hover_text("Esperando que se complete el handshake DTLS...");
                }
            });

            if ui.button("Finalizar llamada").clicked() {
                self.close_requested = true;
            }
        });
    }

    fn process_rgb_frames(&mut self, ctx: &egui::Context) {
        // LOCAL - Procesar TODOS los frames pendientes (vaciar canal)
        let mut last_local = None;
        while let Ok(frame) = self.local_rx.try_recv() {
            last_local = Some(frame);
        }

        // Solo actualizar textura con el último frame
        if let Some(frame) = last_local {
            let img = egui::ColorImage::from_rgb(
                [frame.width as usize, frame.height as usize],
                &frame.buffer,
            );
            match &mut self.local_texture {
                Some(tex) => tex.set(img, egui::TextureOptions::LINEAR),
                None => {
                    let tex = ctx.load_texture("local_cam", img, egui::TextureOptions::LINEAR);
                    self.local_texture = Some(tex);
                }
            }
        }

        // REMOTO - Mismo tratamiento
        let mut last_remote = None;
        while let Ok(frame) = self.remote_rx.try_recv() {
            last_remote = Some(frame);
        }

        if let Some(frame) = last_remote {
            let img = egui::ColorImage::from_rgb(
                [frame.width as usize, frame.height as usize],
                &frame.buffer,
            );
            match &mut self.remote_texture {
                Some(tex) => tex.set(img, egui::TextureOptions::LINEAR),
                None => {
                    let tex = ctx.load_texture("remote_cam", img, egui::TextureOptions::LINEAR);
                    self.remote_texture = Some(tex);
                }
            }
        }
    }

    fn show_videos(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if let Some(tex) = &self.local_texture {
                ui.group(|ui| {
                    ui.label("Cámara local:");
                    ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(320.0, 240.0)));
                });
            }

            if let Some(tex) = &self.remote_texture {
                ui.group(|ui| {
                    ui.label("Remoto:");
                    ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(320.0, 240.0)));
                });
            }
        });
    }

    fn show_stats(&self, ctx: &egui::Context) {
        if self.sr_stats.is_some() || self.rr_stats.is_some() {
            egui::Window::new("Estadísticas de Red (RTCP)")
                .anchor(egui::Align2::LEFT_BOTTOM, [10.0, -10.0])
                .title_bar(true)
                .resizable(false)
                .show(ctx, |ui| {
                    if let Some(stats) = &self.sr_stats {
                        ui.strong("SR (Recepción):");
                        ui.label(format!("Jitter: {:.2} ms", stats.jitter_ms));
                        ui.label(format!("Pérdida (frac): {}", stats.fraction_lost));
                        ui.label(format!("Pérdida (acum): {}", stats.cumulative_lost));
                        ui.label(format!("Secuencia más alta: {}", stats.highest_seq));
                        ui.separator();
                    }

                    if let Some(stats) = &self.rr_stats {
                        ui.strong("RR (Transmisión):");
                        ui.label(format!("Jitter: {:.2} ms", stats.jitter_ms));
                        ui.label(format!("Pérdida (frac): {}", stats.fraction_lost));
                        ui.label(format!("Pérdida (acum): {}", stats.cumulative_lost));
                        ui.label(format!("Secuencia más alta: {}", stats.highest_seq));
                    }
                });
        }
    }
}
