# Interfaz y UI

## Introducción

El sistema de interfaz gráfica del proyecto **RoomRTC** es el encargado de gestionar las distintas pantallas interactivas del cliente, permitiendo la interacción entre el usuario y las funcionalidades del sistema WebRTC (como el intercambio de SDP, la visualización de cámaras locales y remotas, etc).

La interfaz está diseñada sobre **eframe (egui)**, proporcionando una experiencia gráfica fluida y reactiva.

## Estructura General

El módulo principal de la interfaz es `interfaz.rs`, que actúa como **controlador** de las pantallas y gestiona la transición entre ellas según el estado del cliente.  
Las pantallas se encuentran modularizadas dentro del directorio `ui/`:

- **login_screen.rs** → Pantalla de inicio de sesión.  
- **sdp_screen.rs** → Pantalla de intercambio de SDP.  
- **video_screen.rs** → Pantalla principal de video y cámaras.  

## Flujo de la Interfaz

El flujo de ejecución sigue el orden lógico del uso del sistema:

1. **Login →** Solicita el nombre del usuario.  
2. **SDP →** Permite el intercambio del SDP local y remoto.  
3. **Video →** Visualiza las cámaras locales y remotas una vez conectados los peers.

Este flujo está controlado por el enum `ScreenState` definido en `interfaz.rs`:

```rust
#[derive(PartialEq)]
enum ScreenState {
    Login,
    Sdp,
    Video,
}
```

## `interfaz.rs` — Controlador Principal

El archivo `interfaz.rs` contiene la estructura principal `GuiApp`, que implementa el trait `eframe::App`.  
Esta estructura mantiene el estado global de la interfaz y gestiona la pantalla activa.

### Estructura `GuiApp`

```rust
pub struct GuiApp {
    screen: ScreenState,
    username: Option<String>,
    sdp_local: Sdp,
    peer_state: SharedPeerState,
    local_frame_camera: SharedFrame,
    camera_controller: Option<Arc<CameraController>>,
    running: Arc<AtomicBool>,
    remote_textures: HashMap<String, egui::TextureHandle>,
}
```

### Funcionalidades principales

- Determina qué pantalla se muestra (`Login`, `SDP`, `Video`).  
- Mantiene los recursos compartidos entre pantallas.  
- Coordina las actualizaciones gráficas.  
- Gestiona el cierre completo del programa.

### Integración con las pantallas

El controlador intercambia entre pantallas mediante un `match` sobre el estado actual:

```rust
match self.screen {
    ScreenState::Login => { ... }
    ScreenState::Sdp => { ... }
    ScreenState::Video => { ... }
}
```

---

## `login_screen.rs` — Pantalla de Inicio de Sesión

Solicita el nombre de usuario antes de acceder al resto del sistema.

### Estructura

```rust
pub struct LoginWindow {
    username: String,
    accepted: bool,
}
```

El método `pedir_username()` abre una ventana nativa para ingresar el nombre.  
Una vez aceptado, se cierra y retorna el valor al `GuiApp`.

```rust
if self.username.is_none() {
    self.username = pedir_username();
}
if self.username.is_some() {
    self.screen = ScreenState::Sdp;
}
```

---

## `sdp_screen.rs` — Intercambio de SDP

Permite copiar el SDP local y pegar el remoto.  
Al conectarse exitosamente, la aplicación pasa a la pantalla de video.

### Funciones clave

- `copy_local_sdp_to_clipboard()` → Copia el SDP local al portapapeles.  
- `paste_remote_sdp_from_clipboard_and_add()` → Pega y analiza el SDP remoto.  
- `parse_and_add_sdp()` → Parsea el texto e incorpora el peer al estado compartido.

### Detección de conexión

```rust
if ui.button("Conectar").clicked() {
    if !self.remote_sdp.is_empty() {
        let _remote_sdp_clone = self.remote_sdp.clone();
        if self.parse_and_add_sdp(&_remote_sdp_clone).is_ok() {
            self.connected = true;
        }
    }
}
```

---

## `video_screen.rs` — Pantalla de Cámaras

Muestra la cámara local y las cámaras de otros peers conectados.  
Permite controlar el encendido/apagado de la cámara y cerrar el programa.

### Funcionalidades principales

- Renderiza el **frame local** desde `CameraController`.  
- Actualiza las **texturas remotas** con frames recibidos.  
- Opción “Cerrar programa” que detiene todos los hilos y cierra la interfaz.

### Uso de `CameraController`

```rust
if ui.button("Camara ON").clicked() {
    ctrl.start_camera();
}
if ui.button("Camara OFF").clicked() {
    ctrl.stop_camera();
}
```

### Renderizado

Los frames se convierten a texturas de egui (`ColorImage` → `TextureHandle`) y se muestran dinámicamente:

```rust
let color_image = egui::ColorImage::from_rgb([w as usize, h as usize], frame.as_raw());
tex.set(color_image, egui::TextureOptions::LINEAR);
ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(320.0, 240.0)));
```

---

## Conclusión

El sistema de interfaz de **Bogosoft** está diseñado con un enfoque modular, separando la lógica de cada pantalla y centralizando el control en `GuiApp`.  
Esto permite una estructura clara, mantenible y extensible para futuras smejoras.
