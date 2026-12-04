use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use std::collections::HashMap;

use crate::logger::Logger;

// =========================================================
// ===================== STREAM STATE ======================
// =========================================================

#[derive(Debug, Clone)]
struct SrtpStream {
    _roc: u32,
    _max_seq: u16,
    _initialized: bool,
}

impl SrtpStream {
    fn _new() -> Self {
        Self {
            _roc: 0,
            _max_seq: 0,
            _initialized: false,
        }
    }

    fn _roc_candidates(&self, seq: u16) -> (u32, u32, u32) {
        let roc = self._roc;
        let diff = seq as i32 - self._max_seq as i32;

        if !self._initialized {
            return (roc, roc, roc);
        }

        if diff < 0 && diff > -1000 {
            return (roc, roc, roc);
        }

        (roc, roc.wrapping_sub(1), roc.wrapping_add(1))
    }

    /// Actualiza estado SOLO después de autenticar correctamente
    fn _commit(&mut self, seq: u16, roc_used: u32) {
        if !self._initialized {
            self._initialized = true;
            self._roc = roc_used;
            self._max_seq = seq;
            return;
        }

        if roc_used > self._roc {
            self._roc = roc_used;
        }

        if seq > self._max_seq {
            self._max_seq = seq;
        }
    }
}

// =========================================================
// ===================== SRTP CONTEXT ======================
// =========================================================

#[derive(Clone)]
pub struct SrtpContext {
    pub local_master_key: Vec<u8>,
    pub local_master_salt: Vec<u8>,
    pub remote_master_key: Vec<u8>,
    pub remote_master_salt: Vec<u8>,

    // Instancias de cifrado (AES-256-GCM)
    local_cipher: Aes256Gcm,
    remote_cipher: Aes256Gcm,

    // Salts  (12 bytes para GCM)
    local_salt_key: Vec<u8>,
    remote_salt_key: Vec<u8>,

    // Contadores de ciclo (Rollover)
    pub local_roc: u32,
    pub local_last_seq: Option<u16>,
    pub remote_rocs: HashMap<u32, u32>, // SSRC -> ROC

    // Protección contra replay (max seq visto)
    pub remote_max_seq: HashMap<u32, u16>,

    streams: HashMap<u32, SrtpStream>,

    pub logger: Logger,
}

impl std::fmt::Debug for SrtpContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SrtpContext")
            .field("streams", &self.streams.len())
            .finish()
    }
}

impl SrtpContext {
    pub fn new(
        local_master_key: Vec<u8>,
        local_master_salt: Vec<u8>,
        remote_master_key: Vec<u8>,
        remote_master_salt: Vec<u8>,
        logger: Logger,
    ) -> Result<Self, String> {
        // Para AES-GCM SRTP: usamos las master keys directamente (32 bytes)
        // Y derivamos salts de 12 bytes para el nonce

        let local_cipher = Aes256Gcm::new_from_slice(&local_master_key).map_err(|e| {
            format!(
                "Clave local SRTP inválida ({} bytes): {}",
                local_master_key.len(),
                e
            )
        })?;
        let remote_cipher = Aes256Gcm::new_from_slice(&remote_master_key).map_err(|e| {
            format!(
                "Clave remota SRTP inválida ({} bytes): {}",
                remote_master_key.len(),
                e
            )
        })?;

        // Para el salt, tomamos los primeros 12 bytes del master salt
        let local_salt_key = local_master_salt[..12].to_vec();
        let remote_salt_key = remote_master_salt[..12].to_vec();

        logger.info("[SRTP] Contexto SRTP creado".to_string());

        Ok(Self {
            local_master_key,
            local_master_salt,
            remote_master_key,
            remote_master_salt,
            local_cipher,
            remote_cipher,
            local_salt_key,
            remote_salt_key,
            local_roc: 0,
            local_last_seq: None,
            remote_rocs: HashMap::new(),
            remote_max_seq: HashMap::new(),
            streams: HashMap::new(),
            logger,
        })
    }

    // =====================================================
    // ======================= RTP =========================
    // =====================================================

