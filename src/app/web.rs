//! Other windows, in a browser: tabs of it. A jot started on the machine
//! would put its window on whatever screen is there.

/// What another jot would be started for, done by the browser; false when
/// it is not a thing for it (bringing back the last session's windows, a
/// restart), and that jot is started.
pub fn open(args: &[&std::ffi::OsStr]) -> bool {
    let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    match args.iter().map(|a| a.as_ref()).collect::<Vec<_>>()[..] {
        [] => std::link::page("{\"tab\":\"/\"}"),
        ["--show", n] if n.bytes().all(|b| b.is_ascii_digit()) => std::link::page(&format!("{{\"tab\":\"/?show={n}\"}}")),
        // Nobody asked for them: the workspaces of windows that went wait
        // for the next one opened on the machine.
        ["--restored"] => {}
        _ => return false,
    }
    true
}
