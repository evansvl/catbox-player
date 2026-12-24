//! What all web clients here have in common.

use reqwest::blocking::{Client, ClientBuilder};

pub fn builder() -> ClientBuilder {
    let builder = Client::builder();
    // The certificates of the system are only reachable through Java there.
    #[cfg(target_os = "android")]
    let builder = builder.tls_certs_only(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok()),
    );
    builder
}
