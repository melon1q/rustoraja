mod native;

fn main() {
    if let Err(error) = native::run() {
        eprintln!("rustoraja: {error}");
        if !std::env::args().any(|argument| argument == "--smoke-test") {
            let _ = rfd::MessageDialog::new()
                .set_title("rustoraja")
                .set_description(&error)
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        std::process::exit(1);
    }
}
