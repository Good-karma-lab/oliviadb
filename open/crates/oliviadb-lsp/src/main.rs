// SPDX-License-Identifier: Apache-2.0
//! `oliviadb-lsp`: the language server of `.olv` schemas on stdin/stdout (`--stdio`, the
//! default; editors pass it).

use oliviadb_lsp::{Frame, Next, Server, parse_error, read_frame, write_message};

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("oliviadb-lsp {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "oliviadb-lsp [--stdio]\n\nThe language server of OliviaDB schemas (.olv): Language Server Protocol 3.17 on stdin and stdout.\n  --stdio     the default (editors pass it)\n  --version   print the version\n  --help      this text"
        );
        return;
    }
    let stdin = std::io::stdin();
    let mut r = stdin.lock();
    let stdout = std::io::stdout();
    let mut w = stdout.lock();
    let mut srv = Server::new();
    loop {
        let msg = match read_frame(&mut r) {
            Ok(Some(Frame::Message(m))) => m,
            Ok(Some(Frame::Parse(e))) => {
                // Not JSON: answer and read on (the editor keeps its server).
                if write_message(&mut w, &parse_error(&e)).is_err() {
                    std::process::exit(1);
                }
                continue;
            }
            Ok(None) => std::process::exit(1),
            Err(e) => {
                eprintln!("oliviadb-lsp: {e}");
                std::process::exit(1)
            }
        };
        let (out, next) = srv.handle(&msg);
        for m in out {
            if write_message(&mut w, &m).is_err() {
                std::process::exit(1);
            }
        }
        if let Next::Exit(code) = next {
            std::process::exit(code);
        }
    }
}
