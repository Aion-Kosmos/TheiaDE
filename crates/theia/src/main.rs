//! veil: Multi-call binary for the Veil desktop ecosystem (compositor, shell
//! components, `ctl`). The program itself is in `app.rs`, shared with
//! `veil-bare`.

mod app;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::io::Result<()> {
    app::run(false)
}
