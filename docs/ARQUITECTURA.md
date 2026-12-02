# WinLight: arquitectura y plan

Spotlight para Windows 11, nativo (Win32 + Direct2D + DirectComposition), escrito en Rust,
con un material "Liquid Glass" real: el fondo se refracta en los bordes, no solo se desenfoca.

## 1. Restricción de licencia (leer primero)

wacOS se publica con una licencia *source-available* que permite **leer y estudiar** el código,
pero prohíbe "copiar, reutilizar o adaptar cualquier parte (archivos, funciones, algoritmos escritos
allí, shaders...) en otro proyecto". Por eso WinLight es una **implementación limpia**:

- De wacOS solo se toma la *idea de arquitectura* (qué APIs de Windows combinar).
- Las técnicas en sí son públicas y anteriores: los efectos integrados de Direct2D, Windows.Graphics.Capture,
  y la refracción por ley de Snell sobre un perfil de borde convexo, descrita en el artículo
  "Liquid Glass in the browser" de kube.io.
- Ningún archivo, función, constante afinada ni comentario de wacOS se copia ni se traduce a Rust.

## 2. Cómo se logra el vidrio en Windows (el concepto)

Windows no deja deformar el desenfoque nativo del DWM (acrílico/Mica): solo se puede pedir "fondo
desenfocado". Para refractar hace falta tener **los píxeles de lo que hay detrás**:

```
 Windows.Graphics.Capture (monitor)        nuestra ventana excluida de la captura
            │                              (SetWindowDisplayAffinity WDA_EXCLUDEFROMCAPTURE)
            ▼                              para que el vidrio no se vea a sí mismo
   textura D3D11 del escritorio
            │
            ▼  Direct2D, cadena de efectos (en la GPU)
   Crop ─► GaussianBlur ─► Saturation ─► DisplacementMap ─► (aberración cromática opcional)
                                             ▲
                         mapa de desplazamiento generado por nosotros:
                         en la franja del borde cada píxel lee el fondo "más adentro"
                         (lente convexa + ley de Snell); en el centro no hay desplazamiento
            │
            ▼  encima: tinte, velo claro, ruido anti-banding, brillo especular del borde (rim)
   superficie de DirectComposition con forma de rectángulo redondeado (antialias)
```

Respaldo: si la captura no está disponible, hoy se usa un fondo de prueba fijo. **Pendiente (M5):**
caer al backdrop nativo del sistema (`DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW`, acrílico).

Spotlight es una ventana **transitoria**: solo se captura mientras está abierta (oculta, consume 0%
de CPU), una sola ventana, un solo monitor.

### Cuándo redibujar (lección aprendida en M2)

La captura entrega un cuadro cada vez que algo cambia en *cualquier* parte de la pantalla, y una
ventana excluida de la captura igual marca su zona como cambiada cada vez que presenta. Redibujar con
cada cuadro creaba un bucle (dibujo → cuadro → dibujo) que dejaba `Present` bloqueado ~32 ms y la CPU
en ~50%. La solución, en dos filtros:

1. **Zonas cambiadas** (`Direct3D11CaptureFrame.DirtyRegions`, Windows 11 24H2+): si el cambio está
   lejos del vidrio, no se redibuja (`backdrop::Change::touches`).
2. **Contenido** (`detect::ChangeDetector`): si el cambio toca el vidrio, la zona se reduce a una
   miniatura 1/8 en la GPU y se compara con la anterior. Los cuadros que provoca nuestro propio
   dibujo no cambian la miniatura y se descartan.

Resultado: con el fondo quieto, solo se redibuja por el cursor (2/s, 0,7 ms cada vez); el vidrio
completo cuesta ~0,3 ms de GPU (`cargo run --release --example bench`).

### Que escribir no se sienta lento

- **Bucle de mensajes propio** (`app::run`). Windows entrega los mensajes *posteados* antes que el
  teclado: una animación encadenada con `PostMessage` dejaba las teclas en cola hasta que terminaba
  (~300 ms cada vez que el panel cambiaba de alto). Ahora cada vuelta atiende primero todo lo
  pendiente y dibuja una sola vez, aunque hayan llegado varias teclas.
- **Mapas sin regenerar** (`material::Tall`). Refracción, brillo y silueta se generan una vez
  "altos" y, para cada alto del panel animado, se copian en la GPU la mitad superior y la inferior
  (exacto: lo prueba `lens::tests::tall_maps_cut_to_any_height_exactly`). Un cuadro de animación
  pasó de ~4 ms de CPU a 0,47 ms en total. Por eso el radio de las esquinas es fijo.
- **`Present` sin bloquear**: swap chain con *frame latency waitable object* y
  `DXGI_PRESENT_DO_NOT_WAIT`; el bucle espera el aviso de la swap chain junto con los mensajes.
- **Ritmo de la animación**: `IDXGIOutput::WaitForVBlank` del monitor donde está abierta.
  `DwmFlush` y `DCompositionWaitForCompositorClock` vuelven al instante mientras la app presenta
  cuadros, y la animación giraba a ~1000 pasos por segundo.
