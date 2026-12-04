use std::{
    fs::File,
    io::{self, BufRead},
    net::IpAddr,
};

use crate::{
    client::sdp::sdp_struct::{IceCandidate, Sdp},
    errors::Error,
    logger::Logger,
};

pub fn parse_sdp_from_path(path: &str, logger: &Logger) -> Result<Sdp, Error> {
    let file = File::open(path)
        .map_err(|e| Error::CriticalIO(format!("No se pudo abrir '{}': {}", path, e)))?;

    let reader = io::BufReader::new(file);

    let mut sdp = Sdp::default();

    for (line_num, line_result) in reader.lines().enumerate() {
        let line = line_result
            .map_err(|e| Error::InvalidSdp(format!("Error en línea {}: {}", line_num + 1, e)))?;

        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Err(e) = parse_sdp_line(line, &mut sdp) {
            logger.error(format!(
                "[Advertencia] Línea {} ignorada por error: {}",
                line_num + 1,
                e
            ));
        }
    }

    if sdp.candidates.is_empty() {
        return Err(Error::InvalidSdp(format!(
            "No se encontraron candidatos válidos en '{}'",
            path
        )));
    }

    Ok(sdp)
}

pub fn parse_sdp_from_string(sdp_str: &str, logger: &Logger) -> Result<Sdp, Error> {
    let mut sdp = Sdp::default();

    for (line_num, line) in sdp_str.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Err(e) = parse_sdp_line(line, &mut sdp) {
            logger.error(format!(
                "[Advertencia] Línea {} ignorada por error: {}",
                line_num + 1,
                e
            ));
        }
    }

    if sdp.candidates.is_empty() {
        return Err(Error::InvalidSdp(
            "No se encontraron candidatos válidos".to_string(),
        ));
    }

    Ok(sdp)
}

