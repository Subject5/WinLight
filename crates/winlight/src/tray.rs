//! Icono en el área de notificación: clic abre WinLight, clic derecho muestra "Abrir" / "Salir".

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub const MENU_OPEN: usize = 1;
pub const MENU_QUIT: usize = 2;

pub struct Tray {
    hwnd: HWND,
    message: u32,
    tip: String,
}

impl Tray {
    pub fn new(hwnd: HWND, message: u32, tip: &str) -> Self {
        let t = Self { hwnd, message, tip: tip.to_string() };
        t.add();
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: self.message,
            hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
            ..Default::default()
        };
        for (dst, src) in nid.szTip.iter_mut().zip(self.tip.encode_utf16().take(127)) {
            *dst = src;
        }
        nid
    }

    /// Agrega el icono (también tras reiniciarse el Explorador, mensaje "TaskbarCreated").
    pub fn add(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data());
        }
    }

    /// Menú contextual en la posición del ratón; devuelve el comando elegido (0 = ninguno).
    pub fn menu(&self) -> Result<usize> {
        unsafe {
            let menu = CreatePopupMenu()?;
            AppendMenuW(menu, MF_STRING, MENU_OPEN, w!("Abrir WinLight"))?;
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Salir"))?;
            let mut pt = POINT::default();
            GetCursorPos(&mut pt)?;
            // sin esto el menú no se cierra al hacer clic fuera
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, self.hwnd, None);
            DestroyMenu(menu)?;
            Ok(cmd.0 as usize)
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }
}
