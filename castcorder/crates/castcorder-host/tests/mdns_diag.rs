use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::time::{Duration, Instant};

fn run(auto: bool, same_daemon: bool) {
    let a = ServiceDaemon::new().unwrap();
    let b = if same_daemon { a.clone() } else { ServiceDaemon::new().unwrap() };
    let ips: Vec<std::net::IpAddr> = vec![];
    let info = ServiceInfo::new("_diagx._tcp.local.", "inst1", "inst1.local.", &ips[..], 4100, &[("k", "v")][..]).unwrap();
    let info = if auto { info.enable_addr_auto() } else {
        ServiceInfo::new("_diagx._tcp.local.", "inst1", "inst1.local.", "192.168.64.11", 4100, &[("k", "v")][..]).unwrap()
    };
    a.register(info).unwrap();
    let rx = b.browse("_diagx._tcp.local.").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    println!("== auto={auto} same_daemon={same_daemon}");
    while Instant::now() < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(250)) {
            match ev {
                ServiceEvent::ServiceResolved(s) => println!("RESOLVED {} {:?}", s.get_fullname(), s.get_addresses()),
                other => println!("EVENT {other:?}"),
            }
        }
    }
    let _ = a.shutdown();
    if !same_daemon { let _ = b.shutdown(); }
}

#[test]
fn diag() {
    run(true, false);
    run(false, false);
}
