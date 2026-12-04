use std::io::{self};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UserStatus {
    Available = 0,
    Busy = 1,
    Offline = 2,
}

impl UserStatus {
    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(UserStatus::Available),
            1 => Some(UserStatus::Busy),
            2 => Some(UserStatus::Offline),
            _ => None,
        }
    }

    fn to_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone)]
pub struct UserInfo {
    pub username: String,
    pub status: UserStatus,
    pub sdp: Option<String>,
    pub stream: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ServerMessage {
    // Cliente -> Servidor
    Register {
        username: String,
        password: String,
    },
    Login {
        username: String,
        password: String,
        sdp: String,
    },
    UpdateStatus {
        username: String,
        status: UserStatus,
    },
    RequestCall {
        from: String,
        to: String,
    },
    AcceptCall {
        from: String,
        to: String,
        sdp: String,
    },
    RejectCall {
        from: String,
        to: String,
    },
    EndCall {
        username: String,
        other_user: String,
    },
    GetUserList,
    Disconnect {
        username: String,
    },

    // Servidor -> Cliente
    UserListResponse {
        users: Vec<(String, UserStatus)>,
    },
    CallRequest {
        from: String,
        sdp: String,
    },
    CallAccepted {
        from: String,
        sdp: String,
    },
    CallRejected {
        from: String,
    },
    CallEnded {
        from: String,
    },
    Error {
        message: String,
    },
    Success {
        message: String,
    },
}

// Códigos de mensaje (1 byte)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum MessageType {
    Register = 0x01,
    Login = 0x02,
    UpdateStatus = 0x03,
    RequestCall = 0x04,
    AcceptCall = 0x05,
    RejectCall = 0x06,
    EndCall = 0x07,
    GetUserList = 0x08,
    Disconnect = 0x09,

    UserListResponse = 0x10,
    CallRequest = 0x11,
    CallAccepted = 0x12,
    CallRejected = 0x13,
    CallEnded = 0x14,
    Error = 0x15,
    Success = 0x16,
}

impl MessageType {
    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0x01 => Some(MessageType::Register),
            0x02 => Some(MessageType::Login),
            0x03 => Some(MessageType::UpdateStatus),
            0x04 => Some(MessageType::RequestCall),
            0x05 => Some(MessageType::AcceptCall),
            0x06 => Some(MessageType::RejectCall),
            0x07 => Some(MessageType::EndCall),
            0x08 => Some(MessageType::GetUserList),
            0x09 => Some(MessageType::Disconnect),

            0x10 => Some(MessageType::UserListResponse),
            0x11 => Some(MessageType::CallRequest),
            0x12 => Some(MessageType::CallAccepted),
            0x13 => Some(MessageType::CallRejected),
            0x14 => Some(MessageType::CallEnded),
            0x15 => Some(MessageType::Error),
            0x16 => Some(MessageType::Success),

            _ => None,
        }
    }

    fn to_u8(self) -> u8 {
        self as u8
    }
}

impl ServerMessage {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buffer = Vec::new();

        match self {
            ServerMessage::Register { username, password } => {
                buffer.push(MessageType::Register.to_u8());
                write_string(&mut buffer, username);
                write_string(&mut buffer, password);
            }

            ServerMessage::Login {
                username,
                password,
                sdp,
            } => {
                buffer.push(MessageType::Login.to_u8());
                write_string(&mut buffer, username);
                write_string(&mut buffer, password);
                write_string(&mut buffer, sdp);
            }

            ServerMessage::UpdateStatus { username, status } => {
                buffer.push(MessageType::UpdateStatus.to_u8());
                write_string(&mut buffer, username);
                buffer.push(status.to_u8());
            }

            ServerMessage::RequestCall { from, to } => {
                buffer.push(MessageType::RequestCall.to_u8());
                write_string(&mut buffer, from);
                write_string(&mut buffer, to);
            }

            ServerMessage::AcceptCall { from, to, sdp } => {
                buffer.push(MessageType::AcceptCall.to_u8());
                write_string(&mut buffer, from);
                write_string(&mut buffer, to);
                write_string(&mut buffer, sdp);
            }

            ServerMessage::RejectCall { from, to } => {
                buffer.push(MessageType::RejectCall.to_u8());
                write_string(&mut buffer, from);
                write_string(&mut buffer, to);
            }

            ServerMessage::EndCall {
                username,
                other_user,
            } => {
                buffer.push(MessageType::EndCall.to_u8());
                write_string(&mut buffer, username);
                write_string(&mut buffer, other_user);
            }

            ServerMessage::GetUserList => {
                buffer.push(MessageType::GetUserList.to_u8());
            }

            ServerMessage::Disconnect { username } => {
                buffer.push(MessageType::Disconnect.to_u8());
                write_string(&mut buffer, username);
            }

            ServerMessage::UserListResponse { users } => {
                buffer.push(MessageType::UserListResponse.to_u8());
                let count: u16 = users.len().min(u16::MAX as usize) as u16;
                buffer.extend_from_slice(&count.to_be_bytes());
                for (username, status) in users {
                    write_string(&mut buffer, username);
                    buffer.push(status.to_u8());
                }
            }

            ServerMessage::CallRequest { from, sdp } => {
                buffer.push(MessageType::CallRequest.to_u8());
                write_string(&mut buffer, from);
                write_string(&mut buffer, sdp);
            }

            ServerMessage::CallAccepted { from, sdp } => {
                buffer.push(MessageType::CallAccepted.to_u8());
                write_string(&mut buffer, from);
                write_string(&mut buffer, sdp);
            }

            ServerMessage::CallRejected { from } => {
                buffer.push(MessageType::CallRejected.to_u8());
                write_string(&mut buffer, from);
            }

            ServerMessage::CallEnded { from } => {
                buffer.push(MessageType::CallEnded.to_u8());
                write_string(&mut buffer, from);
            }

            ServerMessage::Error { message } => {
                buffer.push(MessageType::Error.to_u8());
                write_string(&mut buffer, message);
            }

            ServerMessage::Success { message } => {
                buffer.push(MessageType::Success.to_u8());
                write_string(&mut buffer, message);
            }
        }

