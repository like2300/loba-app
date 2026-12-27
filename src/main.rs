// Sans cela, Windows ouvre une console noire avec la fenêtre.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    loba::main()
}
