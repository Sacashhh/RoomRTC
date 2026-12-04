use eframe::NativeOptions;
use room_rtc::{
    client::camera::CameraController, client::connection::Connection, client::interfaz::GuiApp,
    config_loader::Config, logger::Logger,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Arc::new(Config::load("config/client.config"));

    let log_enabled = config.get_bool("log_enabled", true);
    let logger = Logger::new("client", log_enabled)?;

    logger.info("╔════════════════════════════════════════════════════╗".to_string());
    logger.info("║         Bogosoft - Cliente de Videollamadas       ║".to_string());
    logger.info("╚════════════════════════════════════════════════════╝\n".to_string());

    let args: Vec<String> = std::env::args().collect();
    let server_addr_config = config.get_string("server_address", "127.0.0.1:8080");

    let server_addr = if args.len() > 1 {
        logger.info(format!("Usando IP de argumentos: {}", args[1]));
        args[1].clone()
    } else {
        logger.info(format!("Usando IP de config: {}", server_addr_config));
        server_addr_config
    };

    logger.info("Iniciando componentes...".to_string());

    let placeholder_username = "placeholder_user".to_string();

    let conexion =
        Connection::create_connection(placeholder_username, config.clone(), logger.clone())
            .map_err(|e| format!("Error creando conexión: {}", e))?;

    let conexion = Arc::new(conexion);
    let running = Arc::new(AtomicBool::new(true));

    let camera_controller = Arc::new(CameraController::new(logger.clone()));

    logger.info("Iniciando interfaz gráfica...\n".to_string());

    let logger_clone = logger.clone();

    let config_for_gui = config.clone();

    eframe::run_native(
        "Bogosoft - Videollamadas",
        NativeOptions::default(),
        Box::new(move |_cc| {
            Ok(Box::new(GuiApp::new(
                conexion.sdp_local.clone(),
                camera_controller.clone(),
                conexion.clone(),
                server_addr.clone(),
                logger_clone,
                config_for_gui,
            )))
        }),
    )?;

    running.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    logger.info("\n[Main] Aplicación cerrada correctamente".to_string());
    Ok(())
}
