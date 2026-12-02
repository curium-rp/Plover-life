//! Checks the machines against real hardware, without the app.
//!
//!   cargo run -p plover-api --example machine_watch -- list
//!   cargo run -p plover-api --example machine_watch -- keyboard [seconds] [--pass]
//!   cargo run -p plover-api --example machine_watch -- gemini COM3 [baud] [seconds]
//!   cargo run -p plover-api --example machine_watch -- hid [seconds]
//!
//! Prints every status, live chord and stroke (Plover keymap). `--pass` lets
//! keyboard keys type while watching (nothing is swallowed).

use std::sync::Arc;
use std::time::Duration;

use plover_api::{hid, list_ports, MachineConfig, MachineEvent, MachineKind};
use plover_backend::Keymap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let seconds = |i: usize| arg(i).and_then(|s| s.parse().ok()).unwrap_or(10u64);
    let keymap = Keymap::plover();

    let mut config = match arg(0).unwrap_or("list") {
        "list" => {
            println!("Serial ports:");
            for port in list_ports() {
                println!("  {}  {}", port.name, port.description);
            }
            println!("Plover HID devices:");
            for device in hid::list_devices() {
                println!("  {}  [{}]  {}", device.product, hid::device_key(&device), device.path);
            }
            return;
        }
        "keyboard" => {
            let mut c = MachineConfig::new(MachineKind::Keyboard);
            c.suppress = !args.iter().any(|a| a == "--pass");
            c
        }
        "gemini" => {
            let mut c = MachineConfig::new(MachineKind::GeminiPr);
            c.port = arg(1).unwrap_or("COM3").to_string();
            c.baud = arg(2).and_then(|s| s.parse().ok()).unwrap_or(9600);
            c
        }
        "hid" => MachineConfig::new(MachineKind::PloverHid),
        other => {
            eprintln!("unknown command {other}; use list, keyboard, gemini or hid");
            std::process::exit(1);
        }
    };
    config.capture = keymap.active();
    let duration = match config.kind {
        MachineKind::GeminiPr => seconds(3),
        _ => seconds(1),
    };

    let map = keymap.clone();
    let sink: plover_api::Sink = Arc::new(move |event| match event {
        MachineEvent::State(s) => println!("state  {:?} {} {}", s.connection, s.detail, s.error),
        MachineEvent::Keys(keys) => println!("keys   {:?}", keys.ids()),
        MachineEvent::Held(keys) => println!("held   {:?}", keys.ids()),
        MachineEvent::Stroke(keys) => println!("stroke {}  {:?}", map.stroke(keys), keys.ids()),
    });
    let mut machine = match plover_api::start(&config, sink) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("could not start: {e}");
            std::process::exit(1);
        }
    };
    println!("watching {} for {duration} s", config.kind.name());
    std::thread::sleep(Duration::from_secs(duration));
    machine.stop();
    println!("stopped");
}
