//! theia: Multi-call binary for the Theia desktop ecosystem (compositor, shell
//! components, `ctl`). The program itself is in `app.rs`, shared with
//! `theia-bare`.

mod app;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::io::Result<()> {
    app::run(false)
}