    pub fn protect_rtp(
        &mut self,
        payload: &mut Vec<u8>,
        header_bytes: &[u8],
    ) -> Result<(), String> {
        if header_bytes.len() < 12 {
            return Err("Header muy corto".to_string());
        }

        let seq = u16::from_be_bytes([header_bytes[2], header_bytes[3]]);
        let ssrc = u32::from_be_bytes([
            header_bytes[8],
            header_bytes[9],
            header_bytes[10],
            header_bytes[11],
        ]);

        // Actualizar ROC local
        if let Some(last_seq) = self.local_last_seq {
            if last_seq > 60000 && seq < 5000 {
                self.local_roc = self.local_roc.wrapping_add(1);
                self.logger
                    .info(format!("[SRTP] Rollover local a {}", self.local_roc));
            }
        }
        self.local_last_seq = Some(seq);

        let index = ((self.local_roc as u64) << 16) | (seq as u64);

        // Construir nonce (12 bytes para GCM)
        let nonce = self.compute_nonce(&self.local_salt_key, ssrc, index);
        let nonce_array = Nonce::from_slice(&nonce);

        // AES-GCM con datos adicionales autenticados (AAD) = cabecera RTP
        let aad_payload = Payload {
            msg: payload.as_slice(),
            aad: header_bytes,
        };

        // Encriptar + autenticar
        let ciphertext = self
            .local_cipher
            .encrypt(nonce_array, aad_payload)
            .map_err(|e| format!("Fallo de encriptación: {}", e))?;

        // Reemplazar payload con texto cifrado (incluye tag de autenticación)
        *payload = ciphertext;

        Ok(())
    }

    pub fn unprotect_rtp(
        &mut self,
        payload: &mut Vec<u8>,
        header_bytes: &[u8],
    ) -> Result<(), String> {
        if payload.len() < 16 {
            // El tag GCM es de 16 bytes
            return Err("Payload muy corto".to_string());
        }

        let seq = u16::from_be_bytes([header_bytes[2], header_bytes[3]]);
        let ssrc = u32::from_be_bytes([
            header_bytes[8],
            header_bytes[9],
            header_bytes[10],
            header_bytes[11],
        ]);

        // Estimar ROC
        let roc = self.estimate_roc(ssrc, seq);
        let index = ((roc as u64) << 16) | (seq as u64);

        // Construir nonce
        let nonce = self.compute_nonce(&self.remote_salt_key, ssrc, index);
        let nonce_array = Nonce::from_slice(&nonce);

        // Desencriptar AES-GCM + verificar
        let aad_payload = Payload {
            msg: payload.as_slice(),
            aad: header_bytes,
        };

        let plaintext = self
            .remote_cipher
            .decrypt(nonce_array, aad_payload)
            .map_err(|_| {
                let max_seq = match self.remote_max_seq.get(&ssrc) {
                    Some(seq) => *seq,
                    None => 0,
                };
                self.logger
                    .error("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━".to_string());
                self.logger
                    .error("[SRTP] ERROR DE AUTENTICACIÓN".to_string());
                self.logger.error(format!(
                    "[SRTP]   Seq={} SSRC={} ROC={} Index={}",
                    seq, ssrc, roc, index
                ));
                self.logger.error(format!("[SRTP]   max_seq={}", max_seq));
                self.logger
                    .error("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━".to_string());
                "No coincide el tag de autenticación".to_string()
            })?;

        // Reemplazar payload con texto plano
        *payload = plaintext;

        self.update_roc(ssrc, seq);

        Ok(())
    }

    // =====================================================
    // ===================== HELPERS =======================
    // =====================================================

    fn compute_nonce(&self, salt: &[u8], ssrc: u32, index: u64) -> [u8; 12] {
        let mut nonce = [0u8; 12];

        // Salt (12 bytes) -> Base del Nonce
        nonce.copy_from_slice(salt);

        // XOR con SSRC y Index según RFC 7714 (AEAD_AES_GCM)
        // Nonce = Salt XOR (0x0000 || SSRC || index)

        let ssrc_bytes = ssrc.to_be_bytes();
        for i in 0..4 {
            nonce[2 + i] ^= ssrc_bytes[i];
        }

        let index_bytes = index.to_be_bytes();
        for i in 0..6 {
            nonce[6 + i] ^= index_bytes[2 + i];
        }

        nonce
    }

