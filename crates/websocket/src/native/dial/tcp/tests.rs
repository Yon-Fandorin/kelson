use std::{
    future::pending,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use tokio::{
    net::TcpListener,
    time::{Instant, timeout},
};

use super::{ADDRESS_LIMIT, all_loopback, connect_address, connect_first};

// Far longer than any per-address limit, so that a missing one fails the test.
const TEST_LIMIT: Duration = Duration::from_secs(60);

#[tokio::test(start_paused = true)]
async fn an_address_that_does_not_answer_gives_way_to_the_next() {
    let addresses = [address(1), address(2)];
    let started = Instant::now();
    let connect = connect_first(&addresses, async |address: SocketAddr| {
        if address.port() == 1 {
            pending::<()>().await;
        }

        Ok(address.port())
    });

    let connected = timeout(TEST_LIMIT, connect)
        .await
        .expect("waited for the silent address");

    assert_eq!(connected.unwrap(), 2);
    assert_eq!(started.elapsed(), ADDRESS_LIMIT);
}

#[tokio::test(start_paused = true)]
async fn the_last_failure_is_returned_when_no_address_connects() {
    let addresses = [address(1), address(2)];
    let connect = connect_first(&addresses, async |address: SocketAddr| {
        if address.port() == 2 {
            pending::<()>().await;
        }

        Err::<(), _>(io::ErrorKind::ConnectionRefused.into())
    });

    let refused_then_silent = timeout(TEST_LIMIT, connect)
        .await
        .expect("waited for the silent address")
        .unwrap_err();
    assert_eq!(refused_then_silent.kind(), io::ErrorKind::TimedOut);

    let refused = connect_first(&[address(1)], async |_| {
        Err::<(), _>(io::ErrorKind::ConnectionRefused.into())
    })
    .await
    .unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);

    let none = connect_first(&[], async |_| Ok(())).await.unwrap_err();
    assert_eq!(none.kind(), io::ErrorKind::InvalidInput);
}

#[tokio::test]
async fn a_connection_sends_small_messages_without_delay() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stream = connect_address(listener.local_addr().unwrap())
        .await
        .unwrap();

    assert!(stream.nodelay().unwrap());
}

#[test]
fn a_host_is_this_machine_only_if_all_its_addresses_are_loopback() {
    let ipv4 = SocketAddr::from((Ipv4Addr::LOCALHOST, 1));
    let ipv6 = SocketAddr::from((Ipv6Addr::LOCALHOST, 1));
    let other = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 1), 1));

    assert!(all_loopback(&[ipv4, ipv6]));
    assert!(!all_loopback(&[ipv4, other]));
    assert!(!all_loopback(&[other, ipv6]));
}

fn address(port: u16) -> SocketAddr {
    ([127, 0, 0, 1], port).into()
}
