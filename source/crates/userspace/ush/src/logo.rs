//! Minix3 ASCII-art boot logo, shown by `ush` right after the system
//! boot log, above the first `user:/>` prompt.

use core::fmt::{self, Write};

pub const LOGO: &str = r#"
 __  __ _       _       _____    ____            _
|  \/  (_)_ __ (_)_  __|___ /   |  _ \ _   _ ___| |_
| |\/| | | '_ \| \ \/ /  |_ \   | |_) | | | / __| __|
| |  | | | | | | |>  <  ___) |  |  _ <| |_| \__ \ |_
|_|  |_|_|_| |_|_/_/\_\|____/   |_| \_\\__,_|___/\__|
"#;

pub fn print_logo(writer: &mut impl Write) -> fmt::Result {
    writer.write_str(LOGO)
}
