//! The test server on its own, for tests on phones and by hand. `mountli-testserver 0.0.0.0:8718`

use std::{error::Error, net::SocketAddr};

use mountli_testserver::TestServer;

fn main() -> Result<(), Box<dyn Error>> {
    let listen: SocketAddr = std::env::args().nth(1).as_deref().unwrap_or("127.0.0.1:8718").parse()?;
    let server = TestServer::start(listen)?;
    println!("{}", server.address());
    loop {
        std::thread::park();
    }
}
