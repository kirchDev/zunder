use flate2::{Compression, write::GzEncoder};
use minisign::{KeyAlgorithm, KeyPair};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use zunder_update::{Error, Product, Response, Transport, Version};

type Assets = HashMap<String, Vec<u8>>;

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A private release server. Pass a mutable borrow as the update client's transport.
pub struct Release {
    addr: SocketAddr,
    public: String,
    stop: Sender<()>,
    worker: Option<JoinHandle<()>>,
}
impl Release {
    pub fn serve(
        repo: &str,
        bin: &str,
        target: &str,
        prefix: &str,
        version: &str,
        executable: &[u8],
    ) -> Result<Self, Error> {
        Product::new(repo, bin, target, prefix)?;
        let version: Version = version.parse().map_err(|_| Error::InvalidIdentity)?;
        let tag = format!("{prefix}{version}");
        let mut files = Assets::new();
        files.insert(
            format!("https://api.github.com/repos/{repo}/releases/latest"),
            serde_json::json!({"tag_name":tag}).to_string().into_bytes(),
        );
        let name = format!("{bin}-{target}.tar.gz");
        let path = if target.split('-').any(|s| s == "windows") {
            format!("{bin}.exe")
        } else {
            bin.to_owned()
        };
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(executable.len() as u64);
        tar.append_data(&mut header, path, executable)?;
        let archive = tar.into_inner()?.finish()?;
        let sums = format!("{}  {name}\n", digest(&archive));
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
            .map_err(|_| Error::InvalidIdentity)?;
        for (file, data) in [(name.as_str(), archive), ("SHA256SUMS", sums.into_bytes())] {
            let url = format!("https://github.com/{repo}/releases/download/{tag}/{file}");
            let comment = format!("{bin} tag={tag} file={file} sha256={}", digest(&data));
            let sig = minisign::sign(
                Some(&keys.pk),
                &keys.sk,
                data.as_slice(),
                Some(&comment),
                None,
            )
            .map_err(|_| Error::Signature(file.into()))?;
            files.insert(format!("{url}.sig"), sig.to_string().into_bytes());
            files.insert(url, data);
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new().spawn(move || {
            while rx.try_recv().is_err() {
                match listener.accept() {
                    Ok((socket, _)) => {
                        let _ = respond(socket, &files);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        if rx.recv_timeout(Duration::from_millis(2)).is_ok() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })?;
        Ok(Self {
            addr,
            public: keys.pk.to_base64(),
            stop,
            worker: Some(worker),
        })
    }
    pub fn public_key(&self) -> &str {
        &self.public
    }
    pub fn address(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn respond(mut socket: TcpStream, files: &Assets) -> io::Result<()> {
    let limit = Duration::from_secs(1);
    socket.set_read_timeout(Some(limit))?;
    socket.set_write_timeout(Some(limit))?;
    let mut request = String::new();
    let mut reader = BufReader::new((&socket).take(4096));
    reader.read_line(&mut request)?;
    let mut end = String::new();
    reader.read_line(&mut end)?;
    let asset = request
        .strip_prefix("GET ")
        .and_then(|r| r.strip_suffix(" HTTP/1.0\r\n"))
        .and_then(|url| files.get(url));
    if let Some(body) = asset
        && end == "\r\n"
    {
        write!(
            socket,
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )?;
        socket.write_all(body)
    } else {
        socket.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n")
    }
}

// Absolute-form requests let the fixture check the exact production URL without DNS or TLS.
impl Transport for &mut Release {
    type Body = BufReader<TcpStream>;
    fn get(&mut self, url: &str, deadline: Instant) -> Result<Response<Self::Body>, Error> {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(2));
        let mut socket = TcpStream::connect_timeout(&self.addr, timeout)?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
        write!(socket, "GET {url} HTTP/1.0\r\n\r\n")?;
        let mut body = BufReader::new(socket);
        let mut header = String::new();
        for _ in 0..3 {
            if body.read_line(&mut header)? == 0 {
                return Err(Error::Transport);
            }
        }
        let length = header
            .strip_prefix("HTTP/1.0 200 OK\r\nContent-Length: ")
            .and_then(|s| s.strip_suffix("\r\n\r\n"))
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Transport)?;
        Ok(Response::Ok {
            length: Some(length),
            body,
        })
    }
}
