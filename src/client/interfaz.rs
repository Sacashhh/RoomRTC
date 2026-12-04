use eframe::egui;
use std::sync::{Arc, Mutex};

use crate::client::call::call_session::CallSession;
use crate::client::camera::CameraController;
use crate::client::connection::Connection;
use crate::client::sdp::{sdp_parser::parse_sdp_from_string, Sdp};
use crate::client::server_client::ServerClient;

use crate::client::ui::{
    login_screen::{LoginAction, LoginScreen},
    register_screen::{RegisterAction, RegisterScreen},
    start_screen::{StartAction, StartScreen},
    user_list_screen::{CallAction, UserListScreen},
    video_screen::VideoScreen,
};
use crate::config_loader::Config;
use crate::logger::Logger;

#[derive(PartialEq)]
enum ScreenState {
    Start,
    Register,
    Login,
    UserList,
    Video,
}

pub struct GuiApp {
    screen: ScreenState,
    username: Option<String>,
    sdp_local: Sdp,
    camera_controller: Arc<CameraController>,
    connection: Arc<Connection>,
    logger: Logger,

    config: Arc<Config>,

    start_screen: Option<StartScreen>,
    register_screen: Option<RegisterScreen>,
    login_screen: Option<LoginScreen>,
    user_list_screen: Option<UserListScreen>,
    video_screen: Option<VideoScreen>,

    server_client: Option<Arc<Mutex<Option<ServerClient>>>>,
    server_addr: String,

    current_call: Option<CallSession>,
    remote_username: Option<String>,
}

impl GuiApp {
    pub fn new(
        sdp_local: Sdp,
        camera_controller: Arc<CameraController>,
        connection: Arc<Connection>,
        server_addr: String,
        logger: Logger,
        config: Arc<Config>,
    ) -> Self {
        Self {
            screen: ScreenState::Start,
            username: None,
            sdp_local,
            camera_controller,
            connection,
            logger,
            config,

            server_addr,

            current_call: None,
            remote_username: None,
            server_client: None,

            start_screen: Some(StartScreen::new()),
            register_screen: Some(RegisterScreen::new()),
            login_screen: Some(LoginScreen::new()),
            user_list_screen: None,
            video_screen: None,
        }
    }