        buffer
    }

    pub fn from_bytes(data: &[u8]) -> io::Result<Self> {
        if data.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Empty message"));
        }

        let msg_type = MessageType::from_u8(data[0])
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Unknown message type"))?;

        let mut cursor = 1;

        match msg_type {
            MessageType::Register => {
                let username = read_string(data, &mut cursor)?;
                let password = read_string(data, &mut cursor)?;
                Ok(ServerMessage::Register { username, password })
            }

            MessageType::Login => {
                let username = read_string(data, &mut cursor)?;
                let password = read_string(data, &mut cursor)?;
                let sdp = read_string(data, &mut cursor)?;
                Ok(ServerMessage::Login {
                    username,
                    password,
                    sdp,
                })
            }

            MessageType::UpdateStatus => {
                let username = read_string(data, &mut cursor)?;
                let status_byte = *data
                    .get(cursor)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Missing status"))?;
                let status = UserStatus::from_u8(status_byte)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid status"))?;
                Ok(ServerMessage::UpdateStatus { username, status })
            }

            MessageType::RequestCall => {
                let from = read_string(data, &mut cursor)?;
                let to = read_string(data, &mut cursor)?;
                Ok(ServerMessage::RequestCall { from, to })
            }

            MessageType::AcceptCall => {
                let from = read_string(data, &mut cursor)?;
                let to = read_string(data, &mut cursor)?;
                let sdp = read_string(data, &mut cursor)?;
                Ok(ServerMessage::AcceptCall { from, to, sdp })
            }

            MessageType::RejectCall => {
                let from = read_string(data, &mut cursor)?;
                let to = read_string(data, &mut cursor)?;
                Ok(ServerMessage::RejectCall { from, to })
            }

            MessageType::GetUserList => Ok(ServerMessage::GetUserList),

            MessageType::EndCall => {
                let username = read_string(data, &mut cursor)?;
                let other_user = read_string(data, &mut cursor)?;
                Ok(ServerMessage::EndCall {
                    username,
                    other_user,
                })
            }

            MessageType::Disconnect => {
                let username = read_string(data, &mut cursor)?;
                Ok(ServerMessage::Disconnect { username })
            }

            MessageType::UserListResponse => {
                if cursor + 2 > data.len() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Missing user count",
                    ));
                }
                let count = u16::from_be_bytes([data[cursor], data[cursor + 1]]) as usize;
                cursor += 2;

                let mut users = Vec::with_capacity(count);
                for _ in 0..count {
                    let username = read_string(data, &mut cursor)?;
                    let status_byte = *data.get(cursor).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "Missing status")
                    })?;
                    cursor += 1;
                    let status = UserStatus::from_u8(status_byte).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "Invalid status")
                    })?;
                    users.push((username, status));
                }

                Ok(ServerMessage::UserListResponse { users })
            }

            MessageType::CallRequest => {
                let from = read_string(data, &mut cursor)?;
                let sdp = read_string(data, &mut cursor)?;
                Ok(ServerMessage::CallRequest { from, sdp })
            }

            MessageType::CallAccepted => {
                let from = read_string(data, &mut cursor)?;
                let sdp = read_string(data, &mut cursor)?;
                Ok(ServerMessage::CallAccepted { from, sdp })
            }

            MessageType::CallRejected => {
                let from = read_string(data, &mut cursor)?;
                Ok(ServerMessage::CallRejected { from })
            }

            MessageType::CallEnded => {
                let from = read_string(data, &mut cursor)?;
                Ok(ServerMessage::CallEnded { from })
            }

            MessageType::Error => {
                let message = read_string(data, &mut cursor)?;
                Ok(ServerMessage::Error { message })
            }

            MessageType::Success => {
                let message = read_string(data, &mut cursor)?;
                Ok(ServerMessage::Success { message })
            }
        }
    }
}

fn write_string(buffer: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len: u16 = bytes.len().min(u16::MAX as usize) as u16;
    buffer.extend_from_slice(&len.to_be_bytes());
    buffer.extend_from_slice(&bytes[..len as usize]);
}

