use std::{
    cell::RefCell,
    io::{Read, Write},
    rc::Rc,
    thread::sleep,
    time::Duration,
};

use super::{Callback, DownloadBackend, DownloadError, MAX_STALLED_ATTEMPTS};
use crate::net_backend::DownloadBackendWriter;
use reqwest::{
    blocking::{Client, Response},
    header::{ETAG, IF_RANGE, RANGE},
    StatusCode,
};

/// Network backend
#[derive(Clone)]
pub struct ReqwestBackend {
    client: Client,
}

impl ReqwestBackend {
    /// Ask for the file, or for what is left of it after `offset` bytes.
    fn request(
        &self,
        url: &str,
        offset: u64,
        etag: Option<&str>,
    ) -> Result<Response, reqwest::Error> {
        let mut request = self.client.get(url);
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
            // The server then sends the whole file if it changed in the meantime.
            if let Some(etag) = etag {
                request = request.header(IF_RANGE, etag);
            }
        }
        request.send()?.error_for_status()
    }
}

impl DownloadBackend for ReqwestBackend {
    fn new() -> Result<Self, DownloadError> {
        let client = Client::builder()
            .connect_timeout(Duration::new(5, 0))
            .build()?;
        Ok(Self { client })
    }

    fn download(
        &self,
        remote_path: &str,
        remote_len: Option<u64>,
        writer: &mut DownloadBackendWriter,
        callback: Rc<RefCell<dyn Callback>>,
    ) -> Result<(), DownloadError> {
        let mut callback = callback.borrow_mut();
        let mut done: u64 = 0;
        let mut etag: Option<String> = None;
        let mut stalled = 0;
        let mut started = false;
        let mut data = [0; 8192];

        // Each pass continues where the previous one broke off. Whatever ends up in the file is
        // still checked against the signed index, so a resumed download is trusted no more than
        // a whole one.
        loop {
            let before = done;
            let error = match self.request(remote_path, done, etag.as_deref()) {
                Ok(mut resp) => {
                    if !started {
                        callback.download_start(remote_len.unwrap_or(0), remote_path);
                        started = true;
                    }
                    // A server that ignores the range starts over; skip what is already here.
                    let mut skip = if resp.status() == StatusCode::PARTIAL_CONTENT {
                        0
                    } else {
                        done
                    };
                    let new_etag = resp
                        .headers()
                        .get(ETAG)
                        .and_then(|v| v.to_str().ok())
                        .filter(|v| !v.starts_with("W/"))
                        .map(String::from);
                    if skip > 0 && etag != new_etag {
                        return Err(DownloadError::Other(format!(
                            "{remote_path} changed on the server during the download"
                        )));
                    }
                    etag = new_etag;
                    loop {
                        match resp.read(&mut data) {
                            Ok(0) => {
                                writer.flush()?;
                                callback.download_end();
                                return Ok(());
                            }
                            Ok(count) => {
                                let old = skip.min(count as u64) as usize;
                                skip -= old as u64;
                                writer.write_all(&data[old..count])?;
                                done += (count - old) as u64;
                                callback.download_increment((count - old) as u64);
                            }
                            Err(err) => break DownloadError::IO(err),
                        }
                    }
                }
                // The server answered and said no. Asking again would not change that.
                Err(err) if err.is_status() || err.is_builder() => return Err(err.into()),
                Err(err) => err.into(),
            };

            stalled = if done > before { 0 } else { stalled + 1 };
            if stalled >= MAX_STALLED_ATTEMPTS {
                return Err(error);
            }
            sleep(Duration::from_millis(500 * (stalled as u64 + 1)));
        }
    }
}
