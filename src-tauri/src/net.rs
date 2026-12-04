use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io,
    net::{SocketAddr, TcpListener},
};

pub fn listen(port: u16) -> io::Result<TcpListener> {
    dual_stack(port).or_else(|_| TcpListener::bind(("0.0.0.0", port)))
}

fn dual_stack(port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    socket.bind(&SocketAddr::from(([0u16; 8], port)).into())?;
    socket.listen(128)?;
    Ok(socket.into())
}
