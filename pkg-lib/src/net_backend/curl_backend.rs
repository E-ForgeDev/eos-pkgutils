use std::{cell::RefCell, rc::Rc};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

use crate::callback::Callback;
use crate::net_backend::DownloadBackendWriter;

use super::{DownloadBackend, DownloadError, MAX_STALLED_ATTEMPTS};

/// curl exit codes after which asking for the rest of the file makes sense: could not connect,
/// partial file, timeout, nothing received, receive error.
const RETRY: [i32; 5] = [7, 18, 28, 52, 56];

/// Network backend using external curl
#[derive(Clone, Default)]
pub struct CurlBackend;

impl DownloadBackend for CurlBackend {
    fn new() -> Result<Self, DownloadError> {
        Ok(Self)
    }

    fn download(
        &self,
        remote_path: &str,
        remote_len: Option<u64>,
        writer: &mut DownloadBackendWriter,
        callback: Rc<RefCell<dyn Callback>>,
    ) -> Result<(), DownloadError> {
        let mut callback = callback.borrow_mut();
        callback.download_start(remote_len.unwrap_or(0), remote_path);
        let mut done: u64 = 0;
        let mut stalled = 0;

        loop {
            let before = done;
            // --fail: without it a 404 page was handed over as if it were the file.
            // --speed-*: give up on a connection that sends nothing for 30 seconds.
            let mut command = Command::new("curl");
            command.args(["-sSL", "--fail", "--connect-timeout", "10"]);
            command.args(["--speed-limit", "1", "--speed-time", "30"]);
            if done > 0 {
                command.args(["--continue-at", &done.to_string()]);
            }
            let mut child = command
                .arg("--url")
                .arg(remote_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;

            let mut stdout = child.stdout.take().ok_or_else(|| {
                DownloadError::IO(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            })?;
            let mut stderr = child.stderr.take().ok_or_else(|| {
                DownloadError::IO(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            })?;

            let mut data = [0; 8192];
            loop {
                let count = stdout.read(&mut data)?;
                if count == 0 {
                    break;
                }
                writer.write_all(&data[..count])?;
                done += count as u64;
                callback.download_increment(count as u64);
            }

            let status = child.wait()?;
            if status.success() {
                writer.flush()?;
                callback.download_end();
                return Ok(());
            }

            let code = status.code().unwrap_or(0);
            stalled = if done > before { 0 } else { stalled + 1 };
            if RETRY.contains(&code) && stalled < MAX_STALLED_ATTEMPTS {
                continue;
            }

            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
            let message = String::from_utf8_lossy(&buf);
            #[cfg(feature = "library")]
            if let (22, Some(status)) = (code, http_status(&message)) {
                return Err(DownloadError::HttpStatus(status));
            }
            return Err(DownloadError::Other(format!(
                "curl exit code {code}:\n{message}"
            )));
        }
    }
}

/// The status in curl's "The requested URL returned error: 404", so that a missing file is
/// reported the same way by both backends.
#[cfg(feature = "library")]
fn http_status(message: &str) -> Option<reqwest::StatusCode> {
    let rest = message.split("returned error: ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    reqwest::StatusCode::from_u16(digits.parse().ok()?).ok()
}

#[cfg(all(test, feature = "library"))]
mod tests {
    use super::http_status;

    #[test]
    fn reads_the_status_out_of_the_curl_message() {
        let status = http_status("curl: (22) The requested URL returned error: 404 Not Found\n");
        assert_eq!(status.map(|s| s.as_u16()), Some(404));
        assert_eq!(http_status("curl: (7) Failed to connect"), None);
    }
}
