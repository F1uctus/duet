use axum::serve::ListenerExt;
use duet_protocol::Mode;
use duet_rooms::{Hub, IceConfig, WebAssets};
use std::{env, net::SocketAddr, path::PathBuf};

fn urls(name: &str) -> Vec<String> {
    env::var(name)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let address: SocketAddr = env::var("DUET_HTTP_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".into())
        .parse()?;
    let origin = env::var("DUET_PUBLIC_ORIGIN").unwrap_or_else(|_| format!("http://{address}"));
    let hub = Hub::new(
        Mode::Remote,
        IceConfig {
            stun: urls("DUET_STUN_URLS"),
            turn: urls("DUET_TURN_URLS"),
            turn_secret: env::var("DUET_TURN_SECRET")
                .ok()
                .filter(|value| !value.is_empty()),
        },
    );
    let _maintenance = hub.maintenance();
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Serving {}", listener.local_addr()?);
    let web = WebAssets {
        directory: env::var_os("DUET_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "dist/web".into()),
        bundled: &[],
    };
    axum::serve(
        listener.tap_io(|socket| {
            let _ = socket.set_nodelay(true);
        }),
        duet_rooms::router(hub, web, origin),
    )
    .await?;
    Ok(())
}
