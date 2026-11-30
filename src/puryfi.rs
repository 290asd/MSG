// Beta (131): pictures censored by PuryFi, the browser extension (0.8.6 or newer), with MSG as its WebSocket
// plugin. MSG listens on this computer only; PuryFi connects once the address is registered in its options (Plugins ›
// Register new plugin › WebSocket) and it has let MSG process media. Each picture then goes there and comes back
// censored (censorStaticMedia). The messages are msgpack maps: a request {type, payload, responseId}, its answer
// {payload, responseId}.
use rmpv::Value;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::{Message, WebSocket};

/// The one permission MSG asks of PuryFi: to have it scan and censor pictures.
const INTENT: &str = "requestMediaProcesses";

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    /// Listening, and PuryFi hasn't connected.
    Waiting,
    /// PuryFi (this version) is connected but hasn't let MSG censor yet.
    Asking(String),
    /// Censoring with PuryFi (this version).
    Ready(String),
    /// Couldn't listen (the port is taken, say).
    Failed(String),
}

type Reply = tokio::sync::oneshot::Sender<Result<Vec<u8>, String>>;

static STATUS: Mutex<Status> = Mutex::new(Status::Off);
static REQUESTS: OnceLock<Sender<(Vec<u8>, Reply)>> = OnceLock::new();

pub fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

fn set_status(status: Status, wake: &dyn Fn()) {
    *STATUS.lock().unwrap() = status;
    wake();
}

/// Starts listening on this computer (once a run; the port is read then). `wake` repaints the window when the
/// status changes. Gives the port, which is a free one for 0.
pub fn start(port: u16, wake: Arc<dyn Fn() + Send + Sync>) -> Option<u16> {
    let (tx, rx) = channel();
    REQUESTS.set(tx).ok()?;
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            let port = listener.local_addr().ok()?.port();
            set_status(Status::Waiting, &*wake);
            std::thread::Builder::new().name("puryfi".into()).spawn(move || serve(listener, rx, wake)).ok()?;
            Some(port)
        }
        Err(e) => {
            set_status(Status::Failed(e.to_string()), &*wake);
            None
        }
    }
}

/// The picture censored by PuryFi. It waits for PuryFi as long as it takes: a picture isn't shown uncensored.
pub async fn censor(image: Vec<u8>) -> Result<Vec<u8>, String> {
    if let Status::Failed(e) = status() {
        return Err(format!("PuryFi can't connect: {e}"));
    }
    let requests = REQUESTS.get().ok_or("PuryFi isn't started")?;
    let (reply, answer) = tokio::sync::oneshot::channel();
    requests.send((image, reply)).map_err(|_| "PuryFi isn't there".to_string())?;
    answer.await.map_err(|_| "PuryFi went away".to_string())?
}

/// One PuryFi at a time, as long as it stays connected.
fn serve(listener: TcpListener, requests: Receiver<(Vec<u8>, Reply)>, wake: Arc<dyn Fn() + Send + Sync>) {
    for stream in listener.incoming().flatten() {
        if let Some(socket) = handshake(stream) {
            talk(socket, &requests, &*wake);
            set_status(Status::Waiting, &*wake);
        }
    }
}

/// Only a browser extension may connect. A web page could reach this computer's port too, but the browser sets its
/// Origin itself, so it can't pass for an extension.
fn handshake(stream: TcpStream) -> Option<WebSocket<TcpStream>> {
    // tungstenite's own callback's shape.
    #[allow(clippy::result_large_err)]
    fn check(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        let origin = request.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
        if extension(origin) {
            return Ok(response);
        }
        let mut refusal = ErrorResponse::new(Some("Only PuryFi may connect.".into()));
        *refusal.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
        Err(refusal)
    }
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let config = tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20));
    let socket = tungstenite::accept_hdr_with_config(stream, check, Some(config)).ok()?;
    // Short, so the pictures waiting go out between reads.
    socket.get_ref().set_read_timeout(Some(Duration::from_millis(25))).ok()?;
    Some(socket)
}

/// moz-extension://…, chrome-extension://…, safari-web-extension://…
fn extension(origin: &str) -> bool {
    origin.split_once("://").is_some_and(|(scheme, _)| scheme.ends_with("extension"))
}

/// What an answer from PuryFi is for.
enum Asked {
    Manifest,
    Intents,
    Censor(Reply),
}

