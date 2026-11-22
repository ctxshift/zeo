use std::io::Write;
use wasip2::{
    io::poll::poll,
    sockets::{
        instance_network::instance_network,
        network::{ErrorCode, IpAddressFamily, IpSocketAddress, Ipv4SocketAddress},
        tcp_create_socket::create_tcp_socket,
    },
};
fn main() {
    let sock = create_tcp_socket(IpAddressFamily::Ipv4).unwrap();
    let network = instance_network();
    let result = sock.start_bind(
        &network,
        IpSocketAddress::Ipv4(Ipv4SocketAddress {
            port: 0,
            address: (127, 0, 0, 1),
        }),
    );
    if std::env::args().nth(1).as_deref() == Some("deny") {
        assert_eq!(result, Err(ErrorCode::AccessDenied));
        println!("denied without network grant");
        return;
    }
    result.unwrap();
    let ready = sock.subscribe();
    while let Err(error) = sock.finish_bind() {
        assert_eq!(error, ErrorCode::WouldBlock);
        poll(&[&ready]);
    }
    sock.start_listen().unwrap();
    while let Err(error) = sock.finish_listen() {
        assert_eq!(error, ErrorCode::WouldBlock);
        poll(&[&ready]);
    }
    let IpSocketAddress::Ipv4(addr) = sock.local_address().unwrap() else {
        unreachable!()
    };
    println!("{}", addr.port);
    std::io::stdout().flush().unwrap();
    let (_conn, input, output) = loop {
        poll(&[&ready]);
        match sock.accept() {
            Ok(conn) => break conn,
            Err(ErrorCode::WouldBlock) => continue,
            Err(e) => panic!("{e:?}"),
        }
    };
    let readable = input.subscribe();
    let mut request = vec![];
    while !request.ends_with(b"\r\n\r\n") {
        poll(&[&readable]);
        request.extend(input.read(4096).unwrap());
        assert!(request.len() <= 4096);
    }
    assert!(request.starts_with(b"GET /probe HTTP/1.1\r\n"));
    output
        .blocking_write_and_flush(
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nwasi-ready",
        )
        .unwrap();
}
