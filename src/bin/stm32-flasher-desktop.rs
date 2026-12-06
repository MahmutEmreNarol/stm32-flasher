#[path = "../desktop/mod.rs"]
mod desktop;

fn main() -> gtk::glib::ExitCode {
    desktop::run()
}
