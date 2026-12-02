//! Páginas de Configuración de Windows 11, abiertas directamente con su URI `ms-settings:`.
//! Cada página tiene su nombre (como lo muestra Windows en español) y palabras clave para encontrarla
//! aunque no se recuerde el nombre exacto ("modo oscuro" → Colores, "wifi" → Wi-Fi).

use crate::search::{Key, Query, score};

pub struct Page {
    pub name: &'static str,
    pub uri: &'static str,
    pub keywords: &'static [&'static str],
}

pub const PAGES: &[Page] = &[
    Page { name: "Pantalla", uri: "ms-settings:display", keywords: &["display", "resolución", "escala", "monitor", "brillo", "hdr"] },
    Page { name: "Luz nocturna", uri: "ms-settings:nightlight", keywords: &["night light", "luz azul", "filtro"] },
    Page { name: "Gráficos", uri: "ms-settings:display-advancedgraphics", keywords: &["graphics", "gpu", "rendimiento de juegos"] },
    Page { name: "Sonido", uri: "ms-settings:sound", keywords: &["sound", "audio", "volumen", "altavoces", "micrófono"] },
    Page { name: "Mezclador de volumen", uri: "ms-settings:apps-volume", keywords: &["volume mixer", "volumen por aplicación"] },
    Page { name: "Notificaciones", uri: "ms-settings:notifications", keywords: &["notifications", "avisos", "no molestar"] },
    Page { name: "Energía y batería", uri: "ms-settings:powersleep", keywords: &["power", "battery", "batería", "suspensión", "apagado de pantalla"] },
    Page { name: "Almacenamiento", uri: "ms-settings:storagesense", keywords: &["storage", "disco", "espacio", "sensor de almacenamiento", "liberar espacio"] },
    Page { name: "Multitarea", uri: "ms-settings:multitasking", keywords: &["multitasking", "ajustar ventanas", "snap", "alt tab"] },
    Page { name: "Portapapeles", uri: "ms-settings:clipboard", keywords: &["clipboard", "historial del portapapeles", "copiar"] },
    Page { name: "Proyectar en este equipo", uri: "ms-settings:project", keywords: &["project", "miracast", "pantalla inalámbrica"] },
    Page { name: "Escritorio remoto", uri: "ms-settings:remotedesktop", keywords: &["remote desktop", "rdp"] },
    Page { name: "Información del sistema", uri: "ms-settings:about", keywords: &["about", "acerca de", "nombre del equipo", "especificaciones", "versión de windows"] },
    Page { name: "Activación", uri: "ms-settings:activation", keywords: &["activation", "licencia", "clave de producto"] },
    Page { name: "Solucionar problemas", uri: "ms-settings:troubleshoot", keywords: &["troubleshoot", "problemas"] },
    Page { name: "Recuperación", uri: "ms-settings:recovery", keywords: &["recovery", "restablecer", "reset", "formatear"] },
    Page { name: "Bluetooth y dispositivos", uri: "ms-settings:bluetooth", keywords: &["bluetooth", "dispositivos", "auriculares", "emparejar"] },
    Page { name: "Impresoras y escáneres", uri: "ms-settings:printers", keywords: &["printers", "impresora", "escáner"] },
    Page { name: "Mouse", uri: "ms-settings:mousetouchpad", keywords: &["mouse", "ratón", "puntero", "velocidad del mouse"] },
    Page { name: "Panel táctil", uri: "ms-settings:devices-touchpad", keywords: &["touchpad", "trackpad", "gestos"] },
    Page { name: "Escritura", uri: "ms-settings:typing", keywords: &["typing", "teclado", "autocorrección", "teclado táctil"] },
    Page { name: "Reproducción automática", uri: "ms-settings:autoplay", keywords: &["autoplay", "usb"] },
    Page { name: "Red e Internet", uri: "ms-settings:network-status", keywords: &["network", "internet", "conexión"] },
    Page { name: "Wi-Fi", uri: "ms-settings:network-wifi", keywords: &["wifi", "wlan", "inalámbrica", "redes inalámbricas"] },
    Page { name: "Ethernet", uri: "ms-settings:network-ethernet", keywords: &["cable de red", "lan"] },
    Page { name: "VPN", uri: "ms-settings:network-vpn", keywords: &["vpn", "red privada"] },
    Page { name: "Proxy", uri: "ms-settings:network-proxy", keywords: &["proxy"] },
    Page { name: "Modo avión", uri: "ms-settings:network-airplanemode", keywords: &["airplane mode", "modo vuelo"] },
    Page { name: "Zona con cobertura inalámbrica móvil", uri: "ms-settings:network-mobilehotspot", keywords: &["hotspot", "compartir internet", "punto de acceso"] },
    Page { name: "Fondo", uri: "ms-settings:personalization-background", keywords: &["background", "fondo de pantalla", "wallpaper", "personalización"] },
    Page { name: "Colores", uri: "ms-settings:personalization-colors", keywords: &["colors", "modo oscuro", "modo claro", "dark mode", "color de énfasis", "transparencia"] },
    Page { name: "Temas", uri: "ms-settings:themes", keywords: &["themes", "iconos del escritorio", "cursor"] },
    Page { name: "Pantalla de bloqueo", uri: "ms-settings:lockscreen", keywords: &["lock screen", "bloqueo"] },
    Page { name: "Inicio", uri: "ms-settings:personalization-start", keywords: &["start menu", "menú inicio"] },
    Page { name: "Barra de tareas", uri: "ms-settings:taskbar", keywords: &["taskbar", "bandeja del sistema", "iconos de la barra"] },
    Page { name: "Fuentes", uri: "ms-settings:fonts", keywords: &["fonts", "tipografías", "letras"] },
    Page { name: "Aplicaciones instaladas", uri: "ms-settings:appsfeatures", keywords: &["installed apps", "desinstalar", "programas", "aplicaciones y características"] },
    Page { name: "Aplicaciones predeterminadas", uri: "ms-settings:defaultapps", keywords: &["default apps", "navegador predeterminado", "abrir con"] },
    Page { name: "Aplicaciones de arranque", uri: "ms-settings:startupapps", keywords: &["startup apps", "inicio con windows", "al iniciar"] },
    Page { name: "Características opcionales", uri: "ms-settings:optionalfeatures", keywords: &["optional features"] },
    Page { name: "Tu información", uri: "ms-settings:yourinfo", keywords: &["your info", "cuenta", "cuentas", "perfil"] },
    Page { name: "Opciones de inicio de sesión", uri: "ms-settings:signinoptions", keywords: &["sign-in options", "pin", "contraseña", "windows hello", "huella"] },
    Page { name: "Copia de seguridad de Windows", uri: "ms-settings:backup", keywords: &["backup", "respaldo", "onedrive"] },
    Page { name: "Fecha y hora", uri: "ms-settings:dateandtime", keywords: &["date", "time", "zona horaria", "reloj"] },
    Page { name: "Idioma y región", uri: "ms-settings:regionlanguage", keywords: &["language", "region", "idioma", "formato regional"] },
    Page { name: "Juegos", uri: "ms-settings:gaming-gamebar", keywords: &["gaming", "game bar", "xbox", "modo de juego"] },
    Page { name: "Accesibilidad", uri: "ms-settings:easeofaccess", keywords: &["accessibility", "lupa", "narrador", "tamaño del texto", "contraste"] },
    Page { name: "Privacidad y seguridad", uri: "ms-settings:privacy", keywords: &["privacy", "permisos"] },
    Page { name: "Cámara", uri: "ms-settings:privacy-webcam", keywords: &["camera", "webcam", "permiso de cámara"] },
    Page { name: "Micrófono", uri: "ms-settings:privacy-microphone", keywords: &["microphone", "permiso de micrófono"] },
    Page { name: "Ubicación", uri: "ms-settings:privacy-location", keywords: &["location", "gps"] },
    Page { name: "Seguridad de Windows", uri: "windowsdefender:", keywords: &["windows security", "antivirus", "defender", "firewall"] },
    Page { name: "Windows Update", uri: "ms-settings:windowsupdate", keywords: &["actualizaciones", "actualizar", "updates"] },
];

