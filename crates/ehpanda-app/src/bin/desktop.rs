fn main() {
    #[cfg(feature = "desktop")]
    ehpanda_app::desktop::run();
    #[cfg(not(feature = "desktop"))]
    {
        eprintln!("build with --features desktop to run the desktop client");
    }
}
