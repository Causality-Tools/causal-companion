// Release builds on Windows show no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    causal_companion::run();
}
