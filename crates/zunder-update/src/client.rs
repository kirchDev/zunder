use crate::{Error, Product, Version};
use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, Instant},
};

pub(crate) const METADATA: usize = 1024 * 1024;

/// Perform one HTTPS GET with certificate validation and no implicit redirects.
/// Enforce the absolute deadline through connect, headers and every body read.
/// Return Ok bodies only for a complete HTTP 200 response (signal framing errors on read).
pub trait Transport {
    type Body: Read;
    fn get(&mut self, url: &str, deadline: Instant) -> Result<Response<Self::Body>, Error>;
    fn now(&self) -> Instant {
        Instant::now()
    }
}
pub enum Response<B> {
    Ok { body: B, length: Option<u64> },
    Redirect(String),
}

pub struct Client<'a, T> {
    pub(crate) product: &'a Product,
    pub(crate) transport: T,
}

impl<'a, T: Transport> Client<'a, T> {
    pub fn new(product: &'a Product, transport: T) -> Self {
        Self { product, transport }
    }

    pub fn latest(&mut self) -> Result<Version, Error> {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
        }
        let url = format!(
            "https://api.github.com/repos/{}/releases/latest",
            self.product.repo
        );
        let deadline = self.transport.now() + Duration::from_secs(5);
        let bytes = self.read(url, METADATA, deadline)?;
        let release: Release =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidIdentity)?;
        release
            .tag_name
            .strip_prefix(&self.product.prefix)
            .and_then(|v| v.parse().ok())
            .ok_or(Error::InvalidIdentity)
    }

    pub(crate) fn read(
        &mut self,
        mut url: String,
        limit: usize,
        deadline: Instant,
    ) -> Result<Vec<u8>, Error> {
        for hop in 0..=5 {
            if self.transport.now() >= deadline {
                return Err(if hop == 0 {
                    Error::NotStarted
                } else {
                    Error::Timeout
                });
            }
            let response = self.transport.get(&url, deadline).map_err(|e| match e {
                Error::NotStarted if hop != 0 => Error::Transport,
                other => other,
            })?;
            match response {
                Response::Redirect(location) => {
                    let host = location
                        .strip_prefix("https://")
                        .and_then(|s| s.split_once('/'))
                        .map(|(h, _)| h);
                    if !matches!(
                        host,
                        Some(
                            "api.github.com"
                                | "github.com"
                                | "objects.githubusercontent.com"
                                | "release-assets.githubusercontent.com"
                        )
                    ) || location
                        .bytes()
                        .any(|b| !b.is_ascii_graphic() || b == b'\\')
                    {
                        return Err(Error::Transport);
                    }
                    url = location;
                }
                Response::Ok { mut body, length } => {
                    if length.is_some_and(|n| n > limit as u64) {
                        return Err(Error::TooLarge);
                    }
                    let mut data = Vec::new();
                    let mut chunk = [0; 8192];
                    loop {
                        if self.transport.now() >= deadline {
                            return Err(Error::Timeout);
                        }
                        let remaining = chunk.len().min(limit + 1 - data.len());
                        let read = body.read(&mut chunk[..remaining])?;
                        if self.transport.now() >= deadline {
                            return Err(Error::Timeout);
                        }
                        if read == 0 {
                            break;
                        }
                        data.extend_from_slice(&chunk[..read]);
                        if data.len() > limit {
                            return Err(Error::TooLarge);
                        }
                    }
                    if length.is_some_and(|n| n != data.len() as u64) {
                        return Err(Error::Truncated);
                    }
                    return Ok(data);
                }
            }
        }
        Err(Error::Transport)
    }
}