fn read_string(data: &[u8], cursor: &mut usize) -> io::Result<String> {
    if *cursor + 2 > data.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Missing string length",
        ));
    }
    let len = u16::from_be_bytes([data[*cursor], data[*cursor + 1]]) as usize;
    *cursor += 2;

    if *cursor + len > data.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "String data truncated",
        ));
    }

    let string_data = &data[*cursor..*cursor + len];
    *cursor += len;

    String::from_utf8(string_data.to_vec())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8"))
}

// ===== Tests =====
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_user_status_conversion() {
        assert_eq!(UserStatus::Available.to_u8(), 0);
        assert_eq!(UserStatus::Busy.to_u8(), 1);
        assert_eq!(UserStatus::Offline.to_u8(), 2);

        assert_eq!(UserStatus::from_u8(0), Some(UserStatus::Available));
        assert_eq!(UserStatus::from_u8(1), Some(UserStatus::Busy));
        assert_eq!(UserStatus::from_u8(2), Some(UserStatus::Offline));
        assert_eq!(UserStatus::from_u8(99), None);
    }

    #[test]
    fn test_register_message_serialization() {
        let msg = ServerMessage::Register {
            username: "alice".to_string(),
            password: "supersecretpassword1".to_string(),
        };

        let bytes = msg.to_bytes();
        let decoded = ServerMessage::from_bytes(&bytes);

        if let Ok(ServerMessage::Register { username, password }) = decoded {
            assert_eq!(username, "alice");
            assert_eq!(password, "supersecretpassword1");
        } else {
            panic!("Wrong message type");
        }
    }

    #[test]
    fn test_user_list_response_serialization() {
        let users = vec![
            ("alice".to_string(), UserStatus::Available),
            ("bob".to_string(), UserStatus::Busy),
            ("charlie".to_string(), UserStatus::Offline),
        ];

        let msg = ServerMessage::UserListResponse {
            users: users.clone(),
        };

        let bytes = msg.to_bytes();
        let decoded = ServerMessage::from_bytes(&bytes);

        if let Ok(ServerMessage::UserListResponse {
            users: decoded_users,
        }) = decoded
        {
            assert_eq!(decoded_users.len(), 3);
            assert_eq!(decoded_users[0].0, "alice");
            assert_eq!(decoded_users[0].1, UserStatus::Available);
            assert_eq!(decoded_users[1].0, "bob");
            assert_eq!(decoded_users[1].1, UserStatus::Busy);
        } else {
            panic!("Wrong message type");
        }
    }

    #[test]
    fn test_get_user_list_serialization() {
        let msg = ServerMessage::GetUserList;
        let bytes = msg.to_bytes();

        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], MessageType::GetUserList.to_u8());

        let decoded = ServerMessage::from_bytes(&bytes);
        assert!(matches!(decoded, Ok(ServerMessage::GetUserList)));
    }

    #[test]
    fn test_error_message_serialization() {
        let msg = ServerMessage::Error {
            message: "Usuario no encontrado".to_string(),
        };

        let bytes = msg.to_bytes();
        let decoded = ServerMessage::from_bytes(&bytes);

        if let Ok(ServerMessage::Error { message }) = decoded {
            assert_eq!(message, "Usuario no encontrado");
        } else {
            panic!("Wrong message type");
        }
    }

    #[test]
    fn test_invalid_message_type() {
        let bytes = vec![0xFF, 0x00, 0x00];
        let result = ServerMessage::from_bytes(&bytes);
        assert!(result.is_err());
    }

    #[test]
    fn test_truncated_message() {
        let bytes = vec![MessageType::Register.to_u8(), 0x00];
        let result = ServerMessage::from_bytes(&bytes);
        assert!(result.is_err());
    }

    #[test]
    fn test_login_message_serialization() {
        let msg = ServerMessage::Login {
            username: "bob".to_string(),
            password: "pass".to_string(),
            sdp: "v=0\r\no=- 0 0 IN IP4 127.0.0.1".to_string(),
        };
        let bytes = msg.to_bytes();
        let decoded = ServerMessage::from_bytes(&bytes).unwrap();
        if let ServerMessage::Login {
            username,
            password,
            sdp,
        } = decoded
        {
            assert_eq!(username, "bob");
            assert_eq!(password, "pass");
            assert_eq!(sdp, "v=0\r\no=- 0 0 IN IP4 127.0.0.1");
        } else {
            panic!("Wrong message type");
        }
    }

    #[test]
    fn test_accept_call_serialization() {
        let msg = ServerMessage::AcceptCall {
            from: "alice".to_string(),
            to: "bob".to_string(),
            sdp: "dummy_sdp".to_string(),
        };
        let bytes = msg.to_bytes();
        let decoded = ServerMessage::from_bytes(&bytes).unwrap();
        if let ServerMessage::AcceptCall { from, to, sdp } = decoded {
            assert_eq!(from, "alice");
            assert_eq!(to, "bob");
            assert_eq!(sdp, "dummy_sdp");
        } else {
            panic!("Wrong message type");
        }
    }
}
