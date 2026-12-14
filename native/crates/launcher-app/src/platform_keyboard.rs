use raw_window_handle::HasWindowHandle;
#[cfg(target_os = "linux")]
use std::sync::mpsc;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Opening,
    Visible,
    Closed,
    Unavailable,
}

/// One request per launcher window. Dropping it cancels startup or hides the pane.
pub(crate) struct SystemKeyboard {
    status: Status,
    #[cfg(windows)]
    hwnd: isize,
    #[cfg(windows)]
    deadline: Instant,
    #[cfg(windows)]
    next_check: Instant,
    #[cfg(target_os = "linux")]
    shown: mpsc::Receiver<()>,
    #[cfg(target_os = "linux")]
    reopen: mpsc::Sender<()>,
}

impl SystemKeyboard {
    pub(crate) fn opening(&self) -> bool {
        self.status == Status::Opening
    }

    pub(crate) fn reactivate(&mut self) -> bool {
        if self.opening() {
            return true;
        }
        #[cfg(windows)]
        {
            // Visible is unavailable on older systems. In that case a new
            // activation must explicitly ask Windows to show the pane again.
            match windows_pane(self.hwnd, |pane| pane.Visible().ok()) {
                Some(true) => true,
                Some(false) => {
                    self.status = Status::Closed;
                    false
                }
                None => windows_pane(self.hwnd, |pane| pane.TryShow().ok()) == Some(true),
            }
        }
        #[cfg(target_os = "linux")]
        {
            if self.reopen.send(()).is_err() {
                return false;
            }
            self.status = Status::Opening;
            true
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }

    pub(crate) fn closed(&mut self) -> bool {
        // Before consuming Back, account for a close via the pane's own button.
        #[cfg(windows)]
        {
            self.next_check = Instant::now();
        }
        self.poll() == Status::Closed
    }

    pub(crate) fn poll(&mut self) -> Status {
        if matches!(self.status, Status::Closed | Status::Unavailable) {
            return self.status;
        }
        #[cfg(windows)]
        if Instant::now() >= self.next_check {
            let now = Instant::now();
            self.next_check = now + Duration::from_millis(if self.opening() { 50 } else { 250 });
            match windows_pane(self.hwnd, |pane| pane.Visible().ok()) {
                Some(true) => self.status = Status::Visible,
                Some(false) if !self.opening() => self.status = Status::Closed,
                _ if self.opening() && now >= self.deadline => self.status = Status::Unavailable,
                _ => {}
            }
        }
        #[cfg(target_os = "linux")]
        loop {
            match self.shown.try_recv() {
                Ok(()) => self.status = Status::Visible,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = if self.opening() {
                        Status::Unavailable
                    } else {
                        Status::Closed
                    };
                    break;
                }
            }
        }
        self.status
    }
}

#[cfg(windows)]
impl Drop for SystemKeyboard {
    fn drop(&mut self) {
        if self.status != Status::Closed {
            windows_pane(self.hwnd, |pane| pane.TryHide().ok());
        }
    }
}

pub(crate) fn show(window: &impl HasWindowHandle) -> Option<SystemKeyboard> {
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let hwnd = handle.hwnd.get();
        windows_pane(hwnd, |pane| {
            let visible = pane.Visible().ok();
            if visible != Some(true) && !pane.TryShow().ok()? {
                return None;
            }
            // Older Windows builds can accept TryShow without exposing Visible.
            let now = Instant::now();
            Some(SystemKeyboard {
                hwnd,
                status: if visible == Some(false) {
                    Status::Opening
                } else {
                    Status::Visible
                },
                deadline: now + Duration::from_millis(900),
                next_check: now,
            })
        })
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        linux::show()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = window;
        None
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
mod linux;
