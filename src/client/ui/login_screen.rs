use eframe::egui;

#[derive(Debug, Clone, PartialEq)]
pub enum LoginAction {
    Login(String, String),
    GoBack,
}

#[derive(Default)]
pub struct LoginScreen {
    pub username: String,
    pub password: String,
    pub error_message: String,
    pub succes_message: String,
}

impl LoginScreen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, ui: &mut egui::Ui) -> Option<LoginAction> {
        let mut action = None;

        ui.vertical_centered(|ui| {
            ui.heading("Iniciar Sesión");
            ui.add_space(20.0);

            ui.label("Nombre de usuario:");
            ui.add(
                egui::TextEdit::singleline(&mut self.username)
                    .hint_text("Usuario")
                    .desired_width(200.0),
            );

            ui.add_space(10.0);

            ui.label("Contraseña:");
            ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text("Contraseña")
                    .desired_width(200.0),
            );

            ui.add_space(20.0);

            if !self.error_message.is_empty() {
                ui.colored_label(egui::Color32::RED, &self.error_message);
                ui.add_space(10.0);
            }

            if !self.succes_message.is_empty() {
                ui.colored_label(egui::Color32::GREEN, &self.succes_message);
                ui.add_space(10.0);
            }

            ui.horizontal(|ui| {
                let button_width = 80.0;
                let spacing = ui.spacing().item_spacing.x;
                let total_buttons_width = (button_width * 2.0) + spacing;
                let available_width = ui.available_width();
                let padding = (available_width - total_buttons_width) / 2.0;

                ui.add_space(padding.max(0.0));

                if ui.button("Ingresar").clicked() {
                    if self.username.trim().is_empty() || self.password.trim().is_empty() {
                        self.error_message = "Complete todos los campos".to_string();
                    } else {
                        action = Some(LoginAction::Login(
                            self.username.clone(),
                            self.password.clone(),
                        ));
                    }
                }

                if ui.button("Volver").clicked() {
                    action = Some(LoginAction::GoBack);
                }
            });
        });

        action
    }

    pub fn set_error(&mut self, msg: &str) {
        self.succes_message.clear();
        self.error_message = msg.to_string();
    }

    pub fn set_succes(&mut self, msg: &str) {
        self.error_message.clear();
        self.succes_message = msg.to_string();
    }
}
