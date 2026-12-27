//! A WebSocket as two channels of text: dropping either closes it, and the receiver ends when the other side goes.
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub enum Incoming {
    Text(String),
    /// The other side said why it leaves.
    Closed(u16, String),
}

pub async fn open(url: &str) -> Result<(UnboundedSender<String>, UnboundedReceiver<Incoming>), String> {
    let connecting = tokio::time::timeout(std::time::Duration::from_secs(10), connect_async(url));
    let (mut ws, _) = connecting.await.map_err(|_| "timeout")?.map_err(|e| e.to_string())?;
    let (out, mut outgoing) = unbounded_channel::<String>();
    let (incoming, inbox) = unbounded_channel();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                text = outgoing.recv() => match text {
                    Some(text) => if ws.send(Message::text(text)).await.is_err() { break },
                    None => break,
                },
                msg = ws.next() => match msg {
                    Some(Ok(Message::Text(t))) => if incoming.send(Incoming::Text(t.to_string())).is_err() { break },
                    Some(Ok(Message::Close(why))) => {
                        if let Some(why) = why {
                            let _ = incoming.send(Incoming::Closed(why.code.into(), why.reason.to_string()));
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                },
            }
        }
        let _ = ws.close(None).await;
    });
    Ok((out, inbox))
}
