// Lapsit desktop entry point

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if lapsit_app::quick_action(std::env::args().skip(1)) {
        return;
    }
    lapsit_app::run()
}
