use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use native_tls::{TlsAcceptor, TlsStream};

use crate::server::storage;
use crate::server::tls_config;
use crate::sync_utils::secure_lock;
use crate::{
    logger::Logger,
    server::protocol::{ServerMessage, UserInfo, UserStatus},
};

struct ServerContext<'a> {
    users: &'a Arc<Mutex<HashMap<String, UserInfo>>>,
    connections: &'a Arc<Mutex<HashMap<String, Sender<ServerMessage>>>>,
    current_user: &'a mut Option<String>,
    peer_addr: &'a std::net::SocketAddr,
    stream: &'a Sender<ServerMessage>,
    logger: &'a Logger,
    max_users: usize,
}

pub struct Server {
    users: Arc<Mutex<HashMap<String, UserInfo>>>,
    connections: Arc<Mutex<HashMap<String, Sender<ServerMessage>>>>,
    listener: TcpListener,
    tls_acceptor: Arc<TlsAcceptor>,
    logger: Logger,
    max_users: usize,
}

impl Server {
    pub fn new(addr: &str, max_users: usize, logger: Logger) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        // logger.info(format!("[Servidor] Escuchando en {}", addr));
        logger.info(format!(
            "[Config] Límite de usuarios simultáneos: {}",
            max_users
        ));

        let tls_acceptor =
            tls_config::create_tls_acceptor("certs/cert.pem", "certs/key.pem", &logger)
                .map_err(|e| std::io::Error::other(e.to_string()))?;

        logger.info("[Servidor] TLS habilitado".to_string());

        Ok(Server {
            users: Arc::new(Mutex::new(HashMap::new())),
            connections: Arc::new(Mutex::new(HashMap::new())),
            listener,
            tls_acceptor: Arc::new(tls_acceptor),
            logger,
            max_users,
        })
    }

    pub fn start(&self) -> std::io::Result<()> {
        for stream in self.listener.incoming() {
            match stream {
                Ok(tcp_stream) => {
                    let users = self.users.clone();
                    let connections = self.connections.clone();
                    let acceptor = self.tls_acceptor.clone();
                    let logger_clone = self.logger.clone();
                    let max_users = self.max_users;

                    thread::spawn(move || match acceptor.accept(tcp_stream) {
                        Ok(tls_stream) => {
                            if let Err(e) = handle_client(
                                tls_stream,
                                users,
                                connections,
                                logger_clone.clone(),
                                max_users,
                            ) {
                                logger_clone
                                    .error(format!("[Servidor] Error manejando cliente: {}", e));
                            }
                        }
                        Err(e) => {
                            logger_clone.error(format!("[Servidor] Error en handshake TLS: {}", e));
                        }
                    });
                }
                Err(e) => {
                    self.logger
                        .error(format!("[Servidor] Error aceptando conexión: {}", e));
                }
            }
        }
        Ok(())
    }
}