fn talk(mut socket: WebSocket<TcpStream>, requests: &Receiver<(Vec<u8>, Reply)>, wake: &dyn Fn()) {
    let (mut asked, mut next, mut version, mut ready) = (HashMap::new(), 0u64, String::new(), false);
    loop {
        let mut out = vec![];
        match socket.read() {
            Ok(Message::Binary(data)) => {
                let Ok(message) = rmpv::decode::read_value(&mut &data[..]) else { continue };
                let (payload, id) = (&message["payload"], message["responseId"].as_u64());
                match message["type"].as_str() {
                    // An answer to MSG.
                    None => match id.and_then(|id| asked.remove(&id)) {
                        Some(Asked::Censor(reply)) => {
                            let _ = reply.send(match (payload["type"].as_str(), payload["image"].as_slice()) {
                                (Some("ok"), Some(image)) => Ok(image.to_vec()),
                                _ => Err(payload["message"].as_str().unwrap_or("PuryFi couldn't censor it").to_string()),
                            });
                            if payload["name"].as_str() == Some("missingPluginIntents") {
                                ready = false;
                                set_status(Status::Asking(version.clone()), wake);
                                out.push(("requestPluginIntents", fields(vec![("intents", Value::Array(vec![INTENT.into()]))]), None));
                            }
                        }
                        Some(Asked::Intents) if granted(payload) => {
                            ready = true;
                            set_status(Status::Ready(version.clone()), wake);
                        }
                        Some(Asked::Intents) => {
                            set_status(Status::Asking(version.clone()), wake);
                            out.push(("requestPluginIntents", fields(vec![("intents", Value::Array(vec![INTENT.into()]))]), None));
                        }
                        Some(Asked::Manifest) | None => {}
                    },
                    Some("ready") => {
                        version = payload["version"].as_str().unwrap_or("").to_string();
                        // API 1.x, as the plugin SDK takes.
                        let fits = payload["apiVersion"].as_str().is_some_and(|v| v.split('.').next() == Some("1"));
                        let answer = if fits { ok() } else { fields(vec![("type", "error".into()), ("name", "incompatibleApiVersion".into()), ("message", "MSG speaks the plugin API 1".into())]) };
                        if !answer_to(&mut socket, id, answer) {
                            return;
                        }
                        if fits {
                            let manifest = fields(vec![
                                ("name", "MSG".into()),
                                ("version", env!("CARGO_PKG_VERSION").into()),
                                ("description", "The slideshow's pictures, censored by PuryFi before they are shown".into()),
                                ("author", Value::Nil),
                                ("website", "https://github.com/290asd/MSG".into()),
                            ]);
                            out.push(("setPluginManifest", fields(vec![("manifest", manifest)]), Some(Asked::Manifest)));
                            out.push(("getPluginIntents", fields(vec![]), Some(Asked::Intents)));
                        }
                    }
                    Some("intentsGrant") => {
                        if granted(payload) {
                            ready = true;
                            set_status(Status::Ready(version.clone()), wake);
                        }
                        if !answer_to(&mut socket, id, ok()) {
                            return;
                        }
                    }
                    // Nothing else is for MSG (configurationChange, say), but an asker gets an answer.
                    Some(_) => {
                        if !answer_to(&mut socket, id, ok()) {
                            return;
                        }
                    }
                }
            }
            Ok(Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
        // The pictures waiting, once PuryFi has let MSG censor (one nobody wants any more is left out).
        if ready {
            while let Ok((image, reply)) = requests.try_recv() {
                if !reply.is_closed() {
                    out.push(("censorStaticMedia", fields(vec![("image", Value::Binary(image)), ("objects", Value::Nil)]), Some(Asked::Censor(reply))));
                }
            }
        }
        for (kind, payload, what) in out {
            next += 1;
            if let Some(what) = what {
                asked.insert(next, what);
            }
            if !send(&mut socket, fields(vec![("type", kind.into()), ("payload", payload), ("responseId", next.into())])) {
                return;
            }
        }
        // Answers a ping, if one came.
        if socket.flush().is_err() {
            return;
        }
    }
}

fn granted(payload: &Value) -> bool {
    payload["intents"].as_array().is_some_and(|list| list.iter().any(|i| i.as_str() == Some(INTENT)))
}

fn fields(list: Vec<(&str, Value)>) -> Value {
    Value::Map(list.into_iter().map(|(key, value)| (key.into(), value)).collect())
}

fn ok() -> Value {
    fields(vec![("type", "ok".into())])
}

/// The answer to PuryFi's message `id` (when it waits for one). False when the connection is gone.
fn answer_to(socket: &mut WebSocket<TcpStream>, id: Option<u64>, payload: Value) -> bool {
    id.is_none_or(|id| send(socket, fields(vec![("payload", payload), ("responseId", id.into())])))
}

fn send(socket: &mut WebSocket<TcpStream>, message: Value) -> bool {
    let mut bytes = vec![];
    rmpv::encode::write_value(&mut bytes, &message).is_ok() && socket.send(Message::Binary(bytes.into())).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connection to MSG as a browser page or extension at `origin` would open it.
    fn connect(port: impl std::fmt::Display, origin: &str) -> tungstenite::Result<WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>> {
        let request = tungstenite::http::Request::builder()
            .uri(format!("ws://127.0.0.1:{port}/"))
            .header("Origin", origin)
            .header("Host", "127.0.0.1")
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", tungstenite::handshake::client::generate_key())
            .body(())
            .unwrap();
        tungstenite::connect(request).map(|(socket, _)| socket)
    }

    fn ready() -> Value {
        fields(vec![("type", "ready".into()), ("payload", fields(vec![("version", "0.8.6.0".into()), ("apiVersion", "1.2.0".into()), ("instanceId", "x".into())])), ("responseId", 1.into())])
    }

    /// PuryFi as the plugin SDK describes it: it connects, says it is ready, lets MSG censor, and censors a picture.
    #[test]
    fn a_picture_goes_to_puryfi_and_comes_back_censored() {
        let port = start(0, Arc::new(|| {})).unwrap();
        // A web page can't connect.
        assert!(connect(port, "https://example.com").is_err());
        let mut puryfi = connect(port, "moz-extension://test").unwrap();
        let mut say = |value: Value| {
            let mut bytes = vec![];
            rmpv::encode::write_value(&mut bytes, &value).unwrap();
            puryfi.send(Message::Binary(bytes.into())).unwrap();
        };
        say(ready());
        let picture = std::thread::spawn(|| tokio::runtime::Runtime::new().unwrap().block_on(censor(b"picture".to_vec())));
        let mut heard = vec![];
        while heard.last().is_none_or(|kind: &String| kind != "censorStaticMedia") {
            let Message::Binary(data) = puryfi.read().unwrap() else { continue };
            let message = rmpv::decode::read_value(&mut &data[..]).unwrap();
            let id = message["responseId"].clone();
            let kind = message["type"].as_str().unwrap_or("answer").to_string();
            let answer = match kind.as_str() {
                "getPluginIntents" => Some(fields(vec![("type", "ok".into()), ("intents", Value::Array(vec![INTENT.into()]))])),
                "censorStaticMedia" => {
                    assert_eq!(message["payload"]["image"].as_slice(), Some(&b"picture"[..]));
                    Some(fields(vec![("type", "ok".into()), ("image", Value::Binary(b"censored".to_vec())), ("objects", Value::Array(vec![]))]))
                }
                "setPluginManifest" => Some(ok()),
                _ => None,
            };
            if let Some(answer) = answer {
                let mut bytes = vec![];
                rmpv::encode::write_value(&mut bytes, &fields(vec![("payload", answer), ("responseId", id)])).unwrap();
                puryfi.send(Message::Binary(bytes.into())).unwrap();
            }
            heard.push(kind);
        }
        assert_eq!(heard, ["answer", "setPluginManifest", "getPluginIntents", "censorStaticMedia"]);
        assert_eq!(picture.join().unwrap(), Ok(b"censored".to_vec()));
        assert!(matches!(status(), Status::Ready(v) if v == "0.8.6.0"));
    }

    /// For trying MSG by hand: a PuryFi that blacks out the middle of every picture, for the MSG running at
    /// MSG_PURYFI_PORT (`cargo test --bin MSG fake_puryfi -- --ignored`). It ends when MSG closes.
    #[test]
    #[ignore]
    fn fake_puryfi() {
        let mut puryfi = connect(std::env::var("MSG_PURYFI_PORT").unwrap_or("8645".into()), "moz-extension://fake").unwrap();
        let answer = |puryfi: &mut WebSocket<_>, id: Value, payload: Value| {
            let mut bytes = vec![];
            rmpv::encode::write_value(&mut bytes, &fields(vec![("payload", payload), ("responseId", id)])).unwrap();
            puryfi.send(Message::Binary(bytes.into())).unwrap();
        };
        let mut bytes = vec![];
        rmpv::encode::write_value(&mut bytes, &ready()).unwrap();
        puryfi.send(Message::Binary(bytes.into())).unwrap();
        while let Ok(message) = puryfi.read() {
            let Message::Binary(data) = message else { continue };
            let message = rmpv::decode::read_value(&mut &data[..]).unwrap();
            let id = message["responseId"].clone();
            match message["type"].as_str() {
                Some("getPluginIntents") => answer(&mut puryfi, id, fields(vec![("type", "ok".into()), ("intents", Value::Array(vec![INTENT.into()]))])),
                Some("censorStaticMedia") => {
                    let mut picture = image::load_from_memory(message["payload"]["image"].as_slice().unwrap()).unwrap().to_rgba8();
                    let (w, h) = picture.dimensions();
                    for (x, y, pixel) in picture.enumerate_pixels_mut() {
                        if (w / 3..2 * w / 3).contains(&x) && (h / 3..2 * h / 3).contains(&y) {
                            *pixel = image::Rgba([0, 0, 0, 255]);
                        }
                    }
                    let mut png = std::io::Cursor::new(vec![]);
                    image::DynamicImage::ImageRgba8(picture).write_to(&mut png, image::ImageFormat::Png).unwrap();
                    answer(&mut puryfi, id, fields(vec![("type", "ok".into()), ("image", Value::Binary(png.into_inner())), ("objects", Value::Array(vec![]))]));
                }
                Some(_) => answer(&mut puryfi, id, ok()),
                None => {}
            }
        }
    }
}
