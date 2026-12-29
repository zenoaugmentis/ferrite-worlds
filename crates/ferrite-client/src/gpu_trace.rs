//! Optional, unbuffered markers so a stalled native call leaves a useful last line.
use std::io::Write;
use std::sync::LazyLock;
use std::time::Instant;

pub fn record(message: std::fmt::Arguments<'_>) {
    static START: LazyLock<Option<Instant>> = LazyLock::new(|| {
        (std::env::var("FERRITE_GPU_TRACE").as_deref() == Ok("1")).then(Instant::now)
    });
    if let Some(start) = *START {
        let _ = writeln!(
            std::io::stderr().lock(),
            "[{:>8} ms] {message}",
            start.elapsed().as_millis()
        );
    }
}
