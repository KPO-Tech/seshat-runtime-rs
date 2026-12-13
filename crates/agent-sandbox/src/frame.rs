//! The sidecar's framing: a 4-byte big-endian length, then that many bytes of JSON.

use serde_json::Value;
use seshat_core_types::{Error, ErrorKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// The largest frame either side accepts.
pub(crate) const MAX_FRAME: usize = 8 * 1024 * 1024;

fn broken(message: String) -> Error {
    Error::new(ErrorKind::Unavailable, message)
}

/// Writes one frame.
pub(crate) async fn write(out: &mut (impl AsyncWrite + Unpin), message: &Value) -> seshat_core_types::Result<()> {
    let body = message.to_string();
    let length = u32::try_from(body.len()).map_err(|_| broken("a frame too large to send".to_owned()))?;
    let mut bytes = Vec::with_capacity(4 + body.len());
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body.as_bytes());
    out.write_all(&bytes)
        .await
        .map_err(|error| broken(format!("the sandbox pipe failed: {error}")))?;
    out.flush()
        .await
        .map_err(|error| broken(format!("the sandbox pipe failed: {error}")))
}

/// Reads one frame; `None` at a clean end.
pub(crate) async fn read(input: &mut (impl AsyncRead + Unpin)) -> seshat_core_types::Result<Option<Value>> {
    let mut length = [0_u8; 4];
    match input.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(broken(format!("the sandbox pipe failed: {error}"))),
    }
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(broken(format!("the sandbox sent a frame of {length} bytes")));
    }
    let mut body = vec![0; length];
    input
        .read_exact(&mut body)
        .await
        .map_err(|error| broken(format!("the sandbox pipe failed: {error}")))?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| broken(format!("the sandbox sent a frame that is not JSON: {error}")))
}

/// Reads every frame into `frames`, until the end or the first error (sent too).
pub(crate) async fn read_all(
    mut input: impl AsyncRead + Unpin,
    frames: mpsc::Sender<seshat_core_types::Result<Value>>,
) {
    loop {
        match read(&mut input).await {
            Ok(Some(frame)) => {
                if frames.send(Ok(frame)).await.is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                let _ = frames.send(Err(error)).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MAX_FRAME, read, write};

    #[tokio::test]
    async fn frames_round_trip_and_bad_lengths_are_refused() {
        let mut bytes = Vec::new();
        write(&mut bytes, &json!({"type": "cancel"})).await.unwrap();
        assert_eq!(&bytes[..4], &[0, 0, 0, 17]);
        assert_eq!(
            read(&mut bytes.as_slice()).await.unwrap(),
            Some(json!({"type": "cancel"}))
        );
        assert_eq!(read(&mut [].as_slice()).await.unwrap(), None);
        let too_big = u32::try_from(MAX_FRAME + 1).unwrap().to_be_bytes();
        assert!(
            read(&mut too_big.as_slice())
                .await
                .unwrap_err()
                .message()
                .contains("frame of")
        );
        assert!(read(&mut [0_u8, 0, 0, 0].as_slice()).await.is_err());
    }
}
