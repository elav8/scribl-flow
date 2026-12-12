//! Run the shipped detector on synthetic RGBA frames without linking the desktop shell.
#[path = "../../src-tauri/src/crop/mod.rs"]
mod crop;

use std::io::{self, Read};
use std::time::Instant;

fn main() {
    let mut frame = Vec::new();
    io::stdin().read_to_end(&mut frame).unwrap();
    let width = u32::from_le_bytes(frame[..4].try_into().unwrap());
    let height = u32::from_le_bytes(frame[4..8].try_into().unwrap());
    let mut times = [0u128; 5];
    let mut boxes = Vec::new();
    for dt in &mut times {
        let start = Instant::now();
        boxes = crop::detect(width, height, &frame[8..]);
        *dt = start.elapsed().as_micros();
    }
    times.sort_unstable();
    println!(r#"{{"us":{},"objects":{:?}}}"#, times[2], boxes);
}
