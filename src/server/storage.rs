use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

#[cfg(not(test))]
const CREDENTIALS_FILE: &str = "credentials.csv";

#[cfg(test)]
const CREDENTIALS_FILE: &str = "test_credentials.csv";

/// Genera el hash SHA-256 de una contraseña
fn hash_password(password: &str) -> String {
    format!("{:x}", Sha256::digest(password.as_bytes()))
}

/// Guarda un nuevo usuario en el CSV
pub fn save_credentials(username: &str, password: &str) -> Result<(), String> {
    // Sanitización: rechazar caracteres que corrompen el CSV
    if username.contains(',') || username.contains('\n') || username.contains('\r') {
        return Err("El nombre de usuario no puede contener comas ni saltos de línea".to_string());
    }
    if password.contains('\n') || password.contains('\r') {
        return Err("La contraseña no puede contener saltos de línea".to_string());
    }

    let file_exists = Path::new(CREDENTIALS_FILE).exists();

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(CREDENTIALS_FILE)
        .map_err(|e| format!("Error al abrir archivo: {}", e))?;

    if !file_exists {
        writeln!(file, "username,password")
            .map_err(|e| format!("Error escribiendo encabezado: {}", e))?;
    }

    let hashed = hash_password(password);
    writeln!(file, "{},{}", username, hashed)
        .map_err(|e| format!("Error guardando credenciales: {}", e))?;

    Ok(())
}

/// Verifica si un usuario ya existe
pub fn check_credentials_exist(username: &str) -> bool {
    if !Path::new(CREDENTIALS_FILE).exists() {
        return false;
    }

    if let Ok(file) = File::open(CREDENTIALS_FILE) {
        let reader = BufReader::new(file);
        for line_content in reader.lines().skip(1).flatten() {
            let parts: Vec<&str> = line_content.split(',').collect();
            if !parts.is_empty() && parts[0] == username {
                return true;
            }
        }
    }
    false
}

/// Valida usuario y contraseña para el login
pub fn validate_credentials(username: &str, password: &str) -> bool {
    if !Path::new(CREDENTIALS_FILE).exists() {
        return false;
    }

    let hashed = hash_password(password);

    if let Ok(file) = File::open(CREDENTIALS_FILE) {
        let reader = BufReader::new(file);
        for line_content in reader.lines().skip(1).flatten() {
            let parts: Vec<&str> = line_content.split(',').collect();
            if parts.len() >= 2 && parts[0] == username && parts[1] == hashed {
                return true;
            }
        }
    }
    false
}

/// Devuelve una lista de TODOS los nombres de usuario registrados
pub fn get_all_usernames() -> Vec<String> {
    let mut users = Vec::new();

    if !Path::new(CREDENTIALS_FILE).exists() {
        return users;
    }

    if let Ok(file) = File::open(CREDENTIALS_FILE) {
        let reader = BufReader::new(file);
        for line_content in reader.lines().skip(1).flatten() {
            let parts: Vec<&str> = line_content.split(',').collect();
            if !parts.is_empty() {
                let u = parts[0].trim();
                if !u.is_empty() {
                    users.push(u.to_string());
                }
            }
        }
    }
    users
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    static TEST_MUTEX: Mutex<()> = Mutex::new(());

    fn setup() -> std::sync::MutexGuard<'static, ()> {
        let lock = TEST_MUTEX.lock().unwrap();
        let _ = fs::remove_file(CREDENTIALS_FILE);
        lock
    }

    #[test]
    fn test_hash_password() {
        let hash1 = hash_password("password123");
        let hash2 = hash_password("password123");
        assert_eq!(hash1, hash2);
        assert_eq!(hash1.len(), 64);
    }

    #[test]
    fn test_save_valid_credentials() {
        let _lock = setup();
        assert!(save_credentials("testuser", "testpass").is_ok());
        assert!(Path::new(CREDENTIALS_FILE).exists());
    }

    #[test]
    fn test_save_invalid_credentials() {
        let _lock = setup();
        // Comas en el usuario
        assert!(save_credentials("test,user", "testpass").is_err());
        // Saltos de línea
        assert!(save_credentials("test\nuser", "testpass").is_err());
        assert!(save_credentials("testuser", "test\npass").is_err());
    }

    #[test]
    fn test_check_credentials_exist() {
        let _lock = setup();
        assert!(!check_credentials_exist("user1"));

        save_credentials("user1", "pass1").unwrap();
        assert!(check_credentials_exist("user1"));
        assert!(!check_credentials_exist("user2"));
    }

    #[test]
    fn test_validate_credentials() {
        let _lock = setup();
        save_credentials("valid_user", "secure_pass").unwrap();

        assert!(validate_credentials("valid_user", "secure_pass"));
        assert!(!validate_credentials("valid_user", "wrong_pass"));
        assert!(!validate_credentials("wrong_user", "secure_pass"));
    }

    #[test]
    fn test_get_all_usernames() {
        let _lock = setup();
        assert!(get_all_usernames().is_empty());

        save_credentials("user_a", "pass_a").unwrap();
        save_credentials("user_b", "pass_b").unwrap();

        let users = get_all_usernames();
        assert_eq!(users.len(), 2);
        assert!(users.contains(&"user_a".to_string()));
        assert!(users.contains(&"user_b".to_string()));
    }
}
