//! Runs a plugin on its own, for tests. Lumos uses its own program for this.

fn main() -> std::io::Result<()> {
    plugin_host::run_worker()
}
