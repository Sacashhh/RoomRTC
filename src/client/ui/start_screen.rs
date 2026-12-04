use eframe::egui;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StartAction {
    GoToRegister,
    GoToLogin,
    Exit,
}

pub struct StartScreen;

impl Default for StartScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl StartScreen {
    pub fn new() -> Self {
        Self {}
    }

    pub fn update(&mut self, ui: &mut egui::Ui) -> Option<StartAction> {
        let mut action = None;

        ui.vertical_centered(|ui| {
            ui.heading("Bienvenido a Bogosoft");
            ui.add_space(20.0);

            ui.label("Seleccione una opción:");
            ui.add_space(20.0);

            if ui.button("Registrarse").clicked() {
                action = Some(StartAction::GoToRegister);
            }

            ui.add_space(10.0);

            if ui.button("Iniciar Sesión").clicked() {
                action = Some(StartAction::GoToLogin);
            }

            ui.add_space(20.0);

            if ui.button("Cancelar").clicked() {
                action = Some(StartAction::Exit);
            }
        });

        action
    }
}