    fn estimate_roc(&self, ssrc: u32, seq: u16) -> u32 {
        let roc = match self.remote_rocs.get(&ssrc) {
            Some(r) => *r,
            None => 0,
        };
        let max_seq = match self.remote_max_seq.get(&ssrc) {
            Some(s) => *s,
            None => 0,
        };

        if max_seq < 32768 {
            if seq > 32768 + max_seq && roc > 0 {
                return roc - 1;
            }
        } else if seq < max_seq - 32768 {
            return roc + 1;
        }

        roc
    }

    fn update_roc(&mut self, ssrc: u32, seq: u16) {
        let roc = match self.remote_rocs.get(&ssrc) {
            Some(r) => *r,
            None => 0,
        };
        let max_seq = match self.remote_max_seq.get(&ssrc) {
            Some(s) => *s,
            None => 0,
        };

        if max_seq > 32768 && seq < max_seq - 32768 {
            self.remote_rocs.insert(ssrc, roc + 1);
        }

        if seq > max_seq || (max_seq > 60000 && seq < 1000) {
            self.remote_max_seq.insert(ssrc, seq);
        }
    }

    // ✅ NUEVO: Establecer ROC manualmente para un SSRC específico (recepción)
    pub fn set_roc(&mut self, ssrc: u32, roc: u32) {
        self.remote_rocs.insert(ssrc, roc);
        self.logger.info(format!(
            "[SRTP] ROC remoto actualizado: SSRC={} ROC={}",
            ssrc, roc
        ));
    }

    // ✅ NUEVO: Obtener ROC actual de un SSRC
    pub fn get_roc(&self, ssrc: u32) -> u32 {
        match self.remote_rocs.get(&ssrc) {
            Some(r) => *r,
            None => 0,
        }
    }

    // ✅ NUEVO: Forzar incremento de ROC (para recovery)
    pub fn increment_roc(&mut self, ssrc: u32) -> u32 {
        let current_roc = self.get_roc(ssrc);
        let new_roc = current_roc.wrapping_add(1);
        self.set_roc(ssrc, new_roc);
        new_roc
    }

    // ✅ NUEVO: Reset de estado SRTP para un SSRC (útil en renegociación)
    pub fn reset_ssrc(&mut self, ssrc: u32) {
        self.remote_rocs.remove(&ssrc);
        self.remote_max_seq.remove(&ssrc);
        self.logger
            .info(format!("[SRTP] Estado reseteado para SSRC={}", ssrc));
    }

    // ✅ NUEVO: Obtener información de debug
    pub fn debug_info(&self, ssrc: u32) -> String {
        let roc = self.get_roc(ssrc);
        let max_seq = match self.remote_max_seq.get(&ssrc) {
            Some(seq) => *seq,
            None => 0,
        };
        format!("SSRC={} ROC={} max_seq={}", ssrc, roc, max_seq)
    }
}

#[cfg(test)]
mod srtp_tests {
    use super::*;
    use crate::logger::Logger;

    #[test]
    fn test_srtp_protect_unprotect() {
        let local_key = vec![1; 32];
        let local_salt = vec![2; 14];
        let remote_key = vec![3; 32];
        let remote_salt = vec![4; 14];

        let logger = Logger::new("test_srtp", false).unwrap();

        let mut sender_ctx = SrtpContext::new(
            local_key.clone(),
            local_salt.clone(),
            remote_key.clone(),
            remote_salt.clone(),
            logger.clone(),
        )
        .unwrap();

        let mut receiver_ctx = SrtpContext::new(
            remote_key.clone(),
            remote_salt.clone(),
            local_key.clone(),
            local_salt.clone(),
            logger.clone(),
        )
        .unwrap();

        let header = [
            0x80, 0x60, 0x00, 0x64, 0x00, 0x00, 0x13, 0x88, 0x12, 0x34, 0x56, 0x78,
        ];

        let mut payload = vec![0xDE, 0xAD, 0xBE, 0xEF];

        sender_ctx.protect_rtp(&mut payload, &header).unwrap();

        assert_eq!(payload.len(), 4 + 16);

        receiver_ctx.unprotect_rtp(&mut payload, &header).unwrap();

        assert_eq!(payload, vec![0xDE, 0xAD, 0xBE, 0xEF]);
    }
}