- **Un dibujo satisface cualquier pedido pendiente** (`render` borra `needs_render`). Si no, la
  animación gastaba el turno de la swap chain, el pedido quedaba vivo y el bucle lo perseguía
  (otra vez ~1000 vueltas por segundo, CPU >100%).
- **Zona fija para el detector**: la ventana entera, no el alto animado del panel (si cambia la
  zona, el detector se reinicia y siempre responde "cambió").

Medido con teclado real y escritura continua: 108 pasos/s (pantalla de 100 Hz), ~25% de un núcleo,
espera del teclado 0 ms de media. `Present` tarda 0,1 ms en uso real; los 15–30 ms que aparecían en
pruebas automáticas eran por lanzar la ventana sin foco. Para medir: `WINLIGHT_STATS=1` registra
dibujos, cuadros, pasos, esperas del bucle y "teclado: espera media / máxima".

## 3. Stack

| Pieza | Elección |
|---|---|
| Lenguaje | Rust (stable, target `x86_64-pc-windows-msvc`) |
| Bindings | crate `windows` (oficial de Microsoft): Win32, COM, WinRT |
| Ventana | Win32 puro, `WS_EX_NOREDIRECTIONBITMAP` + DirectComposition |
| Dibujo | Direct2D 1.1 (`ID2D1DeviceContext`) + efectos integrados, DirectWrite para texto |
| Fondo | Windows.Graphics.Capture (captura sin borde amarillo en Win11) |
| Atajo | `RegisterHotKey` (Alt+Espacio por defecto; Win+Espacio requiere hook de teclado) |
| Apps | `FOLDERID_AppsFolder` (Win32 + UWP en una sola lista), iconos con `IShellItemImageFactory` |
| Archivos | Índice de Windows Search (fase 2) |

## 4. Estructura del repositorio

```
WinLight/
├─ Cargo.toml                 workspace
├─ crates/
│  ├─ glass/                  librería del material Liquid Glass (reutilizable, independiente de Spotlight)
│  │  ├─ src/lens.rs          óptica en Rust puro: refracción (Snell), brillo del borde, silueta (con tests)
│  │  ├─ src/capture.rs       captura del monitor (WGC) con zonas cambiadas, excluyendo nuestras ventanas
│  │  ├─ src/backdrop.rs      el fondo: captura en vivo (copia propia) o patrón de prueba
│  │  ├─ src/detect.rs        ¿cambió de verdad lo de detrás? (miniatura comparada)
│  │  ├─ src/material.rs      cadena de efectos D2D que dibuja una pieza de vidrio
│  │  ├─ src/surface.rs       ventana DirectComposition: swap chain + opacidad/escala animables
│  │  ├─ src/gpu.rs           dispositivos D3D11/D2D compartidos
│  │  ├─ src/snapshot.rs      guardar lo dibujado como PNG
│  │  └─ examples/            glass_demo (afinar el material), bench (medir su costo)
│  └─ winlight/               la aplicación
│     ├─ src/app.rs           ventana, atajo, teclado/ratón, animaciones, ciclo de vida
│     ├─ src/ui.rs            medidas y dibujo del campo y la lista
│     ├─ src/search.rs        coincidencia y puntuación (con tests)
│     ├─ src/textfield.rs     edición de una línea (con tests)
│     ├─ src/apps.rs          apps instaladas (AppsFolder) y abrir cualquier URI
│     ├─ src/files.rs         archivos y carpetas del índice de Windows Search (SQL por OLE DB, otro hilo)
│     ├─ src/providers/       resultados por sección: calc (calculadora), settings (Configuración),
│     │                       web, usage (lo más usado y lo elegido por búsqueda)
│     ├─ src/icons.rs         iconos en un hilo aparte
│     └─ src/tray.rs          icono de la bandeja
└─ docs/
```

## 5. Hitos

| # | Hito | Resultado verificable |
|---|---|---|
| M0 ✅ | Toolchain + workspace + ventana vacía con hotkey | Alt+Espacio muestra/oculta una ventana |
| M1 ✅ | **Liquid Glass demo** | Una ventana redondeada arrastrable que refracta el escritorio en vivo (`crates/glass`, `examples/glass_demo.rs`) |
| M2 ✅ | UI de Spotlight | Campo de búsqueda, lista de resultados, teclado (↑ ↓ Enter Esc), animación abrir/cerrar, bandeja; se adelantó la búsqueda de **apps** |
| M3 ✅ | Proveedores | Calculadora, páginas de Configuración (`ms-settings:`), búsqueda web, lo más usado y lo elegido por búsqueda primero (`crates/winlight/src/providers/`) |
| M4 ✅ | Archivos | Documentos y carpetas del índice de Windows Search por OLE DB, en un hilo aparte (`crates/winlight/src/files.rs`); Ctrl+Enter los muestra en el Explorador |
| M5 | Pulido | DPI/multimonitor, IME (japonés/coreano/chino), claro/oscuro, inicio con Windows, bandeja, instalador |

M1 va primero a propósito: es la parte de mayor riesgo técnico y la que más interesa.
