//! A test's word that a command's processes are gone, the same on every
//! system: a socket the shell opens before it runs anything else, which all it
//! starts inherit, and which closes when the last of them has gone.

use std::io;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::net::{TcpListener, TcpStream};

/// How long a shell is given to connect, or its processes to go: only a
/// failing test waits this long.
const LIMIT: Duration = Duration::from_secs(30);

/// How long [`Witness::held`] listens for the close.
const LOOK: Duration = Duration::from_millis(200);

/// One command's witness: [`Self::line`] goes in front of the script.
#[derive(Debug)]
pub struct Witness {
    listener: TcpListener,
    port: u16,
    held: Option<TcpStream>,
}

impl Witness {
    /// # Errors
    ///
    /// No loopback port could be opened.
    pub async fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            port,
            held: None,
        })
    }

    /// The line of a bash script that opens the socket.
    #[must_use]
    pub fn line(&self) -> String {
        format!("exec 3<>/dev/tcp/127.0.0.1/{}", self.port)
    }

    /// Wait until a shell has run [`Self::line`].
    ///
    /// # Errors
    ///
    /// None did within [`LIMIT`].
    pub async fn arrived(&mut self) -> io::Result<()> {
        if self.held.is_none() {
            let (stream, _) = tokio::time::timeout(LIMIT, self.listener.accept()).await??;
            self.held = Some(stream);
        }
        Ok(())
    }

    /// Wait until a process of the command has written to the socket
    /// (`echo >&3`): the script has got that far.
    ///
    /// # Errors
    ///
    /// None did within [`LIMIT`].
    pub async fn said(&mut self) -> io::Result<()> {
        self.arrived().await?;
        if let Some(stream) = self.held.as_mut() {
            tokio::time::timeout(LIMIT, stream.read_exact(&mut [0u8; 1])).await??;
        }
        Ok(())
    }

    /// Whether a process of the command that ran the line is still there.
    ///
    /// # Errors
    ///
    /// As [`Self::arrived`].
    pub async fn held(&mut self) -> io::Result<bool> {
        self.arrived().await?;
        Ok(tokio::time::timeout(LOOK, self.closed()).await.is_err())
    }

    /// Wait until no process of the command that ran the line is left.
    ///
    /// # Errors
    ///
    /// One still was after [`LIMIT`].
    pub async fn gone(&mut self) -> io::Result<()> {
        self.arrived().await?;
        tokio::time::timeout(LIMIT, self.closed()).await?;
        Ok(())
    }

    /// Read until the other end is closed, or reset, as the end of a killed
    /// process can be.
    async fn closed(&mut self) {
        let mut byte = [0u8; 64];
        if let Some(stream) = self.held.as_mut() {
            while matches!(stream.read(&mut byte).await, Ok(read) if read > 0) {}
        }
    }
}
