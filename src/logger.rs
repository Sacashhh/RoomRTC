use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub enum LogLevel {
    Info,
    Error,
}

#[derive(Clone, Debug)]
pub struct Logger {
    sender: Sender<(LogLevel, String)>,
}

impl Logger {
    /// Inicializa el logger de forma parametrizable.
    ///
    /// # Argumentos
    /// * `suffix` - El sufijo para el nombre del archivo (ej: "client" -> "logs/1_client.txt")
    /// * `console_output` - Si es true (1), imprime en consola. Si es false (0), solo guarda en archivo.
    pub fn new(suffix: &str, console_output: bool) -> std::io::Result<Self> {
        let (tx, rx) = channel::<(LogLevel, String)>();

        // 1. Crear directorio logs/ si no existe
        let log_dir = "logs";
        if !Path::new(log_dir).exists() {
            fs::create_dir(log_dir)?;
            if console_output {
                println!("[Logger] Directorio '{}' creado.", log_dir);
            }
        }

        // 2. Determinar nombre de archivo incremental dentro de logs/
        let mut counter = 1;
        let filename;
        let suffix_owned = suffix.to_string();

        loop {
            // Formato: logs/1_client.txt
            let candidate = format!("{}/{}_{}.txt", log_dir, counter, suffix_owned);
            if !Path::new(&candidate).exists() {
                filename = candidate;
                break;
            }
            counter += 1;
        }

        if console_output {
            println!("[Logger] Guardando logs en: {}", filename);
        }

        // 3. Abrir archivo
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&filename)?;

        // 4. Worker Thread
        thread::spawn(move || {
            let mut log_file = file;

            while let Ok((level, msg)) = rx.recv() {
                let log_time = get_time_string();
                let log_entry = format!("[{}] {}", log_time, msg);

                // Escribir en disco (Siempre)
                if let Err(e) = writeln!(log_file, "{}", log_entry) {
                    // Si falla el disco, intentamos imprimir el error crítico en stderr
                    eprintln!("ERROR CRITICO LOGGER (Disco lleno/permisos): {}", e);
                }

                // Imprimir en consola (Solo si está habilitado)
                if console_output {
                    match level {
                        LogLevel::Info => println!("{}", msg),
                        LogLevel::Error => eprintln!("{}", msg),
                    }
                }
            }
        });

        Ok(Logger { sender: tx })
    }

    pub fn info(&self, msg: String) {
        let _ = self.sender.send((LogLevel::Info, msg));
    }

    pub fn error(&self, msg: String) {
        let _ = self.sender.send((LogLevel::Error, msg));
    }
}

fn get_time_string() -> String {
    let now = SystemTime::now();
    let duration = match now.duration_since(UNIX_EPOCH) {
        Ok(d) => d,
        Err(_) => Duration::from_secs(0),
    };

    let total_seconds = duration.as_secs();
    let seconds = total_chunks(total_seconds);

    format!("{:02}:{:02}:{:02}", seconds.0, seconds.1, seconds.2)
}

fn total_chunks(total_seconds: u64) -> (u64, u64, u64) {
    let seconds_within_day = total_seconds % 86_400;
    let hour = seconds_within_day / 3600;
    let minute = (seconds_within_day % 3600) / 60;
    let second = seconds_within_day % 60;
    (hour, minute, second)
}
