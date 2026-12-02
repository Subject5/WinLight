# WinLight

Spotlight nativo para Windows 11, en Rust, con material Liquid Glass real (el escritorio se refracta
en los bordes del vidrio, en vivo).

Plan y arquitectura: [docs/ARQUITECTURA.md](docs/ARQUITECTURA.md).

## Requisitos

- Windows 11 (Windows 10 2004+ debería funcionar sin el borde sin marco de captura)
- [Rust](https://rustup.rs) stable
- Visual Studio Build Tools con la carga "Desarrollo para el escritorio con C++" (linker y Windows SDK)

## WinLight

```
cargo run --release -p winlight
```

Queda en segundo plano (icono en la bandeja del sistema). **Alt+Espacio** abre la búsqueda en el monitor
del ratón; si otro programa ya usa ese atajo (por ejemplo PowerToys Run), se usa **Ctrl+Alt+Espacio**.

Qué encuentra (en secciones, como en el Mac):

- **Calculadora**: `15*3+2`, `(1,5+2)^2`, `raiz(2)`, `20% * 150`, `2pi`, `5!`. Enter copia el resultado.
- **Mejor resultado**, **Aplicaciones** (apps de escritorio y de la Store) y **Configuración**
  (páginas de Configuración de Windows: "pantalla", "wifi", "modo oscuro", "desinstalar"...).
  Sin importar mayúsculas ni tildes; "vsc" encuentra Visual Studio Code.
- **Documentos** y **Carpetas** del índice de Windows Search (lo mismo que encuentra el Explorador;
  se puede ampliar en Configuración > Privacidad y seguridad > Buscar en Windows).
  Enter abre; **Ctrl+Enter** lo muestra en el Explorador.
- **Web**: "Buscar en la web" siempre; si escribes una dirección (`github.com`), "Abrir".
- **Aprende**: lo que más abres sube, y lo que elegiste para una búsqueda vuelve a salir primero con
  esa misma búsqueda (se guarda en `%LOCALAPPDATA%\WinLight\uso.txt`).

| Tecla | Acción |
|---|---|
| ↑ / ↓ | elegir resultado (también con el ratón) |
| Enter / clic | abrir (o copiar, en la calculadora) |
| Esc | borrar la búsqueda; con el campo vacío, cerrar |
| Ctrl+A / Ctrl+C / Ctrl+V | seleccionar todo / copiar / pegar |
| clic fuera, Alt+Tab | cerrar |

Para salir: clic derecho en el icono de la bandeja → Salir. Registro en `%LOCALAPPDATA%\WinLight\winlight.log`
(con la variable de entorno `WINLIGHT_STATS=1`, además, estadísticas de dibujo cada ~4 s).

Modo de prueba (sin atajo ni bandeja): `winlight --snapshot salida.png --query "code" [--pattern] [--dark|--light]`
abre, busca, guarda un PNG y sale. `winlight --find "texto"` consulta solo el índice de archivos y
anota los resultados en el registro.

## Demo del vidrio

```
cargo run --release --example glass_demo
```

| Tecla | Acción |
|---|---|
| arrastrar | mover el vidrio por el escritorio |
| ↑ / ↓ | desenfoque |
| ← / → | refracción |
| `[` / `]` | ancho del bisel |
| S | saturación |
| C | aberración cromática |
| D | claro / oscuro |
| + / − | alto del panel |
| P | guardar PNG (la ventana no aparece en capturas de pantalla normales) |
| Esc | salir |

Opciones: `--pattern` (fondo de prueba en vez del escritorio), `--snapshot archivo.png` (dibuja una vez,
guarda y sale), `--height N`, `--pos X,Y`, `--dark` / `--light`.

Medir el costo del material: `cargo run --release --example bench`.

## Tests

```
cargo test --workspace
```