fn parse_sdp_line(line: &str, sdp: &mut Sdp) -> Result<(), String> {
    if let Some((prefix, value)) = line.split_once('=') {
        match prefix {
            "v" => {
                sdp.version = value
                    .trim()
                    .parse()
                    .map_err(|e| format!("Versión inválida: {}", e))?;
            }

            "o" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                if parts.len() >= 6 {
                    sdp.origin_username = parts[0].to_string();
                    sdp.session_id = parts[1].to_string();
                    sdp.session_version = parts[2].to_string();
                    sdp.origin_ip = parts[5].to_string();
                } else {
                    return Err("Formato de origen inválido".to_string());
                }
            }

            "s" => sdp.session_name = value.to_string(),

            "t" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                if parts.len() >= 2 {
                    sdp.start_time = parts[0].to_string();
                    sdp.stop_time = parts[1].to_string();
                }
            }

            "m" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                if parts.len() >= 4 {
                    let port = parts[1]
                        .parse()
                        .map_err(|e| format!("Puerto de media inválido: {}", e))?;
                    match parts[0] {
                        "video" => {
                            sdp.media_type = parts[0].to_string();
                            sdp.media_port = port;
                            sdp.media_proto = parts[2].to_string();
                            sdp.media_fmt = parts[3].to_string();
                        }
                        "audio" => {
                            sdp.audio_port = port;
                            sdp.audio_proto = parts[2].to_string();
                            sdp.audio_fmt = parts[3].to_string();
                        }
                        "application" => {
                            sdp.sctp_port = port;
                            sdp.sctp_proto = parts[2].to_string();
                            sdp.sctp_fmt = parts[3].to_string();
                        }
                        _ => {
                            sdp.media_type = parts[0].to_string();
                            sdp.media_port = port;
                            sdp.media_proto = parts[2].to_string();
                            sdp.media_fmt = parts[3].to_string();
                        }
                    }
                }
            }

            "c" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                if parts.len() >= 3 {
                    sdp.connection_address = parts[2].to_string();
                }
            }

            "a" => {
                parse_ice_sdp(value, sdp)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_ice_sdp(value: &str, sdp: &mut Sdp) -> Result<(), String> {
    match value {
        v if v.starts_with("fingerprint:") => {
            let raw = v.trim_start_matches("fingerprint:").trim();
            let mut parts = raw.split_whitespace();
            let _algo = parts.next();
            if let Some(fp) = parts.next() {
                sdp.fingerprint = fp.to_string();
            }
        }

        v if v.starts_with("ice-ufrag:") => {
            sdp.ice_ufrag = v.trim_start_matches("ice-ufrag:").to_string();
        }
        v if v.starts_with("ice-pwd:") => {
            sdp.ice_pwd = v.trim_start_matches("ice-pwd:").to_string();
        }
        v if v.starts_with("ice-options:") => {
            sdp.ice_options = v
                .trim_start_matches("ice-options:")
                .split_whitespace()
                .map(|s| s.to_string())
                .collect();
        }
        v if v.starts_with("candidate:") => {
            let cand_str = v.trim_start_matches("candidate:");
            let candidate = parse_candidate(cand_str)
                .map_err(|e| format!("Error parseando candidato: {}", e))?;
            sdp.candidates.push(candidate);
        }
        _ => {}
    }

    Ok(())
}

fn parse_candidate(value: &str) -> Result<IceCandidate, String> {
    let parts: Vec<&str> = value.split_whitespace().collect();

    if parts.len() < 8 {
        return Err(format!(
            "Formato inválido: se esperaban 8+ campos, se encontraron {}",
            parts.len()
        ));
    }

    let address: IpAddr = parts[4]
        .parse()
        .map_err(|_| format!("IP inválida: '{}'", parts[4]))?;

    let port: u16 = parts[5]
        .parse()
        .map_err(|_| format!("Puerto inválido: '{}'", parts[5]))?;

    let component_id: u32 = parts[1]
        .parse()
        .map_err(|_| format!("Component ID inválido: '{}'", parts[1]))?;

    let priority: u64 = parts[3]
        .parse()
        .map_err(|_| format!("Prioridad inválida: '{}'", parts[3]))?;

    let typ = parts[7].to_string();

    let mut related_address = None;
    let mut related_port = None;

    let mut i = 8;
    while i + 1 < parts.len() {
        match parts[i] {
            "raddr" => {
                related_address = Some(
                    parts[i + 1]
                        .parse()
                        .map_err(|_| format!("raddr inválido: '{}'", parts[i + 1]))?,
                );
            }
            "rport" => {
                related_port = Some(
                    parts[i + 1]
                        .parse()
                        .map_err(|_| format!("rport inválido: '{}'", parts[i + 1]))?,
                );
            }
            _ => {}
        }
        i += 2;
    }

    Ok(IceCandidate {
        foundation: parts[0].to_string(),
        component_id,
        transport: parts[2].to_string(),
        priority,
        address,
        port,
        typ,
        related_address,
        related_port,
    })
}

#[cfg(test)]
mod sdp_parser_tests {
    use crate::logger::Logger;

    use super::*;

    fn create_valid_sdp_string() -> String {
        "v=0\n\
         o=alice 123456 1 IN IP4 192.168.1.1\n\
         s=Test Session\n\
         t=0 0\n\
         m=application 5000 UDP/DTLS/SCTP webrtc-datachannel\n\
         m=video 5000 RTP/SAVP 96\n\
         m=audio 5000 RTP/SAVP 111\n\
         c=IN IP4 192.168.1.1\n\
         a=ice-ufrag:user_alice\n\
         a=ice-pwd:password123\n\
         a=ice-options:trickle\n\
         a=candidate:1 1 UDP 2130706431 192.168.1.1 5000 typ host\n"
            .to_string()
    }

    #[test]
    fn test_parse_sdp_from_string_valid() {
        let sdp_str = create_valid_sdp_string();
        let logger = Logger::new("test_parser", true).expect("Fallo crear logger test");

        let result = parse_sdp_from_string(&sdp_str, &logger);

        assert!(result.is_ok());
        let sdp = result.unwrap();
        assert_eq!(sdp.version, 0);
        assert_eq!(sdp.origin_username, "alice");
        assert_eq!(sdp.candidates.len(), 1);
    }

    #[test]
    fn test_parse_sdp_from_string_no_candidates() {
        let sdp_str = "v=0\n\
                       o=alice 123 1 IN IP4 192.168.1.1\n\
                       s=Test\n\
                       t=0 0\n\
                       m=application 5000 UDP 0\n\
                       c=IN IP4 192.168.1.1\n";
        let logger = Logger::new("test_parser_err", true).expect("Fallo crear logger test");

        let result = parse_sdp_from_string(sdp_str, &logger);
        assert!(result.is_err());
    }

    ///Prueba de un string de candidato ICE válido
    #[test]
    fn test_parse_candidate_valid() {
        let candidate_str = "1 1 UDP 2130706431 192.168.1.1 5000 typ host";
        let result = parse_candidate(candidate_str);

        assert!(result.is_ok());
        let candidate = result.unwrap();
        assert_eq!(candidate.foundation, "1");
        assert_eq!(candidate.component_id, 1);
        assert_eq!(candidate.transport, "UDP");
        assert_eq!(candidate.priority, 2130706431);
        assert_eq!(candidate.address.to_string(), "192.168.1.1");
        assert_eq!(candidate.port, 5000);
        assert_eq!(candidate.typ, "host");
    }

    ///Prueba de candidato con formato inválido (pocos campos)
    #[test]
    fn test_parse_candidate_invalid_format() {
        let candidate_str = "1 1 UDP";
        let result = parse_candidate(candidate_str);
        assert!(result.is_err());
    }

    ///Prueba de candidato con IP inválida
    #[test]
    fn test_parse_candidate_invalid_ip() {
        let candidate_str = "1 1 UDP 2130706431 999.999.999.999 5000 typ host";
        let result = parse_candidate(candidate_str);
        assert!(result.is_err());
    }

    ///Prueba de candidato con puerto inválido
    #[test]
    fn test_parse_candidate_invalid_port() {
        let candidate_str = "1 1 UDP 2130706431 192.168.1.1 99999 typ host";
        let result = parse_candidate(candidate_str);
        assert!(result.is_err());
    }

    ///Prueba de candidato con ID de componente inválido
    #[test]
    fn test_parse_candidate_invalid_component_id() {
        let candidate_str = "1 invalid UDP 2130706431 192.168.1.1 5000 typ host";
        let result = parse_candidate(candidate_str);
        assert!(result.is_err());
    }

    ///Prueba de candidato con prioridad inválida
    #[test]
    fn test_parse_candidate_invalid_priority() {
        let candidate_str = "1 1 UDP invalid 192.168.1.1 5000 typ host";
        let result = parse_candidate(candidate_str);
        assert!(result.is_err());
    }

    ///Prueba del parseo de la línea "v=0"
    #[test]
    fn test_parse_sdp_line_version() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line("v=0", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.version, 0);
    }

    ///Prueba del parseo de la línea "o=..."
    #[test]
    fn test_parse_sdp_line_origin() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line("o=alice 123 1 IN IP4 192.168.1.1", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.origin_username, "alice");
        assert_eq!(sdp.session_id, "123");
    }

    ///Prueba del nombre de sesión
    #[test]
    fn test_parse_sdp_line_session_name() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line("s=My Session", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.session_name, "My Session");
    }

    ///Prueba del tiempo de inicio y fin
    #[test]
    fn test_parse_sdp_line_timing() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line("t=0 0", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.start_time, "0");
        assert_eq!(sdp.stop_time, "0");
    }

    ///Prueba de la línea de medios
    #[test]
    fn test_parse_sdp_line_media() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line(
            "m=application 5000 UDP/DTLS/SCTP webrtc-datachannel",
            &mut sdp,
        );

        assert!(result.is_ok());
        assert_eq!(sdp.sctp_port, 5000);
        assert_eq!(sdp.sctp_proto, "UDP/DTLS/SCTP");
        assert_eq!(sdp.sctp_fmt, "webrtc-datachannel");
    }

    ///Prueba de la línea de conexión
    #[test]
    fn test_parse_sdp_line_connection() {
        let mut sdp = Sdp::default();
        let result = parse_sdp_line("c=IN IP4 192.168.1.1", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.connection_address, "192.168.1.1");
    }

    ///Prueba del atributo ice-ufrag
    #[test]
    fn test_parse_ice_sdp_ufrag() {
        let mut sdp = Sdp::default();
        let result = parse_ice_sdp("ice-ufrag:user123", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.ice_ufrag, "user123");
    }

    ///Prueba del atributo ice-pwd
    #[test]
    fn test_parse_ice_sdp_pwd() {
        let mut sdp = Sdp::default();
        let result = parse_ice_sdp("ice-pwd:password456", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.ice_pwd, "password456");
    }

    ///Prueba de múltiples opciones ICE
    #[test]
    fn test_parse_ice_sdp_options() {
        let mut sdp = Sdp::default();
        let result = parse_ice_sdp("ice-options:trickle renomination", &mut sdp);

        assert!(result.is_ok());
        assert_eq!(sdp.ice_options.len(), 2);
        assert_eq!(sdp.ice_options[0], "trickle");
        assert_eq!(sdp.ice_options[1], "renomination");
    }
    ///Prueba de parseo SDP con múltiples candidatos
    #[test]
    fn test_parse_sdp_with_multiple_candidates() {
        let sdp_str = "v=0\n\
                       o=alice 123 1 IN IP4 192.168.1.1\n\
                       s=Test\n\
                       t=0 0\n\
                       m=application 5000 UDP 0\n\
                       c=IN IP4 192.168.1.1\n\
                       a=ice-ufrag:user_alice\n\
                       a=ice-pwd:password123\n\
                       a=candidate:1 1 UDP 2130706431 192.168.1.1 5000 typ host\n\
                       a=candidate:2 1 UDP 2130706430 192.168.1.2 5001 typ host\n";

        let logger = Logger::new("test_parser_mult", false).unwrap();
        let sdp = parse_sdp_from_string(sdp_str, &logger).unwrap();
        assert_eq!(sdp.candidates.len(), 2);
        assert_eq!(sdp.candidates[0].port, 5000);
        assert_eq!(sdp.candidates[1].port, 5001);
    }

    ///Prueba parseo SDP con lineas vacias entre campos
    #[test]
    fn test_parse_sdp_with_empty_lines() {
        let sdp_str = "v=0\n\n\
                       o=alice 123 1 IN IP4 192.168.1.1\n\n\
                       s=Test\n\
                       t=0 0\n\
                       m=application 5000 UDP 0\n\
                       c=IN IP4 192.168.1.1\n\
                       a=ice-ufrag:user_alice\n\
                       a=ice-pwd:password123\n\
                       a=candidate:1 1 UDP 2130706431 192.168.1.1 5000 typ host\n";

        let logger = Logger::new("test_parser_empty", false).unwrap();
        let result = parse_sdp_from_string(sdp_str, &logger);
        assert!(result.is_ok());
    }
}
