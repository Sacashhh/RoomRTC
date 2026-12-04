use bytes::Bytes;

#[derive(Debug, Clone, PartialEq)]
pub enum DcepMessage {
    DataChannelOpen {
        channel_type: u8,
        priority: u16,
        reliability_param: u32,
        label: String,
        protocol: String,
    },
    DataChannelAck,
    Unknown(u8),
}

impl DcepMessage {
    /// Parsea un datagrama DCEP (PayloadProtocolIdentifier::Dcep)
    pub fn from_bytes(data: &[u8]) -> Self {
        if data.is_empty() {
            return DcepMessage::Unknown(0);
        }

        match data[0] {
            0x03 => {
                // DATA_CHANNEL_OPEN
                // [MsgType(1), ChannelType(1), Priority(2), Reliability(4), LabelLen(2), ProtocolLen(2)]
                if data.len() < 12 {
                    return DcepMessage::Unknown(data[0]);
                }

                let channel_type = data[1];
                let priority = u16::from_be_bytes([data[2], data[3]]);
                let reliability_param = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                let label_len = u16::from_be_bytes([data[8], data[9]]) as usize;
                let protocol_len = u16::from_be_bytes([data[10], data[11]]) as usize;

                let mut offset = 12;
                let label = if offset + label_len <= data.len() {
                    String::from_utf8_lossy(&data[offset..offset + label_len]).to_string()
                } else {
                    String::new()
                };

                offset += label_len;
                let protocol = if offset + protocol_len <= data.len() {
                    String::from_utf8_lossy(&data[offset..offset + protocol_len]).to_string()
                } else {
                    String::new()
                };

                DcepMessage::DataChannelOpen {
                    channel_type,
                    priority,
                    reliability_param,
                    label,
                    protocol,
                }
            }
            0x02 => DcepMessage::DataChannelAck,
            other => DcepMessage::Unknown(other),
        }
    }

    /// Serializa el mensaje a bytes crudos para enviar por SCTP
    pub fn to_bytes(&self) -> Bytes {
        match self {
            DcepMessage::DataChannelOpen {
                channel_type,
                priority,
                reliability_param,
                label,
                protocol,
            } => {
                let label_bytes = label.as_bytes();
                let protocol_bytes = protocol.as_bytes();

                let mut buf = Vec::with_capacity(12 + label_bytes.len() + protocol_bytes.len());
                buf.push(0x03); // MsgType = DATA_CHANNEL_OPEN
                buf.push(*channel_type);
                buf.extend_from_slice(&priority.to_be_bytes());
                buf.extend_from_slice(&reliability_param.to_be_bytes());
                buf.extend_from_slice(&(label_bytes.len() as u16).to_be_bytes());
                buf.extend_from_slice(&(protocol_bytes.len() as u16).to_be_bytes());

                buf.extend_from_slice(label_bytes);
                buf.extend_from_slice(protocol_bytes);

                Bytes::from(buf)
            }
            DcepMessage::DataChannelAck => {
                Bytes::from(vec![0x02]) // DATA_CHANNEL_ACK
            }
            DcepMessage::Unknown(t) => Bytes::from(vec![*t]),
        }
    }
}
