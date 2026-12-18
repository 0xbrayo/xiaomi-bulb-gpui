mod assets;
mod bulb;
mod miio;
mod ui;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    if std::env::args().any(|a| a == "--probe") {
        return probe(false);
    }
    if std::env::args().any(|a| a == "--probe-write") {
        return probe(true);
    }
    application().with_assets(assets::Assets).run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(400.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Lumen Home".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(14.))),
                }),
                ..Default::default()
            },
            |_, cx| cx.new(ui::LumenHome::new),
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}

/// Connectivity check: prints the bulb's state. With `write`, also writes the
/// current brightness back unchanged to prove the bulb accepts commands.
fn probe(write: bool) {
    let cfg = bulb::load_config().unwrap_or_else(|e| panic!("{e}"));
    let ip = match cfg.ip.as_deref().and_then(|s| s.parse().ok()) {
        Some(ip) => ip,
        None => miio::discover(std::time::Duration::from_secs(3))
            .ok()
            .flatten()
            .expect("no bulb found on the network"),
    };
    let token = miio::parse_token(&cfg.token).unwrap();
    let mut client = miio::MiioClient::new(ip, token).expect("socket");
    let t = std::time::Instant::now();
    match bulb::read_state(&mut client) {
        Ok(s) => println!(
            "{ip} did={:?} power={} brightness={}% ct={}K rgb=#{:06x} ({} ms)",
            client.device_id(),
            s.power,
            s.brightness,
            s.ct,
            s.rgb,
            t.elapsed().as_millis()
        ),
        Err(e) => println!("{ip}: {e}"),
    }
    if write {
        let Ok(s) = bulb::read_state(&mut client) else { return };
        let params = serde_json::json!([{"did": "p", "siid": 2, "piid": 2, "value": s.brightness}]);
        match client.call("set_properties", params) {
            Ok(r) => println!("write brightness={}% (unchanged) -> {r}", s.brightness),
            Err(e) => println!("write failed: {e}"),
        }
    }
}
