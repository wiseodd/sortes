use std::io::IsTerminal;

fn paint(code: &str, s: &str) -> String {
    if std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn dim(s: &str) -> String {
    paint("2", s)
}

pub fn bold(s: &str) -> String {
    paint("1", s)
}

pub fn ok(s: &str) {
    eprintln!("  {} {s}", paint("1;32", "✔"));
}

pub fn note(s: &str) {
    eprintln!("  {} {s}", paint("1;33", "!"));
}

pub fn error(s: &str) {
    let mut lines = s.lines();
    if let Some(first) = lines.next() {
        eprintln!("  {} {first}", paint("1;31", "✘"));
    }
    for line in lines {
        eprintln!("    {line}");
    }
}
