use eframe::egui;
use std::sync::{mpsc::Receiver, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::client::server_client::ServerClient;
use crate::client::server_listener::spawn_server_listener;
use crate::logger::Logger;
use crate::server::protocol::{ServerMessage, UserStatus};

const CALL_TIMEOUT_SECS: u64 = 20;

#[derive(Clone, Debug, PartialEq)]
pub enum UserListScreenState {
    List,
    WaitingForAcceptance(String, Instant),
}

#[derive(Clone, Debug)]
pub struct UserEntry {
    pub username: String,
    pub status: UserStatus,
}

#[derive(Clone, Debug)]
pub struct IncomingCall {
    pub from: String,
    pub sdp: String,
    pub received_at: Instant,
}

pub struct UserListScreen {
    users: Vec<UserEntry>,
    current_username: String,
    selected_user: Option<String>,
    status_message: String,
    server_client: Arc<Mutex<Option<ServerClient>>>,
    state: UserListScreenState,
    incoming_call: Option<IncomingCall>,
    show_call_dialog: bool,
    listener_rx: Receiver<ServerMessage>,
    logger: Logger,
}

impl UserListScreen {
    pub fn new(
        current_username: String,
        _server_addr: &str,
        server_client: Arc<Mutex<Option<ServerClient>>>,
        logger: Logger,
    ) -> Self {
        let listener_rx = spawn_server_listener(server_client.clone(), logger.clone());

        Self {
            users: Vec::new(),
            current_username,
            selected_user: None,
            status_message: "Conectado. Esperando datos...".to_string(),
            server_client,
            state: UserListScreenState::List,
            incoming_call: None,
            show_call_dialog: false,
            listener_rx,
            logger,
        }
    }

    pub fn revert_state_on_transition_failure(&mut self) {
        if let UserListScreenState::WaitingForAcceptance(_, _) = self.state {
            self.status_message = "Fallo al iniciar video".to_string();
            self.state = UserListScreenState::List;
        }
    }

    /// Resetea el estado de la pantalla y solicita una actualización de la lista
    pub fn refresh(&mut self) {
        self.state = UserListScreenState::List;
        self.incoming_call = None;
        self.show_call_dialog = false;
        self.status_message = "Actualizando...".to_string();
        self.selected_user = None;

        self.request_initial_list();
    }

    fn request_initial_list(&mut self) {
        let mut fetched_list = None;

        {
            if let Ok(mut client_guard) = self.server_client.lock() {
                if let Some(ref mut client) = *client_guard {
                    if let Ok(list) = client.get_user_list() {
                        fetched_list = Some(list);
                    }
                }
            }
        }

        if let Some(list) = fetched_list {
            self.update_users_from_vec(list);
        }
    }

    fn update_users_from_vec(&mut self, user_list: Vec<(String, UserStatus)>) {
        self.users = user_list
            .into_iter()
            .filter(|(name, _)| name != &self.current_username)
            .map(|(username, status)| UserEntry { username, status })
            .collect();

        if self.users.is_empty() {
            self.status_message = "No hay otros usuarios".to_string();
        } else {
            self.status_message = format!("Lista actualizada ({} usuarios)", self.users.len());
        }
    }

    fn check_incoming_messages(&mut self) -> Option<CallAction> {
        while let Ok(message) = self.listener_rx.try_recv() {
            match message {
                ServerMessage::UserListResponse { users } => {
                    self.update_users_from_vec(users);

                    let mut should_cancel = false;
                    let mut caller_name = String::new();

                    if let Some(ref call) = self.incoming_call {
                        if let Some(caller) = self.users.iter().find(|u| u.username == call.from) {
                            if caller.status == UserStatus::Available
                                || caller.status == UserStatus::Offline
                            {
                                should_cancel = true;
                                caller_name = caller.username.clone();
                            }
                        }
                    }

                    if should_cancel {
                        self.logger.info(format!(
                            "[UserList] El usuario '{}' canceló la llamada",
                            caller_name
                        ));

                        if let Some(call) = self.incoming_call.take() {
                            self.show_call_dialog = false;
                            self.status_message = format!("Llamada cancelada por {}", caller_name);

                            if let Ok(mut client_guard) = self.server_client.lock() {
                                if let Some(ref mut client) = *client_guard {
                                    if let Err(e) =
                                        client.end_call(&self.current_username, &call.from)
                                    {
                                        self.logger.error(format!(
                                            "[UI] Error terminando llamada cancelada: {}",
                                            e
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }

                ServerMessage::CallRequest { from, sdp } => {
                    if self.incoming_call.is_none() && self.state == UserListScreenState::List {
                        self.incoming_call = Some(IncomingCall {
                            from: from.clone(),
                            sdp,
                            received_at: Instant::now(),
                        });
                        self.show_call_dialog = true;
                    } else if let Ok(mut client_guard) = self.server_client.lock() {
                        if let Some(ref mut client) = *client_guard {
                            if let Err(e) = client.reject_call(&from, &self.current_username) {
                                self.logger.error(format!(
                                    "[UI] Error rechazando llamada automáticamente: {}",
                                    e
                                ));
                            }
                        }
                    }
                }
                ServerMessage::CallAccepted { from, sdp } => {
                    if let UserListScreenState::WaitingForAcceptance(_, _) = self.state {
                        self.state = UserListScreenState::List;
                        return Some(CallAction::CallAccepted(from, sdp));
                    }
                }
                ServerMessage::CallRejected { from } => {
                    self.status_message = format!("{} rechazó tu llamada", from);
                    if let UserListScreenState::WaitingForAcceptance(_, _) = self.state {
                        self.state = UserListScreenState::List;
                        return Some(CallAction::CallRejected(from));
                    }
                }
                ServerMessage::CallEnded { .. } => {}
                _ => {}
            }
        }
        None
    }

    pub fn update(&mut self, ctx: &egui::Context) -> Option<CallAction> {
        if let Some(action) = self.check_incoming_messages() {
            return Some(action);
        }

        let state_to_draw = self.state.clone();

        match state_to_draw {
            UserListScreenState::List => self.show_user_list(ctx),

            UserListScreenState::WaitingForAcceptance(target, start_time) => {
                if start_time.elapsed() >= Duration::from_secs(CALL_TIMEOUT_SECS) {
                    self.status_message = format!("Sin respuesta de {}", target);
                    self.cancel_outgoing_call();
                    self.state = UserListScreenState::List;
                    ctx.request_repaint();
                    return None;
                }
                self.show_waiting_screen(ctx, &target)
            }
        }
    }

    fn show_waiting_screen(
        &mut self,
        ctx: &egui::Context,
        waiting_for: &str,
    ) -> Option<CallAction> {
        let mut action = None;

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);

                egui::Frame::popup(ui.style())
                    .inner_margin(20.0)
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.heading(egui::RichText::new("📞 Llamando...").strong().size(22.0));

                            ui.add_space(10.0);

                            ui.label(
                                egui::RichText::new(format!("Esperando a {}", waiting_for))
                                    .size(16.0),
                            );

                            ui.add_space(20.0);

                            ui.spinner();

                            if let UserListScreenState::WaitingForAcceptance(_, start_time) =
                                self.state
                            {
                                let elapsed = start_time.elapsed().as_secs();
                                let remaining = CALL_TIMEOUT_SECS.saturating_sub(elapsed);
                                ui.add_space(12.0);
                                ui.label(
                                    egui::RichText::new(format!("Tiempo restante: {}s", remaining))
                                        .color(egui::Color32::GRAY),
                                );
                            }

                            ui.add_space(25.0);

                            ui.horizontal(|ui| {
                                let total_width = ui.available_width();
                                let button_width = 120.0;

                                if total_width > button_width {
                                    ui.add_space((total_width - button_width) / 2.0);
                                }

                                if ui
                                    .add(
                                        egui::Button::new("❌ Cancelar")
                                            .min_size(egui::vec2(button_width, 34.0)),
                                    )
                                    .clicked()
                                {
                                    self.cancel_outgoing_call();
                                    self.state = UserListScreenState::List;
                                    action =
                                        Some(CallAction::CancelOutgoing(waiting_for.to_string()));
                                }
                            });
                        });
                    });
            });
        });

        if let Some(dialog_action) = self.show_call_dialog_window(ctx) {
            action = Some(dialog_action);
        }

        action
    }

    fn show_user_list(&mut self, ctx: &egui::Context) -> Option<CallAction> {
        let mut action = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("Usuarios");
                ui.label(format!("Usuario: {}", self.current_username));
                ui.colored_label(egui::Color32::GRAY, &self.status_message);

                ui.add_space(10.0);
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        if self.users.is_empty() {
                            ui.label("No hay usuarios.");
                        } else {
                            for user in &self.users {
                                ui.horizontal(|ui| {
                                    let (color, text) = match user.status {
                                        UserStatus::Available => (egui::Color32::GREEN, "●"),
                                        UserStatus::Busy => (egui::Color32::RED, "●"),
                                        UserStatus::Offline => (egui::Color32::GRAY, "○"),
                                    };
                                    ui.colored_label(color, text);
                                    ui.label(&user.username);

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let enabled =
                                                matches!(user.status, UserStatus::Available);
                                            if ui
                                                .add_enabled(enabled, egui::Button::new("📞"))
                                                .clicked()
                                            {
                                                self.selected_user = Some(user.username.clone());
                                                action = Some(CallAction::InitiateOutgoing(
                                                    user.username.clone(),
                                                ));
                                            }
                                        },
                                    );
                                });
                                ui.separator();
                            }
                        }
                    });

                ui.add_space(20.0);
                if ui.button("Salir").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if let Some(dialog_action) = self.show_call_dialog_window(ctx) {
            action = Some(dialog_action);
        }
        action
    }

    fn show_call_dialog_window(&mut self, ctx: &egui::Context) -> Option<CallAction> {
        let mut action = None;

        if self.show_call_dialog {
            if let Some(ref call) = self.incoming_call.clone() {
                let mut close_dialog = false;
                let mut accept = false;
                let mut reject = false;

                egui::Window::new("📞 Llamada Entrante")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(10.0);
                            ui.heading(&call.from);
                            ui.add_space(10.0);
                            ui.label("Te está llamando...");
                            ui.add_space(20.0);

                            ui.horizontal(|ui| {
                                let total_width = ui.available_width();
                                let button_width = 80.0;
                                let spacing = 20.0;
                                let block_width = button_width * 2.0 + spacing;

                                if total_width > block_width {
                                    ui.add_space((total_width - block_width) / 2.0);
                                }

                                if ui
                                    .add(
                                        egui::Button::new("✅ Aceptar")
                                            .min_size(egui::vec2(button_width, 32.0)),
                                    )
                                    .clicked()
                                {
                                    accept = true;
                                    close_dialog = true;
                                }

                                ui.add_space(spacing);

                                if ui
                                    .add(
                                        egui::Button::new("❌ Rechazar")
                                            .min_size(egui::vec2(button_width, 32.0)),
                                    )
                                    .clicked()
                                {
                                    reject = true;
                                    close_dialog = true;
                                }
                            });
                        });
                    });

                if accept {
                    action = Some(CallAction::AcceptIncoming(
                        call.from.clone(),
                        call.sdp.clone(),
                    ));
                    self.incoming_call = None;
                }

                if reject {
                    self.reject_incoming_call();
                }

                if close_dialog {
                    self.show_call_dialog = false;
                }
            } else {
                self.show_call_dialog = false;
            }
        }
        action
    }

    fn reject_incoming_call(&mut self) {
        if let Some(ref call) = self.incoming_call {
            if let Ok(mut client_guard) = self.server_client.lock() {
                if let Some(ref mut client) = *client_guard {
                    if let Err(e) = client.reject_call(&call.from, &self.current_username) {
                        self.logger
                            .error(format!("[UI] Error rechazando llamada: {}", e));
                    }
                }
            }
            self.incoming_call = None;
            self.status_message = "Llamada rechazada".to_string();
        }
    }

    fn cancel_outgoing_call(&mut self) {
        let target = if let UserListScreenState::WaitingForAcceptance(ref t, _) = self.state {
            t.clone()
        } else {
            return;
        };

        if let Ok(mut client_guard) = self.server_client.lock() {
            if let Some(ref mut client) = *client_guard {
                if let Err(e) = client.end_call(&self.current_username, &target) {
                    self.logger
                        .error(format!("[UI] Error cancelando llamada saliente: {}", e));
                }
            }
        }
    }

    pub fn on_initiate_call(&mut self, target_user: &str) -> Result<(), String> {
        {
            let mut client_guard = self.server_client.lock().map_err(|_| "Lock error")?;
            if let Some(ref mut client) = *client_guard {
                client
                    .request_call(&self.current_username, target_user)
                    .map_err(|e| format!("Error red: {}", e))?;
            }
        }
        self.state =
            UserListScreenState::WaitingForAcceptance(target_user.to_string(), Instant::now());
        Ok(())
    }

    pub fn accept_call(
        &mut self,
        from: &str,
        _sdp_remote: &str,
        sdp_local: &str,
    ) -> Result<(), String> {
        let mut client_guard = self.server_client.lock().map_err(|_| "Lock error")?;
        if let Some(ref mut client) = *client_guard {
            client
                .accept_call(from, &self.current_username, sdp_local)
                .map_err(|e| format!("Error red: {}", e))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum CallAction {
    InitiateOutgoing(String),
    AcceptIncoming(String, String),
    CallAccepted(String, String),
    CallRejected(String),
    CancelOutgoing(String),
}

/*
#[derive(Debug, Clone)]
pub enum CallAction {
    InitiateOutgoing(String),
    AcceptIncoming(String, String),
    CallAccepted(String, String),
    CallRejected(String),
    CancelOutgoing(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_user_entry_creation() {
        let user = UserEntry {
            username: "test_user".to_string(),
            status: UserStatus::Available,
        };

        assert_eq!(user.username, "test_user");
        assert!(matches!(user.status, UserStatus::Available));
    }

    #[test]
    fn test_incoming_call_creation() {
        let call = IncomingCall {
            from: "alice".to_string(),
            sdp: "test_sdp".to_string(),
            received_at: Instant::now(),
        };

        assert_eq!(call.from, "alice");
        assert_eq!(call.sdp, "test_sdp");
    }
}
*/
