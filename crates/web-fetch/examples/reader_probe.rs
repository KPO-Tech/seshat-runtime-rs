//! A manual probe of what reading a page costs, and of what the reader's own thread costs on top.
//!
//! ```sh
//! curl -fsSL https://en.wikipedia.org/wiki/Photosynthesis -o /tmp/wiki.html
//! cargo run -p seshat-web-fetch --release --example reader_probe -- /tmp/wiki.html
//! cargo run -p seshat-web-fetch --release --example reader_probe -- depth 2000
//! ```
//!
//! With no path, it times the thread alone: an empty closure on the reader's stack, spawned and joined as
//! `read_page` does it. `worker PATH` and `markdown PATH` read a saved page, or convert its main part, on the 2 MiB
//! stack a tokio worker has.

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured
#![allow(clippy::cast_precision_loss)] // run counts and milliseconds, not measures

use std::time::Instant;

/// How many times each measure is taken: enough to be stable, few enough to stay a second or two.
const RUNS: usize = 200;

/// The stack the reader asks for, and the one a tokio worker has.
const READER_STACK: usize = 32 * 1024 * 1024;
const WORKER_STACK: usize = 2 * 1024 * 1024;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, value] if mode == "depth" => depth(value),
        [mode, path] if mode == "worker" => worker(path),
        [mode, path] if mode == "markdown" => markdown(path),
        [mode, path] if mode == "repeat" => repeat(path),
        [mode, path] if mode == "convert" => convert(path),
        [mode, path, out] if mode == "dump" => dump(path, out),
        [mode, path, out] if mode == "save" => save(path, out),
        paths => pages(paths),
    }
}

/// Reads a page nested `value` levels deep, on a worker's stack.
fn depth(value: &str) {
    let Ok(depth) = value.parse::<usize>() else {
        eprintln!("{value} is not a depth");
        return;
    };
    let mut html = String::from("<html><body>");
    for _ in 0..depth {
        html.push_str("<div>");
    }
    html.push_str("<p>Le texte de la page, assez long pour que le bloc soit reconnu comme son contenu, et lu.</p>");
    for _ in 0..depth {
        html.push_str("</div>");
    }
    html.push_str("</body></html>");
    let before = Instant::now();
    let reading = on_a_worker(move || {
        seshat_web_fetch::read_page(&html, "https://deep.test/")
            .main
            .chars()
            .count()
    });
    match reading {
        Ok(chars) => println!(
            "depth {depth}: {chars} chars of main, {} ms",
            before.elapsed().as_millis()
        ),
        Err(error) => println!("depth {depth}: {error}"),
    }
}

/// Reads a saved page on a worker's stack.
fn worker(path: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let before = Instant::now();
    match on_a_worker(move || {
        seshat_web_fetch::read_page(&html, "https://example.test/")
            .main
            .chars()
            .count()
    }) {
        Ok(chars) => println!(
            "{path} read on a 2 MiB thread: {chars} chars of main, {} ms",
            before.elapsed().as_millis()
        ),
        Err(error) => println!("{path}: {error}"),
    }
}

/// Reads a saved page, then converts its main part on a worker's stack.
fn markdown(path: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let main = seshat_web_fetch::read_page(&html, "https://example.test/").main;
    let before = Instant::now();
    match on_a_worker(move || seshat_web_fetch::html_to_markdown(&main).chars().count()) {
        Ok(chars) => println!(
            "{path} converted on a 2 MiB thread: {chars} chars of markdown, {} ms",
            before.elapsed().as_millis()
        ),
        Err(error) => println!("{path}: {error}"),
    }
}

/// Reads a saved page twice, then converts its main part twice: which of the two steps varies between runs.
fn repeat(path: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let first = seshat_web_fetch::read_page(&html, "https://example.test/").main;
    let second = seshat_web_fetch::read_page(&html, "https://example.test/").main;
    println!(
        "reading: {} and {} chars, checksums {} and {}, same text: {}",
        first.chars().count(),
        second.chars().count(),
        checksum(&first),
        checksum(&second),
        first == second
    );
    // Where the two readings part, to see what varies.
    let left = first.as_bytes();
    let right = second.as_bytes();
    let at = left
        .iter()
        .zip(right)
        .position(|(left, right)| left != right)
        .unwrap_or(left.len());
    let mut from = at.saturating_sub(80);
    while !first.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (at + 80).min(first.len());
    while !first.is_char_boundary(to) {
        to -= 1;
    }
    println!(
        "first difference at byte {at}:\n  {}",
        first[from..to].replace('\n', " ")
    );
    println!("  {}", second[from..to].replace('\n', " "));

    let one = seshat_web_fetch::html_to_markdown(&first);
    let two = seshat_web_fetch::html_to_markdown(&first);
    println!(
        "markdown of the same main: {} and {} chars, checksums {} and {}, same text: {}",
        one.chars().count(),
        two.chars().count(),
        checksum(&one),
        checksum(&two),
        one == two
    );
    let other = seshat_web_fetch::html_to_markdown(&second);
    let at = one
        .as_bytes()
        .iter()
        .zip(other.as_bytes())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| one.len().min(other.len()));
    let mut from = at.saturating_sub(120);
    while !one.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (at + 120).min(one.len());
    while !one.is_char_boundary(to) {
        to -= 1;
    }
    let mut other_to = (at + 120).min(other.len());
    while !other.is_char_boundary(other_to) {
        other_to -= 1;
    }
    println!(
        "markdown of the two readings: {} and {} chars, first difference at {at}:\n  {}\n  {}",
        one.chars().count(),
        other.chars().count(),
        one[from..to].replace('\n', " "),
        other[from..other_to].replace('\n', " ")
    );
}

