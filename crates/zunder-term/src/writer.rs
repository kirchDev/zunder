use std::io::{self, ErrorKind, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Complete,
    /// Stdout broke. Continue the command with its own status. A protocol
    /// reply without a complete write and flush remains invalid.
    Closed,
}

/// Keep one writer for the lifetime of each stream, including its final flush.
pub struct CheckedWriter<W> {
    stream: Stream,
    inner: W,
    closed: bool,
}

impl<W: Write> CheckedWriter<W> {
    pub fn new(stream: Stream, inner: W) -> Self {
        Self {
            stream,
            inner,
            closed: false,
        }
    }

    pub fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<Delivery> {
        self.send(|writer| {
            while !bytes.is_empty() {
                match writer.write(bytes) {
                    Ok(0) => return Err(ErrorKind::WriteZero.into()),
                    Ok(n) => bytes = bytes.get(n..).ok_or(ErrorKind::InvalidData)?,
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(err) => return Err(err),
                }
            }
            Ok(())
        })
    }

    pub fn flush(&mut self) -> io::Result<Delivery> {
        self.send(Write::flush)
    }

    fn send(&mut self, operation: impl FnOnce(&mut W) -> io::Result<()>) -> io::Result<Delivery> {
        if self.closed {
            return Ok(Delivery::Closed);
        }
        match operation(&mut self.inner) {
            Ok(()) => Ok(Delivery::Complete),
            Err(err) if self.stream == Stream::Stdout && err.kind() == ErrorKind::BrokenPipe => {
                self.closed = true;
                Ok(Delivery::Closed)
            }
            Err(err) => Err(err),
        }
    }
}
