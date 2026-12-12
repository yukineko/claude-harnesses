const USAGE: &str = "askroute — Stop hook: block a prose question that should have been AskUserQuestion\n\nusage: askroute stop   (Stop hook; payload on stdin)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("stop") => askroute::hook::stop(),
        Some("--version") | Some("version") => {
            println!("askroute {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("-h") | Some("--help") | Some("help") => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code)
}
