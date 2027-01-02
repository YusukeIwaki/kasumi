//! The `kasumi` command: serves WebDriver BiDi over WebSocket.
//!
//! This binary is only a transport. Protocol logic lives in `kasumi-bidi`,
//! browser logic in `kasumi-engine`.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use kasumi_bidi::{Notice, Session};
use kasumi_engine::Engine;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

const USAGE: &str = "usage: kasumi [--host <address>] [--port <port>]\n       kasumi --version";

/// The commit a published build was made from: `KASUMI_COMMIT` at build time.
const COMMIT: Option<&str> = option_env!("KASUMI_COMMIT");

fn main() -> ExitCode {
    let mut host = String::from("127.0.0.1");
    let mut port = String::from("0");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--version", None) => {
                let version = env!("CARGO_PKG_VERSION");
                match COMMIT.filter(|commit| !commit.is_empty()) {
                    Some(commit) => println!("kasumi {version} ({commit})"),
                    None => println!("kasumi {version}"),
                }
                return ExitCode::SUCCESS;
            }
            ("--host", Some(value)) => host = value,
            ("--port", Some(value)) => port = value,
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }

    let listener = match TcpListener::bind(format!("{host}:{port}")) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("kasumi: cannot listen on {host}:{port}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let address = listener.local_addr().expect("listener has a local address");
    // Clients parse this line to find the endpoint.
    println!("BiDi listening on ws://{address}/session");
    let _ = std::io::stdout().flush();

    let engine = Engine::start();
    for stream in listener.incoming().flatten() {
        let engine = engine.clone();
        thread::spawn(move || serve(stream, engine));
    }
    ExitCode::SUCCESS
}

/// What a session has to deal with, in the order it happened.
enum Input {
    /// A message from the client.
    Message(String),
    /// Something the engine reported.
    Notice(Notice),
    /// The client is gone.
    Closed,
}

/// One client connection. Messages are sent when the engine has something to
/// say, not only in answer to the client, so reading happens on a thread of
/// its own and this one sleeps on a queue fed by both the client and the engine.
fn serve(stream: TcpStream, engine: Engine) {
    // A load event and the following navigate response are often two small writes.
    if let Err(error) = stream.set_nodelay(true) {
        eprintln!("kasumi: cannot set TCP_NODELAY on BiDi connection: {error}");
    }
    let Ok(writer) = stream.try_clone() else { return };
    let writing = Arc::new(Mutex::new(()));
    let Ok(mut incoming) = tungstenite::accept(Half { stream, writing: Arc::clone(&writing) })
    else {
        return;
    };
    let mut outgoing =
        WebSocket::from_raw_socket(Half { stream: writer, writing }, Role::Server, None);

    let (inputs, queue) = mpsc::channel();
    let notices = inputs.clone();
    let mut session =
        Session::new(engine, move |notice| notices.send(Input::Notice(notice)).is_ok());
    thread::spawn(move || {
        while let Ok(message) = incoming.read() {
            if let Message::Text(text) = message
                && inputs.send(Input::Message(text.as_str().to_owned())).is_err()
            {
                return;
            }
        }
        let _ = inputs.send(Input::Closed);
    });

    for input in queue {
        let outcome = match input {
            Input::Message(text) => session.handle_message(&text),
            Input::Notice(notice) => session.handle_notice(notice),
            Input::Closed => return,
        };
        for reply in outcome.messages {
            if outgoing.send(Message::text(reply)).is_err() {
                return;
            }
        }
        if outcome.close_browser {
            let _ = outgoing.close(None);
            let _ = outgoing.flush();
            std::process::exit(0);
        }
    }
}

/// One of the two handles to a client's socket: one WebSocket reads from it
/// while another writes to it. The reading one also writes (it answers pings
/// and close frames), so every write holds a lock and is completed under it,
/// which keeps frames whole.
struct Half {
    stream: TcpStream,
    writing: Arc<Mutex<()>>,
}

impl Read for Half {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.read(buffer)
    }
}

impl Write for Half {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // The lock guards nothing but the order of writes, so poisoning does not matter.
        let _writing = self.writing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.stream.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
