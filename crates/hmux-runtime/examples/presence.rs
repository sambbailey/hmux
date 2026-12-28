//! What hmux sees of the owner at this Mac, every 2 seconds, for a minute.

fn main() {
    #[cfg(target_os = "macos")]
    for _ in 0..30 {
        use hmux_runtime::phone_alerts::presence::macos::locked;
        println!("locked: {}", locked());
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
