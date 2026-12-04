use eframe::egui;

#[derive(Debug, Clone, PartialEq)]
pub enum RegisterAction {
    Register(String, String),
    GoBack,
    Success(String),
}

#[derive(Default)]
pub struct RegisterScreen {
    pub username: String,
    pub password: String,
    pub error_message: String,
}

impl RegisterScreen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, ui: &mut egui::Ui) -> Option<RegisterAction> {
        let mut action = None;

        ui.label("Registro de nueva cuenta");
        ui.add_space(10.0);

        ui.label("Nombre de usuario:");
        ui.add(
            egui::TextEdit::singleline(&mut self.username)
                .hint_text("Ingrese su usuario")
                .desired_width(200.0),
        );

        ui.add_space(5.0);

        ui.label("Contraseña:");
        ui.add(
            egui::TextEdit::singleline(&mut self.password)
                .password(true)
                .hint_text("Ingrese su contraseña")
                .desired_width(200.0),
        );

        ui.add_space(10.0);

        if !self.error_message.is_empty() {
            ui.colored_label(egui::Color32::RED, &self.error_message);
            ui.add_space(5.0);
        }

        ui.horizontal(|ui| {
            ui.allocate_space(egui::vec2((ui.available_width() - 200.0) / 2.0, 0.0));

            if ui.button("Registrar").clicked() {
                if self.username.trim().is_empty() || self.password.trim().is_empty() {
                    self.error_message = "Usuario y contraseña no pueden estar vacíos".to_string();
                } else {
                    action = Some(RegisterAction::Register(
                        self.username.clone(),
                        self.password.clone(),
                    ));
                }
            }

            if ui.button("Volver").clicked() {
                action = Some(RegisterAction::GoBack);
            }
        });

        action
    }

    pub fn set_error(&mut self, msg: &str) {
        self.error_message = msg.to_string();
    }
}