    fn transition_to_video(
        &mut self,
        remote_sdp_str: String,
        remote_user: String,
    ) -> Result<(), String> {
        let remote_sdp = parse_sdp_from_string(&remote_sdp_str, &self.logger)
            .map_err(|e| format!("Error parseando SDP remoto: {}", e))?;

        self.remote_username = Some(remote_user);

        let (call, ui_receivers, event_rx, sctp_event_rx) = CallSession::new(
            self.connection.clone(),
            self.camera_controller.clone(),
            self.sdp_local.clone(),
            remote_sdp,
            self.logger.clone(),
            self.config.clone(),
        );

        self.video_screen = Some(VideoScreen::new(
            call.peer_state.clone(),
            self.camera_controller.clone(),
            ui_receivers,
            event_rx,
            sctp_event_rx,
            call.engine.clone(),
            self.logger.clone(),
        ));

        self.current_call = Some(call);
        self.screen = ScreenState::Video;
        Ok(())
    }
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                match self.screen {
                    ScreenState::Start => {
                        if let Some(screen) = &mut self.start_screen {
                            if let Some(action) = screen.update(ui) {
                                match action {
                                    StartAction::GoToRegister => {
                                        self.screen = ScreenState::Register;
                                        if let Some(reg_screen) = &mut self.register_screen {
                                            reg_screen.username.clear();
                                            reg_screen.password.clear();
                                            reg_screen.error_message.clear();
                                        }
                                    }
                                    StartAction::GoToLogin => {
                                        self.screen = ScreenState::Login;
                                        if let Some(login_screen) = &mut self.login_screen {
                                            login_screen.username.clear();
                                            login_screen.password.clear();
                                            login_screen.error_message.clear();
                                        }
                                    }
                                    StartAction::Exit => {
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                            }
                        }
                    }

                    ScreenState::Register => {
                        if let Some(screen) = &mut self.register_screen {
                            if let Some(action) = screen.update(ui) {
                                match action {
                                    RegisterAction::Register(username, password) => {
                                        match ServerClient::connect(&self.server_addr, self.logger.clone()) {
                                            Ok(mut client) => {
                                                match client.register(&username, &password) {
                                                    Ok(_) => {
                                                        self.screen = ScreenState::Login;
                                                        if let Some(login_screen) = &mut self.login_screen {
                                                            login_screen.set_succes("¡Registro exitoso! Por favor inicie sesión.");
                                                            login_screen.username = username;
                                                            login_screen.password.clear();
                                                        }
                                                    }
                                                    Err(e) => {
                                                        screen.set_error(&format!("Error: {}", e));
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                screen.set_error(&format!("No se pudo conectar al servidor: {}", e));
                                            }
                                        }
                                    }
                                    RegisterAction::GoBack => {
                                        self.screen = ScreenState::Start;
                                        screen.error_message.clear();
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    ScreenState::Login => {
                        if let Some(screen) = &mut self.login_screen {
                            if let Some(action) = screen.update(ui) {
                                match action {
                                    LoginAction::Login(username, password) => {
                                        match ServerClient::connect(&self.server_addr, self.logger.clone()) {
                                            Ok(mut client) => {
                                                let mut new_sdp = self.sdp_local.clone();
                                                new_sdp.ice_ufrag = username.clone();

                                                self.sdp_local = new_sdp;

                                                let sdp_str = self.sdp_local.to_string();

                                                match client.login(&username, &password, &sdp_str) {
                                                    Ok(_) => {
                                                        self.username = Some(username.clone());

                                                        self.server_client = Some(Arc::new(Mutex::new(Some(client))));

                                                        self.screen = ScreenState::UserList;
                                                    }
                                                    Err(e) => {
                                                        screen.set_error(&format!("Login fallido: {}", e));
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                screen.set_error(&format!("Error de conexión: {}", e));
                                            }
                                        }
                                    }
                                    LoginAction::GoBack => {
                                        self.screen = ScreenState::Start;
                                        screen.error_message.clear();
                                    }
                                }
                            }
                        }
                    }

                    ScreenState::UserList => {
                        if self.username.is_none() || self.server_client.is_none() {
                            self.screen = ScreenState::Login;
                            return;
                        }

                        if self.user_list_screen.is_none() {
                            if let (Some(u), Some(sc)) = (self.username.clone(), self.server_client.clone()) {
                                self.user_list_screen = Some(UserListScreen::new(u, &self.server_addr, sc, self.logger.clone()));
                            }
                        }

                        if let Some(screen) = &mut self.user_list_screen {
                            if let Some(action) = screen.update(ctx) {
                                match action {
                                    CallAction::InitiateOutgoing(target) => {
                                        if let Err(e) = screen.on_initiate_call(&target) {
                                            self.logger.error(format!("[GUI] Error iniciando llamada: {}", e));
                                        }
                                    }
                                    CallAction::CallAccepted(remote_user, sdp) => {
                                        if let Err(e) = self.transition_to_video(sdp, remote_user) {
                                            self.logger.error(format!("[GUI] Error iniciando video saliente: {}", e));
                                        }
                                    }
                                    CallAction::AcceptIncoming(from, sdp) => {
                                        let local_sdp = self.sdp_local.to_string();
                                        match screen.accept_call(&from, &sdp, &local_sdp) {
                                            Ok(_) => {
                                                if let Err(e) = self.transition_to_video(sdp, from) {
                                                    self.logger.error(format!("[GUI] Error iniciando video entrante: {}", e));
                                                }
                                            }
                                            Err(e) => self.logger.error(format!("[GUI] Error enviando aceptación: {}", e)),
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    ScreenState::Video => {
                        if let Some(video_screen) = &mut self.video_screen {
                            if video_screen.update(ctx) {

                                if let Some(call) = self.current_call.take() {
                                    call.hangup();
                                }

                                if let Some(ref server_client) = self.server_client {
                                    if let Ok(mut client_guard) = server_client.lock() {
                                        if let Some(ref mut client) = *client_guard {
                                            if let Some(username) = &self.username {
                                                if let Some(remote) = &self.remote_username {
                                                    if let Err(e) = client.end_call(username, remote) {
                                                        self.logger.error(format!("[UI] Error finalizando llamada: {}", e));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if let Some(user_list_screen) = &mut self.user_list_screen {
                                    user_list_screen.refresh();
                                }

                                self.video_screen = None;
                                self.screen = ScreenState::UserList;
                            }
                        } else {
                            self.screen = ScreenState::UserList;
                        }
                    }
                }
            });
        });

        let repaint_interval = if self.screen == ScreenState::Video {
            // Durante video: 50ms (20 FPS) es suficiente para UI
            std::time::Duration::from_millis(50)
        } else {
            // Otras pantallas: 100ms (10 FPS)
            std::time::Duration::from_millis(100)
        };
        ctx.request_repaint_after(repaint_interval);
    }
}
