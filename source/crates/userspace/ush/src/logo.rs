//! Minix3 ASCII-art boot logo, shown by `ush` right after the system
//! boot log, above the first `user:/>` prompt.

use core::fmt::{self, Write};

const LOGO: &str = r#"
 __  __ _       _       _____    ____            _
|  \/  (_)_ __ (_)_  __|___ /   |  _ \ _   _ ___| |_
| |\/| | | '_ \| \ \/ /  |_ \   | |_) | | | / __| __|
| |  | | | | | | |>  <  ___) |  |  _ <| |_| \__ \ |_
|_|  |_|_|_| |_|_/_/\_\|____/   |_| \_\\__,_|___/\__|
"#;

const COMPACT_LOGO: &str = "\n+-------------+\n| Minix3 Rust |\n+-------------+\n";
const WORDMARK: &str = "Minix3 Rust";

pub fn print_logo(writer: &mut impl Write, columns: Option<usize>) -> fmt::Result {
    let fits = |art: &str| columns.is_some_and(|cols| art.lines().all(|line| line.len() <= cols));
    if fits(LOGO) {
        writer.write_str(LOGO)
    } else if fits(COMPACT_LOGO) {
        writer.write_str(COMPACT_LOGO)
    } else if columns.is_none_or(|cols| cols >= WORDMARK.len()) {
        writeln!(writer, "{WORDMARK}")
    } else {
        writeln!(writer, "Minix3\nRust")
    }
}
