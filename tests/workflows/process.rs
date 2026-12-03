use crate::common::wait;
use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};

pub trait TimedOutput {
    fn timed_output(&mut self) -> io::Result<Output>;
}

impl TimedOutput for Command {
    fn timed_output(&mut self) -> io::Result<Output> {
        self.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?
            .timed_output()
    }
}

impl TimedOutput for Child {
    fn timed_output(&mut self) -> io::Result<Output> {
        fn drain(stream: Option<impl Read>) -> io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                stream.read_to_end(&mut bytes)?;
            }
            Ok(bytes)
        }
        let stdout = self.stdout.take();
        let stderr = self.stderr.take();
        std::thread::scope(|scope| {
            let out = scope.spawn(move || drain(stdout));
            let err = scope.spawn(move || drain(stderr));
            let status = wait(self)?;
            Ok(Output {
                status,
                stdout: out.join().unwrap()?,
                stderr: err.join().unwrap()?,
            })
        })
    }
}

#[cfg(unix)]
#[test]
fn a_timed_out_launcher_releases_its_descendants_output_pipes() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    use std::time::Duration;

    let home = tempfile::tempdir().unwrap();
    let mut launcher = crate::common::command("sh", home.path())
        .args(["-c", "sleep 5 & echo ready; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(launcher.stdout.take().unwrap());
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        send.send(line).unwrap();
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        send.send(rest).unwrap();
    });
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(2)).unwrap(),
        "ready\n"
    );
    let err = crate::common::wait_for(&mut launcher, Duration::from_millis(50)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert_eq!(receive.recv_timeout(Duration::from_secs(2)).unwrap(), "");
    reader.join().unwrap();
}

#[test]
fn command_line_information_and_errors_exit_before_startup() {
    let home = tempfile::tempdir().unwrap();
    for (name, exe, args) in [
        (
            "peelwell",
            env!("CARGO_BIN_EXE_peelwell"),
            vec![
                "--script",
                "--snap",
                "--size",
                "--tree",
                "--at",
                "--edit-layers",
                ".peelwell",
            ],
        ),
        (
            "peelwell-device",
            env!("CARGO_BIN_EXE_peelwell-device"),
            vec!["verify"],
        ),
        (
            "peelwell-layers",
            env!("CARGO_BIN_EXE_peelwell-layers"),
            vec!["peelwell-layers"],
        ),
        (
            "peelwell-mcp",
            env!("CARGO_BIN_EXE_peelwell-mcp"),
            vec!["--current-folder"],
        ),
        (
            "peelwell-order",
            env!("CARGO_BIN_EXE_peelwell-order"),
            vec!["export"],
        ),
    ] {
        let run = |flag| {
            crate::common::command(exe, home.path())
                .arg(flag)
                .timed_output()
                .unwrap()
        };
        let version = run("--version");
        assert!(version.status.success(), "{name}");
        assert_eq!(
            String::from_utf8_lossy(&version.stdout).trim(),
            format!("{name} {}", env!("CARGO_PKG_VERSION"))
        );
        let help = run("--help");
        assert!(help.status.success(), "{name}");
        let usage = String::from_utf8_lossy(&help.stdout);
        for arg in args {
            assert!(usage.contains(arg), "{name} help missing {arg}");
        }
        let error = run("--unrecognized-flag");
        assert_eq!(error.status.code(), Some(2), "{name}");
        assert!(
            String::from_utf8_lossy(&error.stderr).contains("--unrecognized-flag"),
            "{name}"
        );
    }
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}
