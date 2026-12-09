//! D11: `--metrics` writes the session's figures when the server stops.

mod common;

use std::time::Duration;

use common::Server;

#[test]
fn stop_writes_metrics_with_several_io_threads() {
    let file = std::env::temp_dir().join(format!("ferrite metrics {}.json", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let server = Server::start(&["--io-threads", "3", "--metrics", file.to_str().unwrap()]);
    server.expect_log("Server ready");
    std::thread::sleep(Duration::from_millis(600));
    let log = server.stop();

    let summary: Vec<&String> = log
        .iter()
        .filter(|line| line.starts_with("Metrics: "))
        .collect();
    assert_eq!(summary.len(), 6, "{log:?}");
    assert!(summary[0].contains("3 I/O thread(s)"), "{}", summary[0]);
    assert!(
        summary[1].starts_with("Metrics: tick time p50 "),
        "{}",
        summary[1]
    );

    let json = std::fs::read_to_string(&file).unwrap();
    assert!(json.contains("\"io_threads\": 3"), "{json}");
    // About 12 ticks in 0.6 s; the spawn chunk was requested before them.
    let ticks: u64 = json
        .lines()
        .find_map(|line| line.trim().strip_prefix("\"ticks\": "))
        .and_then(|value| value.trim_end_matches(',').parse().ok())
        .unwrap();
    assert!(ticks >= 5, "{json}");
    for series in [
        "tick_us",
        "chunk_read_us",
        "chunk_wait_us",
        "load_queue",
        "send_queue",
    ] {
        assert!(
            json.contains(&format!("\"{series}\": {{\"count\": ")),
            "{series} in {json}"
        );
    }
    let _ = std::fs::remove_file(&file);
}
