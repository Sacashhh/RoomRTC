
# ICE (Interactive Connectivity Establishment)

## ¿Qué es ICE?

**ICE (Interactive Connectivity Establishment)** es un protocolo que permite a dos peers (clientes) establecer una conexión directa entre sí.

Su función principal es **descubrir, probar y seleccionar** la mejor ruta posible para que ambos puedan comunicarse de forma eficiente y confiable.

---

## ¿Cómo funciona?

El proceso de ICE se puede dividir en 5 etapas principales:

### 1. Recolección de Candidatos (Candidate Gathering)

Cada peer obtiene direcciones IP y puertos que pueden usarse para comunicarse.  
Estos candidatos provienen de diferentes fuentes:

- **Host Candidate:** dirección local de red (`127.0.0.1`, `192.168.x.x`, etc.).  
- **Server Reflexive Candidate:** dirección pública obtenida mediante un servidor **STUN**.  
- **Relay Candidate:** dirección proporcionada por un servidor **TURN**, usada como último recurso.

Ejemplo de un candidato local:

```
a=candidate:1 1 UDP 2130706431 127.0.0.1 5000 typ host
```

**Explicación de los campos:**
- `1` → **Foundation**: identificador único del candidato.  
- `1` → **Component ID**: indica el componente de transporte (1 = RTP, 2 = RTCP).  
- `UDP` → **Transport**: protocolo de transporte utilizado.  
- `2130706431` → **Priority**: prioridad del candidato, usada para seleccionar el mejor.  
- `127.0.0.1` → **Address**: dirección IP del candidato.  
- `5000` → **Port**: puerto de red asociado.  
- `typ host` → **Type**: tipo de candidato (host, srflx, relay, etc.).

---

### 2. Intercambio de SDP (Session Description Protocol)
Los peers intercambian su información [***SDP***](SDP.md), que contiene los **candidatos ICE** recolectados.  
Esto permite que cada uno conozca las posibles direcciones del otro.

---

### 3. Formación de Pares (Candidate Pairing)
El [**ICE Agent**](/src/client/ice/agent.rs) genera todas las combinaciones posibles de candidatos locales y remotos.  
Cada combinación se llama *pair* (par).

Ejemplo:
```
(local) 127.0.0.1:5000 ↔ (remote) 127.0.0.1:5001
```

---

### 4. Pruebas de Conectividad (Connectivity Checks)
Cada par se prueba enviando un mensaje **STUN Binding Request** para verificar la conectividad.  
Si el peer remoto responde con un **Binding Success Response**, el par se marca como válido.

---

### 5. Selección del Par Válido (Nominated Pair)
Una vez identificado un par exitoso, **ICE** lo selecciona como el canal principal de comunicación P2P (peer to peer).  
Desde este punto, los mensajes [***RTP***](RTP.md) o de aplicación se transmiten directamente por esta ruta.

---

## Rol dentro del proyecto

ICE es la capa que garantiza la **conectividad directa** entre los peers, gestionando los candidatos y asegurando que la conexión sea posible y estable.  
El **signaling server** solo facilita el intercambio inicial de [***SDP***](SDP.md); el resto lo maneja ICE de manera autónoma.

---

## Ejemplo de Flujo ICE

### Escenario

#### Terminal 1 (Peer A)
```
$ cargo run
Puerto: 5000
Usuario: A

SDP LOCAL (copiar):
a=candidate:1 1 UDP 2130706431 127.0.0.1 5000 typ host
```

#### Terminal 2 (Peer B)
```
$ cargo run
Puerto: 5001
Usuario: B

SDP LOCAL (copiar y pegar en Terminal 1):
a=candidate:1 1 UDP 2130706431 127.0.0.1 5001 typ host
```

#### Luego en el Peer A:
```
> /add
[pegar SDP de B]

[ICE] Generados 1 pares de candidatos
[ICE] Testeando par 0: 127.0.0.1:5000 -> 127.0.0.1:5001
[ICE] Par 0 funciona!
[ICE] Par seleccionado: 127.0.0.1:5000 <-> 127.0.0.1:5001

> Hola B!
[RTP enviado a 1 peers]
```

Este ejemplo refleja un flujo ICE mínimo:
1. Generación de candidatos locales.  
2. Intercambio de SDP.  
3. Creación de pares.  
4. Pruebas STUN.  
5. Selección del par válido.  

---

## Estructura del Módulo ICE

### `agent.rs`
Implementa el **ICE Agent**, encargado de:
- Recolectar candidatos locales y remotos.
- Crear pares de candidatos.
- Iniciar pruebas STUN.
- Seleccionar el par válido de conexión.

### `candidate.rs`
Define la estructura de un **Candidate**, con atributos como:
- `foundation`
- `component_id`
- `transport`
- `priority`
- `address`
- `port`
- `typ`

### `stun.rs`
Maneja los mensajes **STUN** utilizados durante las pruebas de conectividad.

### `state.rs`
Representa los estados del agente ICE:
- `New`
- `Gathering`
- `Checking`
- `Connected`
- `Failed`
- `Completed`

### `utils.rs`
Contiene funciones auxiliares para el formateo de logs, generación de IDs, manejo de tiempos, etc.

---

## Resumen

| Componente | Rol |
|-------------|------|
| **ICE** | Descubre y prueba caminos de red entre los peers. |
| **STUN** | Verifica la accesibilidad de los peers. |
| **Candidate** | Define una posible dirección IP:puerto. |
| **Agent** | Controla el proceso de selección de candidatos. |
| **State** | Indica el progreso del proceso ICE. |

---

**ICE** es, en definitiva, el componente que **hace posible la conexión directa entre dos peers**, mediante un proceso automatizado de descubrimiento y validación.
