//! Bulb configuration and a background worker that talks to the bulb.
//!
//! The UI never blocks on the network: it updates its own state at once and
//! sends `Cmd`s to a worker thread. The worker drains every queued command
//! before each round trip and keeps only the newest value of each property, so
//! a fast slider drag turns into one `set_properties` per network round trip.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::miio::{self, MiioClient};

pub const CT_MIN: u16 = 1700;
pub const CT_MAX: u16 = 6500;

const SIID_LIGHT: u32 = 2;
const PIID_POWER: u32 = 1;
const PIID_BRIGHT: u32 = 2;
const PIID_CT: u32 = 3;
const PIID_RGB: u32 = 4;

const POLL_EVERY: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Deserialize)]
pub struct BulbConfig {
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default)]
    pub ip: Option<String>,
    pub token: String,
}

fn default_name() -> String {
    "Smart Bulb".into()
}

pub fn config_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".config/lumen-home/bulb.json")
}

/// Loads `~/.config/lumen-home/bulb.json`; `LUMEN_BULB_IP` / `LUMEN_BULB_TOKEN`
/// override it.
pub fn load_config() -> Result<BulbConfig, String> {
    let path = config_path();
    let mut cfg = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<BulbConfig>(&bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?,
        Err(_) => BulbConfig {
            name: default_name(),
            ip: None,
            token: String::new(),
        },
    };
    if let Ok(ip) = std::env::var("LUMEN_BULB_IP") {
        cfg.ip = Some(ip);
    }
    if let Ok(token) = std::env::var("LUMEN_BULB_TOKEN") {
        cfg.token = token;
    }
    if miio::parse_token(&cfg.token).is_none() {
        return Err(format!(
            "No valid 32-hex-character token. Put one in {} or set LUMEN_BULB_TOKEN.",
            path.display()
        ));
    }
    Ok(cfg)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightState {
    pub power: bool,
    pub brightness: u8,
    pub ct: u16,
    pub rgb: u32,
}

impl Default for LightState {
    fn default() -> Self {
        Self {
            power: false,
            brightness: 60,
            ct: 4000,
            rgb: 0xff8a3d,
        }
    }
}

pub enum Cmd {
    Power(bool),
    Brightness(u8),
    Ct(u16),
    Rgb(u32),
}

pub enum Event {
    Connected { ip: Ipv4Addr, did: Option<u32> },
    State(LightState),
    Offline(String),
    Error(String),
}

#[derive(Default)]
struct Pending {
    power: Option<bool>,
    brightness: Option<u8>,
    ct: Option<u16>,
    rgb: Option<u32>,
    refresh: bool,
}

impl Pending {
    fn absorb(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Power(v) => self.power = Some(v),
            Cmd::Brightness(v) => self.brightness = Some(v),
            Cmd::Ct(v) => {
                self.ct = Some(v);
                self.rgb = None;
            }
            Cmd::Rgb(v) => {
                self.rgb = Some(v);
                self.ct = None;
            }
        }
    }

    fn props(&self) -> Vec<Value> {
        let p = |piid, value: Value| json!({"did": "p", "siid": SIID_LIGHT, "piid": piid, "value": value});
        let mut out = Vec::new();
        // Setting a light property while off would be ignored, so any change
        // implies power on unless the user asked for off explicitly.
        let touches_light = self.brightness.is_some() || self.ct.is_some() || self.rgb.is_some();
        match self.power {
            Some(on) => out.push(p(PIID_POWER, json!(on))),
            None if touches_light => out.push(p(PIID_POWER, json!(true))),
            None => {}
        }
        if self.power != Some(false) {
            if let Some(b) = self.brightness {
                out.push(p(PIID_BRIGHT, json!(b.clamp(1, 100))));
            }
            if let Some(k) = self.ct {
                out.push(p(PIID_CT, json!(k.clamp(CT_MIN, CT_MAX))));
            }
            if let Some(rgb) = self.rgb {
                out.push(p(PIID_RGB, json!(rgb & 0xff_ffff)));
            }
        }
        out
    }
}

