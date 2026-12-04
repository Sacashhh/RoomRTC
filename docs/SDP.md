# SDP (Session Description Protocol)

## ¿Qué es SDP?

El **Session Description Protocol (SDP)** es un formato de texto utilizado para describir los parámetros de una sesión multimedia.  
Su principal objetivo es comunicar **cómo** y **dónde** se debe establecer una conexión entre dos **Clientes** (*peers*) que desean intercambiar datos, tales como, audio, video o mensajes.  

En el contexto de **WebRTC o comunicaciones P2P**, el SDP actúa como un “contrato” que define:  
- Qué protocolos y puertos se usarán.  
- Qué tipo de datos se transmitirán.  
- Qué direcciones IP son válidas para la conexión.  
- Qué mecanismos de autenticación o candidatos ICE se aplican.  

El SDP **no establece la conexión por sí mismo**, sino que **describe la sesión** para que otros protocolos (como [***ICE***](ICE.md) o [***RTP***](RTP.md)) puedan realizar la conexión real.


## ¿Cómo funciona?

El flujo de SDP se basa en el intercambio de **ofertas (offer)** y **respuestas (answer)** entre dos peers.  

1. El **peer A** crea una oferta (`offer.sdp`) que contiene sus parámetros locales:  
   - Su dirección IP, puerto y credenciales ICE.  
   - El tipo de medio y transporte que soporta.  
   - Sus candidatos (posibles direcciones para recibir datos).  

2. El **peer B** recibe esa oferta, la analiza y responde con una **respuesta (`answer.sdp`)** que describe sus propios parámetros y candidatos.  

3. Con ambos ***SDP*** (local y remoto), cada peer puede determinar cómo conectarse al otro usando [***ICE***](ICE.md) (para encontrar la mejor ruta) y [***RTP***](RTP.md) (para transmitir datos).

En este proyecto, los archivos `offer.sdp` y `answer.sdp` se leen mediante la función `parse_sdp()` para crear una estructura `Sdp`, que contiene toda la información necesaria para el intercambio inicial.


## Rol dentro del proyecto

Dentro del proyecto, **SDP es la base de la comunicación P2P**:  
- Permite que cada peer conozca los datos del otro antes de iniciar el canal UDP.  
- Define los *ICE credentials* (`ice-ufrag`, `ice-pwd`) que luego se usan en la fase de handshake.  
- Proporciona los *candidatos* que contienen la IP y puerto por donde se intentará establecer la conexión.  

En otras palabras: **SDP describe, ICE conecta.**


## Ejemplo de un archivo SDP

```sdp
v=0
o=- 123456 1 IN IP4 192.168.0.5
s=ExampleSession
t=0 0
m=application 5000 UDP/DTLS/SCTP webrtc-datachannel
c=IN IP4 192.168.0.5
a=ice-ufrag:abcd
a=ice-pwd:1234abcd5678
a=ice-options:trickle renomination
a=candidate:1 1 UDP 2130706431 192.168.0.5 5000 typ host
```


## Explicación de cada campo

| Campo | Descripción | Ejemplo |
|-------|--------------|----------|
| `v=` | Versión de SDP. Siempre `0`. | `v=0` |
| `o=` | Información del origen de la sesión: usuario, ID, versión y dirección IP. | `o=- 123456 1 IN IP4 192.168.0.5` |
| `s=` | Nombre de la sesión. | `s=ExampleSession` |
| `t=` | Tiempo de inicio y fin de la sesión (`0 0` significa indefinido). | `t=0 0` |
| `m=` | Tipo de medio (audio, video, application), puerto y protocolo. | `m=application 5000 UDP/DTLS/SCTP webrtc-datachannel` |
| `c=` | Dirección IP para el canal de conexión. | `c=IN IP4 192.168.0.5` |
| `a=ice-ufrag:` | “User fragment” para autenticación ICE. | `a=ice-ufrag:abcd` |
| `a=ice-pwd:` | Contraseña ICE. | `a=ice-pwd:1234abcd5678` |
| `a=ice-options:` | Opciones adicionales de ICE, como `trickle` o `renomination`. | `a=ice-options:trickle` |
| `a=candidate:` | Candidato ICE: dirección posible para recibir tráfico. Contiene: foundation, id de componente, tipo transporte, prioridad, IP, puerto, y tipo (`host`, `srflx`, etc.). | `a=candidate:1 1 UDP 2130706431 192.168.0.5 5000 typ host` |


## Estructura en código (`sdp.rs`)

El módulo `sdp.rs` parsea el archivo anterior y lo transforma en estructuras Rust:

```rust
pub struct Sdp {
    pub version: u32,
    pub origin_username: String,
    pub session_id: String,
    pub session_version: String,
    pub origin_ip: String,
    pub session_name: String,
    pub start_time: String,
    pub stop_time: String,
    pub media_type: String,
    pub media_port: u16,
    pub media_proto: String,
    pub media_fmt: String,
    pub connection_address: String,
    pub ice_ufrag: String,
    pub ice_pwd: String,
    pub ice_options: Vec<String>,
    pub candidates: Vec<IceCandidate>,
}
```

Cada campo del SDP se guarda en la estructura `Sdp` para luego ser usado durante la creación de la conexión ICE y el intercambio de mensajes.


## Ejemplo en el código

En la creación de la conexión, ambos peers cargan sus respectivos SDP:

```rust
let connection = Connection::new("data/offer.sdp", "data/answer.sdp")?;
```

Luego, el peer que escucha (`listen`) y el que conecta (`connect`) usan los datos de su SDP para iniciar la comunicación UDP e intercambiar los mensajes ICE.