/// Páginas que coinciden, con su puntuación. Por el nombre valen como una app; por una palabra
/// clave, algo menos (el nombre es más específico).
pub fn matches(q: &Query) -> Vec<(u32, &'static Page)> {
    PAGES
        .iter()
        .filter_map(|p| {
            let by_name = score(q, &Key::new(p.name));
            let by_keyword = p.keywords.iter().filter_map(|k| score(q, &Key::new(k))).max().map(|s| s.saturating_sub(60));
            by_name.max(by_keyword).map(|s| (s, p))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(q: &str) -> &'static str {
        let mut m = matches(&Query::new(q));
        m.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
        m.first().map(|(_, p)| p.name).unwrap_or("")
    }

    #[test]
    fn finds_pages_by_name_and_keyword() {
        assert_eq!(best("pantalla"), "Pantalla");
        assert_eq!(best("wifi"), "Wi-Fi");
        assert_eq!(best("modo oscuro"), "Colores");
        assert_eq!(best("bluetooth"), "Bluetooth y dispositivos");
        assert_eq!(best("desinstalar"), "Aplicaciones instaladas");
        assert_eq!(best("actualizaciones"), "Windows Update");
    }

    #[test]
    fn uris_are_well_formed() {
        for p in PAGES {
            assert!(p.uri.starts_with("ms-settings:") || p.uri == "windowsdefender:", "{}", p.uri);
            assert!(!p.name.is_empty());
        }
    }
}
