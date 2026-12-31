//! Prints the normalized result of each scenario.
#![expect(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "a tool for a person"
)]
use serde_json::{Value, json, to_value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use versus::{Store, normalize, play};
use versus_rust::RustRunner;
fn main() {
    let filter = std::env::args().nth(1).unwrap_or_default();
    let work = Mutex::new(Store::new("versus").scenarios(&filter).unwrap());
    let start = std::time::Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                loop {
                    let Some(one) = work.lock().unwrap().pop() else {
                        return;
                    };
                    let mut modes: BTreeMap<String, Value> = BTreeMap::new();
                    for mode in &one.scenario.modes {
                        let end = play(&mut RustRunner, &one, *mode);
                        modes.insert(
                            mode.name().to_owned(),
                            match end {
                                Ok(end) => normalize(&to_value(end).unwrap()),
                                Err(error) => json!({"failed": error.to_string()}),
                            },
                        );
                    }
                    println!("{}", json!({"name": one.name, "modes": modes}));
                }
            });
        }
    });
    eprintln!("{:?}", start.elapsed());
}
