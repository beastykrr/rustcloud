//! Headless smoke check for the discovery + resolve + first-byte path the UI uses.
//!
//! Run: `cargo run --release -p rustcloud --example smoke -- "daft punk"`

use std::sync::Arc;
use std::time::Instant;

use rc_core::{AppPaths, StreamKind, TrackAccess};
use rc_net::SoundCloudClient;

fn main() {
    let query = std::env::args().nth(1).unwrap_or_else(|| "daft punk".to_string());
    let paths = AppPaths::detect(false);
    let _ = paths.ensure();
    let client = Arc::new(SoundCloudClient::new(Some(&paths.cache_dir)));

    // --- 1. client_id discovery -------------------------------------------------------------
    let started = Instant::now();
    match client.client_id() {
        Ok(id) => println!(
            "client_id: ok ({} chars) in {} ms",
            id.len(),
            started.elapsed().as_millis()
        ),
        Err(err) => {
            println!("client_id: FAILED -> {err}");
            std::process::exit(1);
        }
    }

    // --- 2. search --------------------------------------------------------------------------
    let started = Instant::now();
    let page = match client.search_tracks(&query, 10, None) {
        Ok(page) => {
            println!(
                "search \"{query}\": {} hits in {} ms (has next page: {})",
                page.items.len(),
                started.elapsed().as_millis(),
                page.next.is_some()
            );
            page
        }
        Err(err) => {
            println!("search: FAILED -> {err}");
            std::process::exit(1);
        }
    };

    for track in page.items.iter().take(5) {
        println!(
            "  [{}] {} — {} ({}, {:?}, streamable={})",
            track.id.0,
            track.artist,
            track.title,
            track.duration_text(),
            track.access,
            track.streamable
        );
    }

    let candidate = page
        .items
        .iter()
        .find(|t| t.streamable && matches!(t.access, TrackAccess::Full));

    let Some(track) = candidate else {
        println!("no fully streamable track in this page — search path is fine, resolve skipped");
        return;
    };

    // --- 3. resolve -------------------------------------------------------------------------
    let started = Instant::now();
    let plan = match client.resolve_stream(track.id) {
        Ok(plan) => {
            println!(
                "resolve [{}] \"{}\": preset={} mime={} total_ms={} in {} ms",
                track.id.0,
                track.title,
                plan.preset,
                plan.mime,
                plan.total_ms,
                started.elapsed().as_millis()
            );
            plan
        }
        Err(err) => {
            println!("resolve [{}]: FAILED -> {err}", track.id.0);
            std::process::exit(1);
        }
    };

    // --- 4. first bytes ---------------------------------------------------------------------
    match &plan.kind {
        StreamKind::Hls { init, segments } => {
            println!("  hls: {} segments, init present: {}", segments.len(), init.is_some());
            if let Some(seg) = segments.first() {
                println!(
                    "  first segment: start_ms={} duration_ms={} url={}",
                    seg.start_ms,
                    seg.duration_ms,
                    &seg.url[..seg.url.len().min(80)]
                );
            }

            if let Some(init_url) = init {
                let started = Instant::now();
                match client.get_bytes(init_url) {
                    Ok(bytes) => println!(
                        "  init download: {} bytes in {} ms",
                        bytes.len(),
                        started.elapsed().as_millis()
                    ),
                    Err(err) => {
                        println!("  init download: FAILED -> {err}");
                        std::process::exit(1);
                    }
                }
            }

            let Some(seg) = segments.first() else {
                println!("  no segments — nothing to download");
                std::process::exit(1);
            };
            let started = Instant::now();
            match client.get_bytes(&seg.url) {
                Ok(bytes) => {
                    println!(
                        "  first segment download: {} bytes in {} ms",
                        bytes.len(),
                        started.elapsed().as_millis()
                    );
                    if bytes.is_empty() {
                        println!("  WARNING: segment body was empty");
                        std::process::exit(1);
                    }
                }
                Err(err) => {
                    println!("  first segment download: FAILED -> {err}");
                    std::process::exit(1);
                }
            }
        }
        StreamKind::Progressive { url } => {
            println!("  progressive: {}", &url[..url.len().min(80)]);
            let started = Instant::now();
            match client.get_bytes(url) {
                Ok(bytes) => println!(
                    "  progressive download: {} bytes in {} ms",
                    bytes.len(),
                    started.elapsed().as_millis()
                ),
                Err(err) => {
                    println!("  progressive download: FAILED -> {err}");
                    std::process::exit(1);
                }
            }
        }
    }

    println!("SMOKE OK");
}
