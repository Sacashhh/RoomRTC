use crate::server::protocol::ServerMessage;
use crate::{client::server_client::ServerClient, logger::Logger};
use std::sync::{
    mpsc::{channel, Receiver},
    Arc, Mutex,
};
use std::thread;

pub fn spawn_server_listener(
    server_client: Arc<Mutex<Option<ServerClient>>>,
    logger: Logger,
) -> Receiver<ServerMessage> {
    let (tx, rx) = channel();

    thread::spawn(move || {
        logger.info("[Listener] Thread iniciado".to_string());

        {
            let mut client_guard = match server_client.lock() {
                Ok(guard) => guard,
                Err(_) => {
                    logger.error("[Listener] Error obteniendo lock inicial".to_string());
                    return;
                }
            };

            if let Some(ref mut client) = *client_guard {
                if let Err(e) = client.get_user_list() {
                    logger.error(format!("[Listener] Error solicitando lista inicial: {}", e));
                }
            }
        }

        let mut empty_count: u32 = 0;

        loop {
            let message_result = {
                let mut client_guard = match server_client.lock() {
                    Ok(guard) => guard,
                    Err(_) => {
                        logger.error("[Listener] Error obteniendo lock del cliente".to_string());
                        thread::sleep(std::time::Duration::from_millis(100));
                        continue;
                    }
                };

                if let Some(ref mut client) = *client_guard {
                    client.try_receive_message()
                } else {
                    break;
                }
            };

            match message_result {
                Ok(Some(message)) => {
                    empty_count = 0;
                    if tx.send(message).is_err() {
                        logger.info("[Listener] Receiver cerrado, finalizando thread".to_string());
                        break;
                    }
                }
                Ok(None) => {
                    empty_count += 1;
                    if empty_count == 600 {
                        logger.error("[Listener] 600 iteraciones sin mensajes (~30s), posible conexión muerta".to_string());
                    }
                    thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    empty_count = 0;
                    logger.error(format!("[Listener] Error recibiendo mensaje: {}", e));
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }

        logger.info("[Listener] Thread finalizado".to_string());
    });

    rx
}

#[cfg(test)]
mod server_listener_tests {
    use super::*;
    use crate::server::tls_config::create_tls_acceptor;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn spawn_interactive_dummy_server() -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = format!("127.0.0.1:{}", port);

        let logger = Logger::new("dummy_server", false).unwrap();
        let acceptor = create_tls_acceptor("certs/cert.pem", "certs/key.pem", &logger).unwrap();

        let handle = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                if let Ok(mut tls_stream) = acceptor.accept(stream) {
                    let mut len_buf = [0u8; 4];
                    if tls_stream.read_exact(&mut len_buf).is_ok() {
                        let len = u32::from_be_bytes(len_buf) as usize;
                        let mut msg_buf = vec![0u8; len];
                        if tls_stream.read_exact(&mut msg_buf).is_ok() {
                            let msg = ServerMessage::UserListResponse { users: vec![] };
                            let data = msg.to_bytes();
                            let msg_len = data.len() as u32;
                            let _ = tls_stream.write_all(&msg_len.to_be_bytes());
                            let _ = tls_stream.write_all(&data);
                            let _ = tls_stream.flush();
                        }
                    }

                    thread::sleep(std::time::Duration::from_millis(100));
                    let incoming = ServerMessage::CallRequest {
                        from: "alice".to_string(),
                        sdp: "123".to_string(),
                    };
                    let data2 = incoming.to_bytes();
                    let len2 = data2.len() as u32;
                    let _ = tls_stream.write_all(&len2.to_be_bytes());
                    let _ = tls_stream.write_all(&data2);
                    let _ = tls_stream.flush();

                    thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        });

        (addr, handle)
    }

    #[test]
    fn test_server_listener() {
        let (addr, server_handle) = spawn_interactive_dummy_server();
        let logger = Logger::new("test_client", false).unwrap();

        let client = ServerClient::connect(&addr, logger.clone()).unwrap();
        let client_arc = Arc::new(Mutex::new(Some(client)));

        let rx = spawn_server_listener(client_arc.clone(), logger);

        let msg = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        match msg {
            ServerMessage::CallRequest { from, .. } => {
                assert_eq!(from, "alice");
            }
            _ => panic!("Expected CallRequest message"),
        }

        {
            let mut guard = client_arc.lock().unwrap();
            *guard = None;
        }

        server_handle.join().unwrap();
    }
}
