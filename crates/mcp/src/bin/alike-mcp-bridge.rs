//! The MCP bridge as a program of its own, for tests and for a host that is not
//! the desktop app. See `alike_mcp::bridge`.

fn main() {
    std::process::exit(alike_mcp::bridge::run_with_args(
        std::env::args_os().skip(1),
    ));
}
