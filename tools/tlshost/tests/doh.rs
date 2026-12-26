//! O cliente DoH do sistema (`ohttp::doh`, T-853) contra o servidor DoH de
//! teste, por TLS de verdade: duas consultas na mesma conexão.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use tlshost::{DOT_ADDR, DOT_NAME, Opts, Server, Service};

const CA: &[u8] = include_bytes!("../fixtures/ca.der");

#[test]
fn duas_consultas_doh_na_mesma_conexao() {
    let srv = Server::start(
        "127.0.0.1:0".parse().unwrap(),
        &Opts {
            service: Service::Doh,
            ..Opts::default()
        },
    )
    .unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(CA.to_vec())).unwrap();
    let cfg = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let conn = ClientConnection::new(
        Arc::new(cfg),
        ServerName::try_from("tls.optimus.test").unwrap(),
    )
    .unwrap();
    let mut tls = StreamOwned::new(conn, TcpStream::connect(srv.addr).unwrap());
    let mut reader = ohttp::doh::Reader::new([0; 1024], [0; 1024]);
    for id in [7u16, 8] {
        let query = odot::Query::new(id, DOT_NAME).unwrap();
        let mut req = [0u8; 512];
        // O `DoH` leva a mensagem sem o prefixo de tamanho do `DoT`.
        let n = ohttp::doh::write_query(
            "tls.optimus.test",
            "/dns-query",
            &query.request()[2..],
            &mut req,
        )
        .unwrap();
        tls.write_all(&req[..n]).unwrap();
        let mut buf = [0u8; 256];
        loop {
            let n = tls.read(&mut buf).unwrap();
            assert!(n > 0, "fechou antes da resposta");
            if reader.push(&buf[..n]).unwrap() {
                break;
            }
        }
        let reply = query.check(reader.message().unwrap()).unwrap();
        assert!(
            matches!(reply, onet::dns::Reply::Addrs { addrs, .. } if addrs[0] == DOT_ADDR),
            "{reply:?}"
        );
        reader.clear();
    }
}