fn handle_client(
    mut stream: TlsStream<TcpStream>,
    users: Arc<Mutex<HashMap<String, UserInfo>>>,
    connections: Arc<Mutex<HashMap<String, Sender<ServerMessage>>>>,
    logger: Logger,
    max_users: usize,
) -> std::io::Result<()> {
    let peer_addr = stream.get_ref().peer_addr()?;
    logger.info(format!("[Servidor] Nueva conexión desde: {}", peer_addr));

    let (tx, rx) = channel::<ServerMessage>();

    if let Err(e) = stream.get_ref().set_nonblocking(true) {
        logger.error(format!("[Servidor] Error setting non-blocking: {}", e));
        return Ok(());
    }

    let mut buffer = Vec::new();
    let mut temp_buf = [0u8; 2048];
    let mut current_user: Option<String> = None;

    loop {
        match stream.read(&mut temp_buf) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&temp_buf[..n]);

                loop {
                    if buffer.len() < 4 {
                        break;
                    }

                    let len_bytes = [buffer[0], buffer[1], buffer[2], buffer[3]];
                    let len = u32::from_be_bytes(len_bytes) as usize;

                    if buffer.len() < 4 + len {
                        break;
                    }

                    let msg_data = buffer[4..4 + len].to_vec();
                    buffer.drain(0..4 + len);

                    match ServerMessage::from_bytes(&msg_data) {
                        Ok(message) => {
                            let mut ctx = ServerContext {
                                users: &users,
                                connections: &connections,
                                current_user: &mut current_user,
                                peer_addr: &peer_addr,
                                stream: &tx,
                                logger: &logger,
                                max_users,
                            };
                            let response = process_message(message, &mut ctx);

                            if let Some(resp) = response {
                                if send_message(&mut stream, &resp, &logger).is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        Err(e) => {
                            logger.error(format!("[Servidor] Error deserializando: {}", e));
                        }
                    }
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => {
                logger.error(format!("[Servidor] Error leyendo: {}", e));
                break;
            }
        }

        while let Ok(msg) = rx.try_recv() {
            if send_message(&mut stream, &msg, &logger).is_err() {
                return Ok(());
            }
        }

        thread::sleep(Duration::from_millis(5));
    }

    if let Some(username) = current_user {
        logger.info(format!("[Servidor] Usuario '{}' desconectado", username));

        {
            let mut users_guard = secure_lock(&users);
            users_guard.remove(&username);
        }

        {
            let mut conn_guard = secure_lock(&connections);
            conn_guard.remove(&username);
        }

        broadcast_user_list(&users, &connections, &logger);
    }

    Ok(())
}

fn process_message(message: ServerMessage, ctx: &mut ServerContext) -> Option<ServerMessage> {
    match message {
        ServerMessage::Register { username, password } => {
            if storage::check_credentials_exist(&username) {
                return Some(ServerMessage::Error {
                    message: "El usuario ya existe".to_string(),
                });
            }

            match storage::save_credentials(&username, &password) {
                Ok(_) => {
                    ctx.logger
                        .info(format!("[Servidor] Nuevo usuario registrado: {}", username));
                    broadcast_user_list(ctx.users, ctx.connections, ctx.logger);
                    Some(ServerMessage::Success {
                        message: "Registro exitoso".to_string(),
                    })
                }
                Err(e) => Some(ServerMessage::Error {
                    message: format!("Error interno: {}", e),
                }),
            }
        }

        ServerMessage::Login {
            username,
            password,
            sdp,
        } => {
            if storage::validate_credentials(&username, &password) {
                let active_count = {
                    let conn_guard = secure_lock(ctx.connections);
                    conn_guard.len()
                };

                if active_count >= ctx.max_users {
                    ctx.logger.info(format!(
                        "[Login Denegado] Servidor lleno ({}/{})",
                        active_count, ctx.max_users
                    ));
                    return Some(ServerMessage::Error {
                        message: "El servidor está lleno, intente más tarde".to_string(),
                    });
                }

                let mut users_guard = secure_lock(ctx.users);

                if users_guard.contains_key(&username) {
                    return Some(ServerMessage::Error {
                        message: "Sesión ya activa".to_string(),
                    });
                }

                users_guard.insert(
                    username.clone(),
                    UserInfo {
                        username: username.clone(),
                        status: UserStatus::Available,
                        sdp: Some(sdp),
                        stream: Some(ctx.peer_addr.to_string()),
                    },
                );
                drop(users_guard);

                *ctx.current_user = Some(username.clone());

                let mut conn_guard = secure_lock(ctx.connections);
                conn_guard.insert(username.clone(), ctx.stream.clone());
                drop(conn_guard);

                ctx.logger.info(format!(
                    "[Servidor] Login exitoso: {} ({}/{} usuarios)",
                    username,
                    active_count + 1,
                    ctx.max_users
                ));

                broadcast_user_list(ctx.users, ctx.connections, ctx.logger);

                Some(ServerMessage::Success {
                    message: "Login exitoso".to_string(),
                })
            } else {
                Some(ServerMessage::Error {
                    message: "Credenciales inválidas".to_string(),
                })
            }
        }

        ServerMessage::UpdateStatus { username, status } => {
            let mut users_guard = secure_lock(ctx.users);
            if let Some(user) = users_guard.get_mut(&username) {
                user.status = status;
                drop(users_guard);

                broadcast_user_list(ctx.users, ctx.connections, ctx.logger);

                Some(ServerMessage::Success {
                    message: "Estado actualizado".to_string(),
                })
            } else {
                Some(ServerMessage::Error {
                    message: "Usuario no logueado".to_string(),
                })
            }
        }

        ServerMessage::GetUserList => {
            let list = build_full_user_list(ctx.users);
            Some(ServerMessage::UserListResponse { users: list })
        }

        ServerMessage::RequestCall { from, to } => {
            let mut users_guard = secure_lock(ctx.users);

            let can_call = if let Some(target_user) = users_guard.get(&to) {
                matches!(target_user.status, UserStatus::Available)
            } else {
                false
            };

            if can_call {
                if let Some(caller) = users_guard.get(&from) {
                    let caller_sdp = match caller.sdp.clone() {
                        Some(sdp) => sdp,
                        None => "".to_string(),
                    };

                    if let Some(u) = users_guard.get_mut(&from) {
                        u.status = UserStatus::Busy;
                    }
                    if let Some(u) = users_guard.get_mut(&to) {
                        u.status = UserStatus::Busy;
                    }

                    drop(users_guard);

                    let conn_guard = secure_lock(ctx.connections);
                    if let Some(target_sender) = conn_guard.get(&to) {
                        let notification = ServerMessage::CallRequest {
                            from: from.clone(),
                            sdp: caller_sdp,
                        };
                        if let Err(e) = target_sender.send(notification) {
                            ctx.logger.error(format!(
                                "[Servidor] Error notificando llamada a {}: {}",
                                to, e
                            ));
                        }
                    }
                    drop(conn_guard);

                    broadcast_user_list(ctx.users, ctx.connections, ctx.logger);

                    Some(ServerMessage::Success {
                        message: format!("Llamando a {}", to),
                    })
                } else {
                    Some(ServerMessage::Error {
                        message: "Error interno".to_string(),
                    })
                }
            } else if users_guard.contains_key(&to) {
                Some(ServerMessage::Error {
                    message: "Usuario ocupado".to_string(),
                })
            } else {
                Some(ServerMessage::Error {
                    message: "Usuario no disponible".to_string(),
                })
            }
        }

        ServerMessage::AcceptCall { from, to, sdp } => {
            let conn_guard = secure_lock(ctx.connections);
            if let Some(caller_sender) = conn_guard.get(&from) {
                let notification = ServerMessage::CallAccepted {
                    from: to.clone(),
                    sdp,
                };
                if let Err(e) = caller_sender.send(notification) {
                    ctx.logger.error(format!(
                        "[Servidor] Error notificando aceptación a {}: {}",
                        from, e
                    ));
                }
            }
            Some(ServerMessage::Success {
                message: "Llamada aceptada".to_string(),
            })
        }

        ServerMessage::RejectCall { from, to } => {
            let mut users_guard = secure_lock(ctx.users);
            if let Some(u) = users_guard.get_mut(&from) {
                u.status = UserStatus::Available;
            }
            if let Some(u) = users_guard.get_mut(&to) {
                u.status = UserStatus::Available;
            }
            drop(users_guard);

            let conn_guard = secure_lock(ctx.connections);
            if let Some(caller_sender) = conn_guard.get(&from) {
                if let Err(e) = caller_sender.send(ServerMessage::CallRejected { from: to.clone() })
                {
                    ctx.logger.error(format!(
                        "[Servidor] Error notificando rechazo a {}: {}",
                        from, e
                    ));
                }
            }
            drop(conn_guard);

            broadcast_user_list(ctx.users, ctx.connections, ctx.logger);

            Some(ServerMessage::Success {
                message: "Llamada rechazada".to_string(),
            })
        }

        ServerMessage::EndCall {
            username,
            other_user,
        } => {
            let mut users_guard = secure_lock(ctx.users);
            if let Some(user) = users_guard.get_mut(&username) {
                user.status = UserStatus::Available;
            }
            if let Some(user) = users_guard.get_mut(&other_user) {
                user.status = UserStatus::Available;
            }
            drop(users_guard);

            let conn_guard = secure_lock(ctx.connections);
            if let Some(other_sender) = conn_guard.get(&other_user) {
                if let Err(e) = other_sender.send(ServerMessage::CallEnded {
                    from: username.clone(),
                }) {
                    ctx.logger.error(format!(
                        "[Servidor] Error notificando fin de llamada a {}: {}",
                        other_user, e
                    ));
                }
            }
            drop(conn_guard);

            broadcast_user_list(ctx.users, ctx.connections, ctx.logger);

            Some(ServerMessage::Success {
                message: "Llamada finalizada".to_string(),
            })
        }

        ServerMessage::Disconnect { .. } => {
            *ctx.current_user = None;
            Some(ServerMessage::Success {
                message: "Desconectado".to_string(),
            })
        }

        _ => Some(ServerMessage::Error {
            message: "Mensaje no soportado".to_string(),
        }),
    }
}

fn build_full_user_list(
    users: &Arc<Mutex<HashMap<String, UserInfo>>>,
) -> Vec<(String, UserStatus)> {
    let all_usernames = storage::get_all_usernames();
    let users_guard = secure_lock(users);

    let mut final_list = Vec::new();

    for u_name in all_usernames {
        let status = if let Some(info) = users_guard.get(&u_name) {
            info.status
        } else {
            UserStatus::Offline
        };
        final_list.push((u_name, status));
    }
    final_list
}

fn broadcast_user_list(
    users: &Arc<Mutex<HashMap<String, UserInfo>>>,
    connections: &Arc<Mutex<HashMap<String, Sender<ServerMessage>>>>,
    logger: &Logger,
) {
    {
        let conn_guard = secure_lock(connections);
        if conn_guard.is_empty() {
            return;
        }
    }

    let list = build_full_user_list(users);
    let message = ServerMessage::UserListResponse { users: list };

    let conn_guard = secure_lock(connections);

    if !conn_guard.is_empty() {
        for (username, sender) in conn_guard.iter() {
            if sender.send(message.clone()).is_err() {
                logger.error(format!(
                    "[Broadcast] Error enviando actualización a {}",
                    username
                ));
            }
        }
        logger.info(format!(
            "[Servidor] Broadcast enviado a {} clientes",
            conn_guard.len()
        ));
    }
}

fn send_message(
    stream: &mut TlsStream<TcpStream>,
    message: &ServerMessage,
    logger: &Logger,
) -> std::io::Result<()> {
    let data = message.to_bytes();
    let len = u32::try_from(data.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "Mensaje muy grande"))?;

    logger.info(format!(
        "[TLS-ENCRYPT][Servidor] Enviando mensaje ENCRIPTADO de {} bytes",
        data.len()
    ));

    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(&data)?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::mpsc::channel;

    fn setup_context<'a>(
        users: &'a Arc<Mutex<HashMap<String, UserInfo>>>,
        connections: &'a Arc<Mutex<HashMap<String, Sender<ServerMessage>>>>,
        current_user: &'a mut Option<String>,
        peer_addr: &'a SocketAddr,
        stream: &'a Sender<ServerMessage>,
        logger: &'a Logger,
    ) -> ServerContext<'a> {
        ServerContext {
            users,
            connections,
            current_user,
            peer_addr,
            stream,
            logger,
            max_users: 10,
        }
    }

    #[test]
    fn test_process_message_get_user_list() {
        let users = Arc::new(Mutex::new(HashMap::new()));
        let connections = Arc::new(Mutex::new(HashMap::new()));
        let mut current_user = None;
        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8080);
        let (tx, _rx) = channel();
        let logger = Logger::new("test_get_user_list", false).unwrap();

        let mut ctx = setup_context(
            &users,
            &connections,
            &mut current_user,
            &peer_addr,
            &tx,
            &logger,
        );
        let response = process_message(ServerMessage::GetUserList, &mut ctx);

        assert!(matches!(
            response,
            Some(ServerMessage::UserListResponse { .. })
        ));
    }

    #[test]
    fn test_process_message_update_status_not_logged_in() {
        let users = Arc::new(Mutex::new(HashMap::new()));
        let connections = Arc::new(Mutex::new(HashMap::new()));
        let mut current_user = None;
        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8080);
        let (tx, _rx) = channel();
        let logger = Logger::new("test_update_status", false).unwrap();

        let mut ctx = setup_context(
            &users,
            &connections,
            &mut current_user,
            &peer_addr,
            &tx,
            &logger,
        );

        let msg = ServerMessage::UpdateStatus {
            username: "alice".to_string(),
            status: UserStatus::Busy,
        };

        let response = process_message(msg, &mut ctx);

        if let Some(ServerMessage::Error { message }) = response {
            assert_eq!(message, "Usuario no logueado");
        } else {
            panic!("Expected error");
        }
    }

    #[test]
    fn test_process_message_update_status_logged_in() {
        let users = Arc::new(Mutex::new(HashMap::new()));
        {
            let mut u = users.lock().unwrap();
            u.insert(
                "alice".to_string(),
                UserInfo {
                    username: "alice".to_string(),
                    status: UserStatus::Available,
                    sdp: None,
                    stream: None,
                },
            );
        }
        let connections = Arc::new(Mutex::new(HashMap::new()));
        let mut current_user = Some("alice".to_string());
        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8080);
        let (tx, _rx) = channel();
        let logger = Logger::new("test_update_status_ok", false).unwrap();

        let mut ctx = setup_context(
            &users,
            &connections,
            &mut current_user,
            &peer_addr,
            &tx,
            &logger,
        );

        let msg = ServerMessage::UpdateStatus {
            username: "alice".to_string(),
            status: UserStatus::Busy,
        };

        let response = process_message(msg, &mut ctx);

        assert!(matches!(response, Some(ServerMessage::Success { .. })));

        let u = users.lock().unwrap();
        assert_eq!(u.get("alice").unwrap().status, UserStatus::Busy);
    }
}