pub fn spawn_worker(cfg: BulbConfig, events: UnboundedSender<Event>) -> mpsc::Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    std::thread::Builder::new()
        .name("bulb-worker".into())
        .spawn(move || worker(cfg, rx, events))
        .expect("spawn bulb worker");
    tx
}

fn worker(cfg: BulbConfig, rx: mpsc::Receiver<Cmd>, events: UnboundedSender<Event>) {
    let send = |e: Event| {
        let _ = events.unbounded_send(e);
    };
    let token = miio::parse_token(&cfg.token).expect("validated token");

    let ip = match cfg.ip.as_deref().and_then(|s| s.parse::<Ipv4Addr>().ok()) {
        Some(ip) => ip,
        None => match miio::discover(Duration::from_secs(3)) {
            Ok(Some(ip)) => ip,
            _ => {
                send(Event::Offline("No bulb found on the network".into()));
                return;
            }
        },
    };

    let mut client = match MiioClient::new(ip, token) {
        Ok(c) => c,
        Err(e) => {
            send(Event::Offline(e.to_string()));
            return;
        }
    };

    let mut online = false;
    let mut pending = Pending {
        refresh: true,
        ..Default::default()
    };

    loop {
        // Drain the queue so only the latest value of each property is sent.
        while let Ok(cmd) = rx.try_recv() {
            pending.absorb(cmd);
        }

        let props = pending.props();
        let refresh = pending.refresh;
        pending = Pending::default();

        if !props.is_empty() {
            match client.call("set_properties", Value::Array(props)) {
                Ok(result) => {
                    if !online {
                        online = true;
                        send(Event::Connected { ip, did: client.device_id() });
                    }
                    if let Some(msg) = first_prop_error(&result) {
                        send(Event::Error(msg));
                    }
                }
                Err(e) => {
                    online = false;
                    send(Event::Offline(e.to_string()));
                }
            }
        }

        if refresh {
            match read_state(&mut client) {
                Ok(state) => {
                    if !online {
                        online = true;
                        send(Event::Connected { ip, did: client.device_id() });
                    }
                    send(Event::State(state));
                }
                Err(e) => {
                    online = false;
                    send(Event::Offline(e.to_string()));
                }
            }
        }

        match rx.recv_timeout(POLL_EVERY) {
            Ok(cmd) => pending.absorb(cmd),
            Err(RecvTimeoutError::Timeout) => pending.refresh = true,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn first_prop_error(result: &Value) -> Option<String> {
    result.as_array()?.iter().find_map(|r| {
        let code = r.get("code")?.as_i64()?;
        (code != 0).then(|| format!("bulb rejected a setting (code {code})"))
    })
}

pub fn read_state(client: &mut MiioClient) -> miio::Result<LightState> {
    let params: Vec<Value> = [PIID_POWER, PIID_BRIGHT, PIID_CT, PIID_RGB]
        .iter()
        .map(|piid| json!({"did": "p", "siid": SIID_LIGHT, "piid": piid}))
        .collect();
    let result = client.call("get_properties", Value::Array(params))?;
    let mut state = LightState::default();
    for item in result.as_array().into_iter().flatten() {
        let Some(value) = item.get("value") else { continue };
        match item.get("piid").and_then(Value::as_u64).map(|p| p as u32) {
            Some(PIID_POWER) => state.power = value.as_bool().unwrap_or(false),
            Some(PIID_BRIGHT) => {
                state.brightness = value.as_u64().unwrap_or(60).clamp(1, 100) as u8
            }
            Some(PIID_CT) => {
                state.ct = (value.as_u64().unwrap_or(4000) as u16).clamp(CT_MIN, CT_MAX)
            }
            Some(PIID_RGB) => state.rgb = value.as_u64().unwrap_or(0) as u32 & 0xff_ffff,
            _ => {}
        }
    }
    Ok(state)
}
