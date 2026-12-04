use room_rtc::{config_loader::Config, logger::Logger, server::servidor::Server};
use std::io;

fn main() -> io::Result<()> {
    let config = Config::load("config/server.config");

    let port_num = config.get_int("port", 8080);
    let log_enabled = config.get_bool("log_enabled", true);
    let max_users = config.get_int("max_users", 10) as usize;

    let logger = Logger::new("server", log_enabled)?;

    logger.info("╔════════════════════════════════════════════════════╗".to_string());
    logger.info("║       Bogosoft - Servidor de Señalización         ║".to_string());
    logger.info("╚════════════════════════════════════════════════════╝\n".to_string());

    let server_addr = format!("0.0.0.0:{}", port_num);

    logger.info(format!(
        "Config cargada -> Puerto: {}, Max Users: {}, Log: {}",
        port_num, max_users, log_enabled
    ));
    // logger.info(format!("Iniciando servidor en {}", server_addr));

    match local_ip_address::local_ip() {
        Ok(my_local_ip) => {
            logger.info(format!(
                "IP Local detectada: {:?}:{}",
                my_local_ip, port_num
            ));
        }
        Err(_) => {
            logger.error("No se pudo detectar la IP local automáticamente.".to_string());
        }
    }

    logger.info("Presiona Ctrl+C para detener el servidor\n".to_string());

    let server = Server::new(&server_addr, max_users, logger.clone())?;
    server.start()?;

    Ok(())
}
