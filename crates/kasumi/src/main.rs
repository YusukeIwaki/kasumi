//! The `kasumi` command: serves WebDriver BiDi over WebSocket.
//!
//! This binary is only a transport. Protocol logic lives in `kasumi-bidi`,
//! browser logic in `kasumi-engine`.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;
use std::thread;

use kasumi_bidi::Session;
use kasumi_engine::Engine;
use tungstenite::Message;

const USAGE: &str = "usage: kasumi [--host <address>] [--port <port>]";

fn main() -> ExitCode {
    let mut host = String::from("127.0.0.1");
    let mut port = String::from("0");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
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

fn serve(stream: TcpStream, engine: Engine) {
    let Ok(mut socket) = tungstenite::accept(stream) else {
        return;
    };
    let mut session = Session::new(engine);
    while let Ok(message) = socket.read() {
        let Message::Text(text) = message else {
            continue;
        };
        let outcome = session.handle_message(&text);
        for reply in outcome.messages {
            if socket.send(Message::text(reply)).is_err() {
                return;
            }
        }
        if outcome.close_browser {
            let _ = socket.close(None);
            let _ = socket.flush();
            std::process::exit(0);
        }
    }
}
