use super::{mpsc, Status, SystemKeyboard};
use std::{sync::Mutex, thread, time::Duration};

pub(super) fn show() -> Option<SystemKeyboard> {
    let (notify, shown) = mpsc::channel();
    let (reopen, requests) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-keyboard".into())
        .spawn(move || {
            // Both services are desktop-wide. Finish any prior Hide before the next Show.
            static KEYBOARD: Mutex<()> = Mutex::new(());
            let _guard = KEYBOARD.lock().unwrap();
            run(notify, requests, call);
        })
        .ok()?;
    Some(SystemKeyboard {
        status: Status::Opening,
        shown,
        reopen,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Provider {
    KWin,
    Onboard,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Show,
    Visible,
    Hide,
}

fn call(provider: Provider, action: Action) -> bool {
    let (service, path, interface, show, visible) = match provider {
        Provider::KWin => (
            "org.kde.KWin",
            "/VirtualKeyboard",
            "org.kde.kwin.VirtualKeyboard",
            "forceActivate",
            "visible",
        ),
        Provider::Onboard => (
            "org.onboard.Onboard",
            "/org/onboard/Onboard/Keyboard",
            "org.onboard.Onboard.Keyboard",
            "Show",
            "Visible",
        ),
    };
    let mut cmd = std::process::Command::new("gdbus");
    cmd.args([
        "call",
        "--session",
        "--timeout",
        "1",
        "--dest",
        service,
        "--object-path",
        path,
        "--method",
    ]);
    match action {
        Action::Show => cmd.arg(format!("{interface}.{show}")),
        Action::Visible => cmd.args(["org.freedesktop.DBus.Properties.Get", interface, visible]),
        Action::Hide if provider == Provider::KWin => cmd.args([
            "org.freedesktop.DBus.Properties.Set",
            interface,
            "active",
            "<false>",
        ]),
        Action::Hide => cmd.arg(format!("{interface}.Hide")),
    };
    cmd.output().is_ok_and(|output| {
        output.status.success()
            && (action != Action::Visible
                || String::from_utf8_lossy(&output.stdout).contains("<true>"))
    })
}

fn run(
    notify: mpsc::Sender<()>,
    requests: mpsc::Receiver<()>,
    mut call: impl FnMut(Provider, Action) -> bool,
) {
    use mpsc::RecvTimeoutError::{Disconnected, Timeout};
    let canceled = |delay| matches!(requests.recv_timeout(delay), Err(Disconnected));
    for provider in [Provider::KWin, Provider::Onboard] {
        'activate: loop {
            if canceled(Duration::ZERO) {
                return;
            }
            if !call(provider, Action::Show) {
                break;
            }
            let visible = (0..6).any(|attempt| {
                let delay = if attempt == 0 {
                    Duration::ZERO
                } else {
                    Duration::from_millis(60)
                };
                !canceled(delay) && call(provider, Action::Visible)
            });
            if !visible {
                // Retract an unconfirmed Show before trying the next provider.
                call(provider, Action::Hide);
                break;
            }
            if notify.send(()).is_err() {
                call(provider, Action::Hide);
                return;
            }
            loop {
                match requests.recv_timeout(Duration::from_millis(700)) {
                    Ok(()) => continue 'activate,
                    Err(Disconnected) => {
                        call(provider, Action::Hide);
                        return;
                    }
                    // Closing the panel directly should not trigger fallback.
                    Err(Timeout) if !call(provider, Action::Visible) => return,
                    Err(Timeout) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;
    use Provider::*;

    #[test]
    fn cancel_during_startup_retracts_only_the_requested_panel() {
        let (notify, shown) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        let mut cancel = Some(cancel);
        let mut calls = vec![];
        run(notify, stop, |provider, action| {
            calls.push((provider, action));
            if action == Show {
                drop(cancel.take());
            }
            true
        });
        assert_eq!(calls, [(KWin, Show), (KWin, Hide)]);
        assert!(shown.try_recv().is_err());
    }

    #[test]
    fn back_closes_the_provider_that_confirmed_visibility() {
        let (notify, shown) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        let mut cancel = Some(cancel);
        let mut calls = vec![];
        run(notify, stop, |provider, action| {
            calls.push((provider, action));
            if action == Visible {
                drop(cancel.take());
            }
            provider == Onboard
        });
        assert_eq!(
            calls,
            [
                (KWin, Show),
                (Onboard, Show),
                (Onboard, Visible),
                (Onboard, Hide)
            ]
        );
        assert!(shown.try_recv().is_ok());
    }

    #[test]
    fn another_activation_reopens_the_panel_before_the_next_visibility_poll() {
        let (notify, shown) = mpsc::channel();
        let (reopen, requests) = mpsc::channel();
        let mut reopen = Some(reopen);
        let mut calls = vec![];
        run(notify, requests, |_, action| {
            calls.push(action);
            if action == Visible {
                if calls.len() == 2 {
                    reopen.as_ref().unwrap().send(()).unwrap();
                } else {
                    drop(reopen.take());
                }
            }
            true
        });
        assert_eq!(calls, [Show, Visible, Show, Visible, Hide]);
        assert_eq!(shown.try_iter().count(), 2);
    }

    #[test]
    fn closing_the_desktop_panel_is_distinct_from_a_failed_launch() {
        for opened in [false, true] {
            let (notify, shown) = mpsc::channel();
            let (keep_open, _stop) = mpsc::channel();
            let mut keyboard = SystemKeyboard {
                status: Status::Opening,
                shown,
                reopen: keep_open,
            };
            if opened {
                notify.send(()).unwrap();
                assert_eq!(keyboard.poll(), Status::Visible);
            }
            drop(notify);
            assert_eq!(
                keyboard.poll(),
                if opened {
                    Status::Closed
                } else {
                    Status::Unavailable
                }
            );
        }
    }
}
