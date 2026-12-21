//! Runs the fake server until killed, to try the apps by hand:
//! `cargo run -p fake-catbox --example serve`, then start an app with
//! `CATBOX_PLAYER_SERVER` set to the printed address.

fn main() {
    let userhash = "098f6bcd4621d373cade4e832";
    let server = fake_catbox::FakeCatbox::start(userhash);
    println!("{}", server.url);
    eprintln!("userhash: {userhash}");
    loop {
        std::thread::park();
    }
}
