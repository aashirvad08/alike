fn main() {
    // Run as an MCP bridge (docs/mcp.md): before anything of the app starts, so it
    // is a plain command connecting its stdin and stdout to one socket.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == alike_mcp::bridge::FLAG) {
        std::process::exit(alike_mcp::bridge::run_with_args(args));
    }
    alike_desktop::run();
}
