use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead};
use std::path::Path;

// Mantenemos el Enum interno, pero ya no necesitas exponerlo tanto
#[derive(Debug, Clone)]
pub enum ConfigValue {
    Text(String),
    Number(i32),
    Flag(bool),
}

// Struct Wrapper: Esto actúa como tu objeto de "Properties" en Java
pub struct Config {
    map: HashMap<String, ConfigValue>,
}

impl Config {
    /// Carga el archivo y devuelve una instancia de Config
    pub fn load(file_path: &str) -> Self {
        let mut config_map = HashMap::new();
        let path = Path::new(file_path);

        if let Ok(file) = File::open(path) {
            let reader = io::BufReader::new(file);

            for line in reader.lines().map_while(Result::ok) {
                if line.trim().is_empty() || line.trim().starts_with('#') {
                    continue;
                }

                if let Some((key, value)) = line.split_once(':') {
                    let clean_key = key.trim().to_string();
                    let clean_value = value.trim();

                    let parsed_value = if let Ok(int_val) = clean_value.parse::<i32>() {
                        ConfigValue::Number(int_val)
                    } else if let Ok(bool_val) = clean_value.parse::<bool>() {
                        ConfigValue::Flag(bool_val)
                    } else {
                        ConfigValue::Text(clean_value.to_string())
                    };

                    config_map.insert(clean_key, parsed_value);
                }
            }
        } else {
            // Si falla, retornamos un mapa vacío, los defaults se aplicarán en los getters
            eprintln!(
                "Warning: No se encontró el archivo {}, se usarán valores por defecto.",
                file_path
            );
        }

        Config { map: config_map }
    }

    /// Obtiene un entero, o devuelve el default si no existe o es otro tipo
    pub fn get_int(&self, key: &str, default: i32) -> i32 {
        match self.map.get(key) {
            Some(ConfigValue::Number(n)) => *n,
            _ => default,
        }
    }

    /// Obtiene un booleano, o devuelve el default
    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.map.get(key) {
            Some(ConfigValue::Flag(b)) => *b,
            _ => default,
        }
    }

    /// Obtiene un String, o devuelve el default
    pub fn get_string(&self, key: &str, default: &str) -> String {
        match self.map.get(key) {
            Some(ConfigValue::Text(s)) => s.clone(),
            _ => default.to_string(),
        }
    }
}