/// Converts a saved HTML file to Markdown, as `html_to_markdown` does.
fn convert(path: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let markdown = seshat_web_fetch::html_to_markdown(&html);
    println!(
        "{path}: {} chars of markdown, checksum {}",
        markdown.chars().count(),
        checksum(&markdown)
    );
}

/// Writes a page's main part where `out` says, to compare two readings of the same page.
fn save(path: &str, out: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let main = seshat_web_fetch::read_page(&html, "https://example.test/").main;
    match std::fs::write(out, &main) {
        Ok(()) => println!(
            "{out}: {} chars of main, checksum {}",
            main.chars().count(),
            checksum(&main)
        ),
        Err(error) => eprintln!("cannot write {out}: {error}"),
    }
}

/// Writes a saved HTML file's Markdown where `out` says, to compare two conversions of the same page.
fn dump(path: &str, out: &str) {
    let Ok(html) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return;
    };
    let markdown = seshat_web_fetch::html_to_markdown(&html);
    match std::fs::write(out, &markdown) {
        Ok(()) => println!("{out}: {} chars", markdown.chars().count()),
        Err(error) => eprintln!("cannot write {out}: {error}"),
    }
}

/// A stable number for `text`, so two runs can be compared without printing a megabyte.
fn checksum(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Whether `job` runs to its end on the 2 MiB stack of a tokio worker, and what it returned.
fn on_a_worker<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let Ok(worker) = std::thread::Builder::new().stack_size(WORKER_STACK).spawn(job) else {
        return Err("no thread".to_owned());
    };
    match worker.join() {
        Ok(value) => Ok(value),
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|message| (*message).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "the job panicked".to_owned());
            Err(message)
        }
    }
}

/// Times the thread alone, then reading every page given.
fn pages(paths: &[String]) {
    let mut per_thread = 0.0;
    let reader_megabytes = READER_STACK / (1024 * 1024);
    for megabytes in [0, 2, 8, reader_megabytes] {
        let before = Instant::now();
        for _ in 0..RUNS {
            let mut builder = std::thread::Builder::new();
            if megabytes > 0 {
                builder = builder.stack_size(megabytes * 1024 * 1024);
            }
            std::thread::scope(|scope| {
                if let Ok(reader) = builder.spawn_scoped(scope, || ()) {
                    let _ = reader.join();
                }
            });
        }
        let each = before.elapsed().as_secs_f64() * 1_000_000.0 / RUNS as f64;
        println!(
            "empty thread ({}): {each:.1} µs each, {RUNS} runs",
            if megabytes == 0 {
                "default stack".to_owned()
            } else {
                format!("{megabytes} MiB")
            }
        );
        if megabytes == reader_megabytes {
            per_thread = each;
        }
    }

    for path in paths {
        let Ok(html) = std::fs::read_to_string(path) else {
            eprintln!("cannot read {path}");
            continue;
        };
        let mut times = Vec::with_capacity(RUNS);
        let mut main = 0;
        for _ in 0..RUNS {
            let before = Instant::now();
            let reading = seshat_web_fetch::read_page(&html, "https://example.test/");
            times.push(before.elapsed().as_secs_f64() * 1_000.0);
            main = reading.main.chars().count();
        }
        times.sort_by(f64::total_cmp);
        let total: f64 = times.iter().sum();
        let median = times[RUNS / 2];
        println!(
            "== {path}: page {} chars, main {main} chars\n   read {median:.2} ms median, {:.2} ms mean, {:.2} ms \
             min, {:.2} ms p95\n   the thread is {:.2}% of the median read",
            html.chars().count(),
            total / RUNS as f64,
            times[0],
            times[RUNS * 95 / 100],
            per_thread / 1000.0 / median * 100.0
        );
    }
}
