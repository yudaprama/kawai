//! Scratch probe: fetch the TTS config from the exact reqwest/rustls versions
//! the app links, printing the error source chain.

use std::error::Error as _;

fn main() {
    let url = std::env::args().nth(1).expect("url");
    let client = kawai_http_client::client();
    let rt = tokio::runtime::Runtime::new().expect("rt");
    match rt.block_on(async {
        let resp = client.get(&url).send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        Ok::<_, reqwest::Error>((status, bytes.len()))
    }) {
        Ok((status, len)) => println!("OK {status} {len} bytes"),
        Err(e) => {
            println!("ERR display: {e}");
            let mut src = e.source();
            while let Some(s) = src {
                println!("  cause: {s}");
                src = s.source();
            }
        }
    }
}
