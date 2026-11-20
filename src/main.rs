use openbsd_netstat_exporter::{mbstat, metrics, pool};
use std::io::Read;
use tiny_http::{Method, Response, Server};

fn parse_args() -> String {
    let mut listen = "127.0.0.1:9108".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => {
                listen = args.next().expect("--listen requires a value");
            }
            "-h" | "--help" => {
                eprintln!("usage: openbsd-netstat-exporter [--listen HOST:PORT]");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument: {}", other);
                std::process::exit(2);
            }
        }
    }
    listen
}

fn collect_metrics() -> (String, bool) {
    let mut all = Vec::new();
    let mut all_ok = true;

    match mbstat::read() {
        Ok(m) => all.extend(mbstat::to_metrics(&m)),
        Err(e) => {
            eprintln!("mbstat read failed: {}", e);
            all_ok = false;
        }
    }

    match pool::enumerate() {
        Ok(pools) => all.extend(pool::to_metrics(&pools)),
        Err(e) => {
            eprintln!("pool enumerate failed: {}", e);
            all_ok = false;
        }
    }

    all.push(metrics::Metric {
        name: "netstat_exporter_up".to_string(),
        help: "1 if all sources were read successfully, 0 otherwise".to_string(),
        kind: metrics::MetricKind::Gauge,
        samples: vec![(vec![], if all_ok { 1.0 } else { 0.0 })],
    });

    (metrics::render(&all), all_ok)
}

fn main() {
    let listen = parse_args();
    let server = Server::http(&listen).unwrap_or_else(|e| {
        eprintln!("bind {}: {}", listen, e);
        std::process::exit(1);
    });
    eprintln!("listening on http://{}/metrics", listen);

    for mut req in server.incoming_requests() {
        if req.method() != &Method::Get || req.url() != "/metrics" {
            let _ = req.respond(Response::from_string("not found").with_status_code(404));
            continue;
        }
        let mut _body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut _body);
        let (body, _ok) = collect_metrics();
        let resp = Response::from_string(body).with_header(
            "Content-Type: text/plain; version=0.0.4; charset=utf-8"
                .parse::<tiny_http::Header>()
                .unwrap(),
        );
        let _ = req.respond(resp);
    }
}
