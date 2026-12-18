//! Keep the game as the child CMLauncher tracks. A separate console receives
//! its output even if the user closes the launcher as soon as play begins.
use std::{
    io,
    process::{Child, Command},
};

#[cfg(windows)]
use std::{os::windows::process::CommandExt, process::Stdio};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn spawn(mut game: Command, show_console: bool) -> io::Result<Child> {
    #[cfg(windows)]
    {
        // Also suppress the implicit console of older Redux builds.
        game.creation_flags(CREATE_NO_WINDOW);
        if show_console {
            let mut console = Command::new(std::env::current_exe()?);
            console
                .arg("--game-console")
                .creation_flags(CREATE_NO_WINDOW);
            pipe_output(&mut game, &mut console)?;
        }
    }
    #[cfg(not(windows))]
    let _ = show_console;
    game.spawn()
}

#[cfg(windows)]
fn pipe_output(game: &mut Command, console: &mut Command) -> io::Result<Child> {
    let (read, write) = io::pipe()?;
    // Do not pass the game path or arguments through a shell. Only stdout and
    // stderr go to the reader. The last writer closing ends the console.
    game.stdout(write.try_clone()?).stderr(write);
    console
        .stdin(read)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

// Windows terminates the process attached to a console when its X is clicked.
// Keep the read end of the game's pipe in a separate, windowless process so
// closing the viewer cannot break an in-flight game write or crash the game.
#[cfg(windows)]
pub(crate) fn relay() -> anyhow::Result<()> {
    let mut viewer = Command::new(std::env::current_exe()?);
    viewer.arg("--game-console-window");
    relay_to(&mut viewer)
}

#[cfg(windows)]
fn relay_to(viewer: &mut Command) -> anyhow::Result<()> {
    viewer
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut window = viewer.spawn().ok();
    let mut input = io::stdin().lock();
    if let Some(mut output) = window.as_mut().and_then(|v| v.stdin.take()) {
        use std::io::Write;
        // Text selection can suspend the Windows console indefinitely. Keep
        // draining the game independently, with at most 1 MiB of queued text.
        let (tx, rx) = std::sync::mpsc::sync_channel::<(bool, Vec<u8>)>(128);
        let writer = std::thread::spawn(move || -> io::Result<()> {
            for (skipped, bytes) in rx {
                if skipped {
                    output.write_all(
                        b"\r\n[CMLauncher] Output skipped while the console was paused.\r\n",
                    )?;
                }
                output.write_all(&bytes)?;
            }
            Ok(())
        });
        drain_output(&mut input, tx)?;
        let _ = writer.join();
    } else {
        io::copy(&mut input, &mut io::sink())?;
    }
    if let Some(mut viewer) = window {
        let _ = viewer.wait();
    }
    Ok(())
}

#[cfg(windows)]
fn drain_output(
    input: &mut impl io::Read,
    queue: std::sync::mpsc::SyncSender<(bool, Vec<u8>)>,
) -> io::Result<()> {
    use std::sync::mpsc::TrySendError;
    let mut buffer = [0u8; 8192];
    let mut skipped = false;
    loop {
        let n = match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            n => n?,
        };
        match queue.try_send((skipped, buffer[..n].to_vec())) {
            Ok(()) => skipped = false,
            Err(TrySendError::Full(_)) => skipped = true,
            Err(TrySendError::Disconnected(_)) => {
                io::copy(input, &mut io::sink())?;
                return Ok(());
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn show() -> anyhow::Result<()> {
    use std::os::windows::io::AsHandle;
    use windows::{
        core::w,
        Win32::System::Console::{AllocConsole, SetConsoleOutputCP, SetConsoleTitleW},
    };

    // AllocConsole can replace the standard handles. Keep a separate copy
    // of the pipe and write to the console directly, including for GUI games.
    let mut input = std::fs::File::from(io::stdin().as_handle().try_clone_to_owned()?);
    unsafe {
        AllocConsole()?;
        SetConsoleOutputCP(65001)?;
        SetConsoleTitleW(w!("CMLauncher - Game Console"))?;
    }
    let mut screen = std::fs::OpenOptions::new().write(true).open("CONOUT$")?;
    io::copy(&mut input, &mut screen)?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    // These subprocesses run without consoles, independent of the real launcher UI.
    #[test]
    fn console_fixture() {
        match std::env::var("CM_TEST_CONSOLE_PIPE").as_deref() {
            Ok("game") => {
                io::stdout().write_all(b"normal output\n").unwrap();
                io::stderr().write_all(b"error output\n").unwrap();
            }
            Ok("many") => {
                // More than a pipe buffer after the viewer has closed.
                io::stdout().write_all(&[b'x'; 256 * 1024]).unwrap();
                io::stderr().write_all(b"still open").unwrap();
            }
            Ok("early-close") => relay_to(&mut fixture("empty")).unwrap(),
            Ok("reader") => {
                let mut bytes = String::new();
                io::stdin().read_to_string(&mut bytes).unwrap();
                assert!(bytes.contains("normal output") && bytes.contains("error output"));
            }
            _ => {}
        }
    }

    fn fixture(role: &str) -> Command {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "game_console::tests::console_fixture",
                "--nocapture",
            ])
            .env("CM_TEST_CONSOLE_PIPE", role)
            .creation_flags(CREATE_NO_WINDOW);
        child
    }

    #[test]
    fn a_paused_console_cannot_block_game_writes() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut bytes = io::repeat(42).take(2 * 1024 * 1024);
        drain_output(&mut bytes, tx).unwrap();
        assert_eq!(bytes.limit(), 0);
        assert_eq!(rx.into_iter().count(), 1);
    }

    #[test]
    fn closing_the_viewer_does_not_break_game_output() {
        run_fixture("many", "early-close");
    }

    #[test]
    fn both_channels_survive_launcher_handle_drop_and_close_at_game_exit() {
        run_fixture("game", "reader");
    }

    fn run_fixture(writer: &str, reader: &str) {
        let mut game = fixture(writer);
        let mut reader = pipe_output(&mut game, &mut fixture(reader)).unwrap();
        let mut child = game.spawn().unwrap();
        drop(game);
        assert!(child.wait().unwrap().success());
        assert!(reader.wait().unwrap().success());
    }
}
