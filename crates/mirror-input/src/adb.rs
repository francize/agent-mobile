//! What we ask the adb server for. A server that is not running is never started from here.

use std::io::{Error, Result};

use agent_mobile_core::adb::{
    SYNC_DATA_MAX, encode_command, encode_data_chunk, encode_done, encode_send,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const READABLE: u32 = 0o100_644;

pub(crate) struct Adb<'a> {
    pub server: (&'a str, u16),
    pub serial: &'a str,
}

impl Adb<'_> {
    /// Output of a command that ends by itself. What it leaves running in the background
    /// gets a hang-up signal then.
    pub async fn exec(&self, command: &str) -> Result<String> {
        let mut stream = self.open(&format!("exec:{command}")).await?;
        let mut output = Vec::new();
        stream.read_to_end(&mut output).await?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    /// Fails while nobody listens under this name.
    pub async fn connect(&self, socket: &str) -> Result<TcpStream> {
        self.open(&format!("localabstract:{socket}")).await
    }

    pub async fn push(&self, data: &[u8], path: &str) -> Result<()> {
        let mut stream = self.open("sync:").await?;
        stream.write_all(&encode_send(path, READABLE)).await?;
        for chunk in data.chunks(SYNC_DATA_MAX) {
            stream.write_all(&encode_data_chunk(chunk)).await?;
        }
        stream.write_all(&encode_done(0)).await?;
        let mut answer = [0; 4];
        stream.read_exact(&mut answer).await?;
        match &answer {
            b"OKAY" => Ok(()),
            _ => Err(Error::other("the phone did not take the file")),
        }
    }

    async fn open(&self, service: &str) -> Result<TcpStream> {
        let mut stream = TcpStream::connect(self.server).await?;
        stream.set_nodelay(true)?;
        self.request(&mut stream, &format!("host:transport:{}", self.serial))
            .await?;
        self.request(&mut stream, service).await?;
        Ok(stream)
    }

    async fn request(&self, stream: &mut TcpStream, command: &str) -> Result<()> {
        stream.write_all(&encode_command(command)).await?;
        let mut status = [0; 4];
        stream.read_exact(&mut status).await?;
        if &status == b"OKAY" {
            return Ok(());
        }
        let mut length = [0; 4];
        stream.read_exact(&mut length).await?;
        let length = std::str::from_utf8(&length)
            .ok()
            .and_then(|digits| u64::from_str_radix(digits, 16).ok())
            .ok_or(std::io::ErrorKind::InvalidData)?;
        let mut reason = String::new();
        stream.take(length).read_to_string(&mut reason).await?;
        // The server likes to name the phone.
        Err(Error::other(reason.replace(self.serial, "X")))
    }
}
