//! The shared deadline and output cap for CLI calls and HTTP bodies. Output is
//! bounded before allocation or parsing, including CLI stderr, and a failed,
//! timed-out or oversized call returns an error instead of partial output.
use std::{
    io::Read,
    process::{Command, Output, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
const MAX_BYTES: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
pub(crate) fn body(reader: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Integration returned an unreadable response".to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Integration response exceeds the 4 MiB limit".into());
    }
    String::from_utf8(bytes).map_err(|_| "Integration returned invalid UTF-8".into())
}
enum Chunk {
    Data(bool, Vec<u8>),
    End,
    Error(String),
}
fn drain(mut reader: impl Read, stderr: bool, tx: mpsc::SyncSender<Chunk>) {
    let mut buffer = [0; 8192];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => {
                let _ = tx.send(Chunk::End);
                return;
            }
            Ok(n) => {
                if tx.send(Chunk::Data(stderr, buffer[..n].to_vec())).is_err() {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Chunk::Error(e.to_string()));
                return;
            }
        }
    }
}
/// What the child sees on stdin.
pub(crate) enum Stdin {
    /// `/dev/null`.
    Null,
    /// A pipe, closed right after spawn so the child reads EOF. Some CLIs
    /// behave differently when stdin is not a pipe.
    Pipe,
}
/// Runs `command` within the shared deadline and output cap. `label` names the
/// tool in errors, such as "GitHub CLI".
pub(crate) fn output(command: &mut Command, label: &str, stdin: Stdin) -> Result<Output, String> {
    output_within(command, label, stdin, TIMEOUT)
}
fn output_within(
    command: &mut Command,
    label: &str,
    stdin: Stdin,
    timeout: Duration,
) -> Result<Output, String> {
    crate::process::isolate(command);
    command
        .stdin(match stdin {
            Stdin::Null => Stdio::null(),
            Stdin::Pipe => Stdio::piped(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    drop(child.stdin.take());
    let (tx, rx) = mpsc::sync_channel(4);
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{label} stdout is unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("{label} stderr is unavailable"))?;
    std::thread::spawn({
        let tx = tx.clone();
        move || drain(stdout, false, tx)
    });
    std::thread::spawn(move || drain(stderr, true, tx));
    let started = Instant::now();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut ended = 0;
    let result = loop {
        if started.elapsed() >= timeout {
            break Err(format!("{label} timed out"));
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Chunk::Data(stderr, bytes)) => {
                if out.len() + err.len() + bytes.len() > MAX_BYTES {
                    break Err(format!("{label} output exceeds the 4 MiB limit"));
                }
                if stderr {
                    err.extend(bytes);
                } else {
                    out.extend(bytes);
                }
            }
            Ok(Chunk::End) => ended += 1,
            Ok(Chunk::Error(error)) => break Err(error),
            Err(mpsc::RecvTimeoutError::Disconnected) if ended < 2 => {
                break Err(format!("{label} output closed unexpectedly"))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if ended == 2 {
            match child.try_wait() {
                Ok(Some(status)) => {
                    break Ok(Output {
                        status,
                        stdout: out,
                        stderr: err,
                    })
                }
                Ok(None) => {}
                Err(error) => break Err(error.to_string()),
            }
        }
    };
    if result.is_err() {
        crate::process::terminate(&mut child);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn response_limits_apply_before_parsing_and_reject_partial_utf8() {
        assert_eq!(body("🙂".as_bytes()).unwrap(), "🙂");
        assert!(body(std::io::repeat(b'x').take(MAX_BYTES as u64 + 100))
            .unwrap_err()
            .contains("4 MiB"));
        assert!(body(&[0xff][..]).is_err());
    }
    #[test]
    fn errors_name_the_tool() {
        for redirect in ["", " >&2"] {
            let mut noisy = Command::new("/bin/sh");
            noisy.args([
                "-c",
                &format!("while :; do printf '%020000d'{redirect} 0; done"),
            ]);
            assert_eq!(
                output(&mut noisy, "Test CLI", Stdin::Null).unwrap_err(),
                "Test CLI output exceeds the 4 MiB limit"
            );
        }
    }
    #[test]
    fn a_deadline_names_the_tool_whatever_the_call_was() {
        // Writes run through here too, so the message says nothing about looking anything up.
        let mut slow = Command::new("/bin/sh");
        slow.args(["-c", "exec sleep 30"]);
        assert_eq!(
            output_within(&mut slow, "Obsidian CLI", Stdin::Null, Duration::ZERO).unwrap_err(),
            "Obsidian CLI timed out"
        );
    }
    #[test]
    fn pipe_stdin_is_a_fifo_and_null_is_not() {
        let probe = || {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "[ -p /dev/stdin ] && echo pipe || echo other"]);
            command
        };
        assert_eq!(
            output(&mut probe(), "Probe", Stdin::Pipe).unwrap().stdout,
            b"pipe\n"
        );
        assert_eq!(
            output(&mut probe(), "Probe", Stdin::Null).unwrap().stdout,
            b"other\n"
        );
    }
    #[test]
    fn pipe_stdin_reaches_eof_so_a_reader_exits() {
        let output = output(&mut Command::new("cat"), "Cat", Stdin::Pipe).unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty());
    }
}
