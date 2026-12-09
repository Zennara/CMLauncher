use raw_window_handle::HasWindowHandle;
use std::sync::mpsc;
#[cfg(target_os = "linux")]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(crate) enum Attempt {
    Shown,
    Unavailable,
    Pending(Pending),
}

pub(crate) struct Pending {
    #[cfg(windows)]
    hwnd: isize,
    #[cfg(windows)]
    deadline: std::time::Instant,
    #[cfg(windows)]
    next_check: std::cell::Cell<std::time::Instant>,
    #[cfg(target_os = "linux")]
    response: mpsc::Receiver<bool>,
    #[cfg(target_os = "linux")]
    canceled: Arc<AtomicBool>,
}

impl Pending {
    pub(crate) fn try_recv(&self) -> Result<bool, mpsc::TryRecvError> {
        #[cfg(windows)]
        {
            let now = std::time::Instant::now();
            if now < self.next_check.get() {
                return Err(mpsc::TryRecvError::Empty);
            }
            self.next_check
                .set(now + std::time::Duration::from_millis(50));
            let visible = windows_pane(self.hwnd, |pane| pane.Visible().ok());
            if visible == Some(true) {
                Ok(true)
            } else if std::time::Instant::now() >= self.deadline {
                Ok(false)
            } else {
                Err(mpsc::TryRecvError::Empty)
            }
        }
        #[cfg(target_os = "linux")]
        {
            self.response.try_recv()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            Ok(false)
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Pending {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn show(
    window: &impl HasWindowHandle,
    _rect: Option<[i32; 4]>,
    _secret: bool,
) -> Attempt {
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        let Ok(handle) = window.window_handle() else {
            return Attempt::Unavailable;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Attempt::Unavailable;
        };
        let hwnd = handle.hwnd.get();
        windows_pane(hwnd, |pane| {
            let visible = pane.Visible();
            if matches!(visible, Ok(true)) {
                return Some(Attempt::Shown);
            }
            if !pane.TryShow().ok()? {
                return Some(Attempt::Unavailable);
            }
            if visible.is_err() {
                // Older Windows builds can accept TryShow without exposing Visible.
                return Some(Attempt::Shown);
            }
            Some(Attempt::Pending(Pending {
                hwnd,
                deadline: std::time::Instant::now() + std::time::Duration::from_millis(900),
                next_check: std::cell::Cell::new(std::time::Instant::now()),
            }))
        })
        .unwrap_or(Attempt::Unavailable)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        let (send, response) = mpsc::channel();
        let canceled = Arc::new(AtomicBool::new(false));
        let run = canceled.clone();
        if std::thread::Builder::new()
            .name("desktop-keyboard".into())
            .spawn(move || {
                let _ = send.send(linux_keyboard(&run));
            })
            .is_ok()
        {
            Attempt::Pending(Pending { response, canceled })
        } else {
            Attempt::Unavailable
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = window;
        Attempt::Unavailable
    }
}

#[cfg(windows)]
fn windows_pane<T>(
    hwnd: isize,
    run: impl FnOnce(&windows::UI::ViewManagement::InputPane) -> Option<T>,
) -> Option<T> {
    use windows::{
        core::factory,
        Win32::{
            Foundation::HWND,
            System::WinRT::{
                IInputPaneInterop, RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED,
            },
        },
        UI::ViewManagement::InputPane,
    };
    // Winit may already have initialized COM on this thread.
    let initialized = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_ok();
    let shown = (|| {
        let api = factory::<InputPane, IInputPaneInterop>().ok()?;
        let pane: InputPane = unsafe { api.GetForWindow(HWND(hwnd as _)) }.ok()?;
        run(&pane)
    })();
    if initialized {
        // Balance the apartment initialization after the WinRT interfaces have dropped.
        unsafe { RoUninitialize() };
    }
    shown
}

#[cfg(target_os = "linux")]
fn linux_keyboard(canceled: &AtomicBool) -> bool {
    use std::{process::Command, thread, time::Duration};
    for (service, path, interface, activate, visible) in [
        (
            "org.kde.KWin",
            "/VirtualKeyboard",
            "org.kde.kwin.VirtualKeyboard",
            "forceActivate",
            "visible",
        ),
        (
            "org.onboard.Onboard",
            "/org/onboard/Onboard/Keyboard",
            "org.onboard.Onboard.Keyboard",
            "Show",
            "Visible",
        ),
    ] {
        let call = |method: &str, args: &[&str]| {
            if canceled.load(Ordering::Relaxed) {
                return None;
            }
            Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--timeout",
                    "1",
                    "--dest",
                    service,
                    "--object-path",
                    path,
                    "--method",
                    method,
                ])
                .args(args)
                .output()
                .ok()
                .filter(|output| output.status.success())
        };
        if canceled.load(Ordering::Relaxed) {
            return false;
        }
        if call(&format!("{interface}.{activate}"), &[]).is_none() {
            continue;
        }
        for _ in 0..6 {
            let Some(output) = call("org.freedesktop.DBus.Properties.Get", &[interface, visible])
            else {
                break;
            };
            if String::from_utf8_lossy(&output.stdout).contains("<true>") {
                return true;
            }
            thread::sleep(Duration::from_millis(60));
        }
    }
    false
}
