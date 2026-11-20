use openbsd_netstat_exporter::metrics;

fn main() {
    let _ = metrics::render(&[]);
    println!("openbsd-netstat-exporter stub");
}
