//! Lumen Home UI: a device list and a bulb control screen.

use std::cell::Cell;
use std::net::Ipv4Addr;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, SharedString, Task, Window, canvas, div, hsla,
    linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba, svg,
};

use crate::bulb::{self, CT_MAX, CT_MIN, Cmd, Event, LightState};

// ---------- palette ----------
const BG: u32 = 0xf3f4f6;
const CARD: u32 = 0xffffff;
const INK: u32 = 0x16181d;
const MUTED: u32 = 0x8a8f98;
const LINE: u32 = 0xe6e8ec;
const ACCENT: u32 = 0xf59e0b;
const DANGER: u32 = 0xe5484d;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Home,
    Detail,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Devices,
    Me,
}

#[derive(Clone, Copy, PartialEq)]
enum Room {
    All,
    Bedroom,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    White,
    Color,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Brightness,
    Ct,
    Hue,
    Sat,
}

enum Conn {
    Connecting,
    Online { ip: Ipv4Addr, did: Option<u32> },
    Offline(String),
    Unconfigured(String),
}

#[derive(Default)]
struct SliderBounds {
    brightness: Rc<Cell<Bounds<Pixels>>>,
    ct: Rc<Cell<Bounds<Pixels>>>,
    hue: Rc<Cell<Bounds<Pixels>>>,
    sat: Rc<Cell<Bounds<Pixels>>>,
}

impl SliderBounds {
    fn get(&self, d: Drag) -> Bounds<Pixels> {
        match d {
            Drag::Brightness => self.brightness.get(),
            Drag::Ct => self.ct.get(),
            Drag::Hue => self.hue.get(),
            Drag::Sat => self.sat.get(),
        }
    }
}

struct Scene {
    name: &'static str,
    brightness: u8,
    ct: u16,
}

const SCENES: [Scene; 4] = [
    Scene { name: "Read", brightness: 100, ct: 4500 },
    Scene { name: "Relax", brightness: 45, ct: 2700 },
    Scene { name: "Focus", brightness: 100, ct: 6000 },
    Scene { name: "Night", brightness: 5, ct: 1800 },
];

const SWATCHES: [u32; 6] = [0xff3b30, 0xff9500, 0xffd60a, 0x34c759, 0x0a84ff, 0xbf5af2];

pub struct LumenHome {
    name: SharedString,
    cmd: Option<mpsc::Sender<Cmd>>,
    conn: Conn,
    error: Option<SharedString>,
    light: LightState,
    known: bool,
    hue: f32,
    sat: f32,
    mode: Mode,
    screen: Screen,
    tab: Tab,
    room: Room,
    drag: Option<Drag>,
    last_local_change: Instant,
    sliders: SliderBounds,
    _events: Option<Task<()>>,
}

impl LumenHome {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            name: "Smart Bulb".into(),
            cmd: None,
            conn: Conn::Connecting,
            error: None,
            light: LightState::default(),
            known: false,
            hue: 30.,
            sat: 1.,
            mode: Mode::White,
            screen: Screen::Home,
            tab: Tab::Devices,
            room: Room::All,
            drag: None,
            last_local_change: Instant::now() - Duration::from_secs(60),
            sliders: SliderBounds::default(),
            _events: None,
        };

        // Developer aid: open straight on a screen, e.g. LUMEN_SCREEN=detail.
        match std::env::var("LUMEN_SCREEN").as_deref() {
            Ok("detail") => this.screen = Screen::Detail,
            Ok("colour") | Ok("color") => {
                this.screen = Screen::Detail;
                this.mode = Mode::Color;
            }
            Ok("me") => this.tab = Tab::Me,
            _ => {}
        }

        match bulb::load_config() {
            Ok(cfg) => {
                this.name = cfg.name.clone().into();
                let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
                this.cmd = Some(bulb::spawn_worker(cfg, tx));
                this._events = Some(cx.spawn(async move |this, cx| {
                    while let Some(ev) = rx.next().await {
                        if this.update(cx, |this, cx| this.on_event(ev, cx)).is_err() {
                            break;
                        }
                    }
                }));
            }
            Err(msg) => this.conn = Conn::Unconfigured(msg),
        }
        this
    }

    // ---------- bulb plumbing ----------

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected { ip, did } => {
                self.conn = Conn::Online { ip, did };
                self.error = None;
            }
            Event::Offline(msg) => self.conn = Conn::Offline(msg),
            Event::Error(msg) => self.error = Some(msg.into()),
            Event::State(state) => {
                // A poll may race with the user's own edits; local state wins
                // while they are interacting.
                let busy = self.drag.is_some()
                    || self.last_local_change.elapsed() < Duration::from_millis(2500);
                if !busy && (!self.known || state != self.light) {
                    if self.known && state.rgb != self.light.rgb {
                        self.mode = Mode::Color;
                    } else if self.known && state.ct != self.light.ct {
                        self.mode = Mode::White;
                    }
                    self.light = state;
                    let (h, s) = rgb_to_hs(state.rgb);
                    self.hue = h;
                    self.sat = s;
                    self.known = true;
                }
            }
        }
        cx.notify();
    }

    fn send(&mut self, cmd: Cmd) {
        self.last_local_change = Instant::now();
        if let Some(tx) = &self.cmd {
            let _ = tx.send(cmd);
        }
    }

    fn online(&self) -> bool {
        matches!(self.conn, Conn::Online { .. })
    }

    fn set_power(&mut self, on: bool, cx: &mut Context<Self>) {
        self.light.power = on;
        self.send(Cmd::Power(on));
        cx.notify();
    }

    fn set_brightness(&mut self, b: u8) {
        let b = b.clamp(1, 100);
        if b == self.light.brightness && self.light.power {
            return;
        }
        self.light.brightness = b;
        self.light.power = true;
        self.send(Cmd::Brightness(b));
    }

    fn set_ct(&mut self, k: u16) {
        let k = k.clamp(CT_MIN, CT_MAX);
        self.mode = Mode::White;
        if k == self.light.ct && self.light.power {
            return;
        }
        self.light.ct = k;
        self.light.power = true;
        self.send(Cmd::Ct(k));
    }

    fn set_color(&mut self, hue: f32, sat: f32) {
        self.hue = hue.rem_euclid(360.);
        self.sat = sat.clamp(0., 1.);
        self.mode = Mode::Color;
        let rgb = hsv_to_rgb(self.hue, self.sat, 1.);
        if rgb == self.light.rgb && self.light.power {
            return;
        }
        self.light.rgb = rgb;
        self.light.power = true;
        self.send(Cmd::Rgb(rgb));
    }

    fn apply_drag(&mut self, d: Drag, pos: Point<Pixels>) {
        let b = self.sliders.get(d);
        if b.size.width <= px(0.) || b.size.height <= px(0.) {
            return;
        }
        let fx = ((pos.x - b.origin.x) / b.size.width).clamp(0., 1.);
        let fy = (1. - (pos.y - b.origin.y) / b.size.height).clamp(0., 1.);
        match d {
            Drag::Brightness => self.set_brightness((1. + fy * 99.).round() as u8),
            Drag::Ct => {
                let k = CT_MIN as f32 + fx * (CT_MAX - CT_MIN) as f32;
                self.set_ct(((k / 50.).round() * 50.) as u16)
            }
            Drag::Hue => self.set_color(fx * 359.9, self.sat),
            Drag::Sat => self.set_color(self.hue, fx.max(0.05)),
        }
    }

    fn start_drag(&mut self, d: Drag, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.drag = Some(d);
        self.apply_drag(d, ev.position);
        cx.stop_propagation();
        cx.notify();
    }

    /// The color the bulb is emitting right now (for glows and fills).
    fn glow(&self) -> Hsla {
        match self.mode {
            Mode::White => kelvin_to_rgb(self.light.ct).into(),
            Mode::Color => rgb(self.light.rgb).into(),
        }
    }

    fn status_line(&self) -> SharedString {
        match &self.conn {
            Conn::Connecting => "Connecting…".into(),
            Conn::Unconfigured(_) => "Not set up".into(),
            Conn::Offline(_) => "Offline".into(),
            Conn::Online { .. } if !self.light.power => "Off".into(),
            Conn::Online { .. } => format!("On · {}%", self.light.brightness).into(),
        }
    }

    // ---------- views ----------

    fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lights_on = (self.online() && self.light.power) as u8;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .px_5()
                    .pt(px(48.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(26.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(INK))
                            .child(if self.tab == Tab::Devices { "My Home" } else { "Me" }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(if self.tab == Tab::Devices {
                                format!("1 device · {lights_on} light on")
                            } else {
                                "Device & connection".to_string()
                            }),
                    ),
            )
            .child(match self.tab {
                Tab::Devices => self.render_devices(cx),
                Tab::Me => self.render_me(),
            })
            .child(self.render_tabbar(cx))
            .into_any_element()
    }

    fn render_devices(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let chip = |id: &'static str, label: &'static str, room: Room, this: &Self, cx: &mut Context<Self>| {
            let active = this.room == room;
            div()
                .id(id)
                .px_4()
                .py(px(7.))
                .rounded_full()
                .text_sm()
                .cursor_pointer()
                .when(active, |d| d.bg(rgb(INK)).text_color(rgb(0xffffff)))
                .when(!active, |d| d.bg(rgb(CARD)).text_color(rgb(INK)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.room = room;
                    cx.notify();
                }))
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .px_5()
            .pt_4()
            .gap_4()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(chip("room-all", "All devices", Room::All, self, cx))
                    .child(chip("room-bed", "Bedroom", Room::Bedroom, self, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(self.render_device_card(cx))
                    .child(div().flex_1()),
            )
            .when_some(self.config_problem(), |d, msg| d.child(notice(msg)))
            .into_any_element()
    }

    fn config_problem(&self) -> Option<SharedString> {
        match &self.conn {
            Conn::Unconfigured(m) => Some(m.clone().into()),
            Conn::Offline(m) => Some(format!("Can't reach the bulb: {m}").into()),
            _ => None,
        }
    }

    fn render_device_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.online() && self.light.power;
        let glow = self.glow();
        let online = self.online();
        div()
            .id("device-card")
            .flex_1()
            .h(px(140.))
            .p_4()
            .rounded(px(20.))
            .bg(rgb(CARD))
            .flex()
            .flex_col()
            .justify_between()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(0xfafafa)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.screen = Screen::Detail;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_start()
                    .child(
                        div()
                            .size(px(44.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if on { glow.opacity(0.22) } else { rgb(BG).into() })
                            .child(
                                svg()
                                    .path("bulb")
                                    .size(px(24.))
                                    .text_color(if on { darken(glow) } else { rgb(MUTED).into() }),
                            ),
                    )
                    .child(
                        div()
                            .id("card-power")
                            .size(px(34.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if on { rgb(ACCENT) } else { rgb(BG) })
                            .when(!online, |d| d.opacity(0.4))
                            .child(svg().path("power").size(px(16.)).text_color(if on {
                                rgb(0xffffff)
                            } else {
                                rgb(MUTED)
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if this.online() {
                                    this.set_power(!this.light.power, cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_color(rgb(INK))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if on { rgb(INK) } else { rgb(MUTED) })
                            .child(self.status_line()),
                    ),
            )
            .into_any_element()
    }

    fn render_me(&self) -> AnyElement {
        let (status, ip, did) = match &self.conn {
            Conn::Online { ip, did } => (
                "Online".to_string(),
                ip.to_string(),
                did.map(|d| d.to_string()).unwrap_or_else(|| "—".into()),
            ),
            Conn::Connecting => ("Connecting…".into(), "—".into(), "—".into()),
            Conn::Offline(m) => (format!("Offline ({m})"), "—".into(), "—".into()),
            Conn::Unconfigured(_) => ("Not set up".into(), "—".into(), "—".into()),
        };
        let row = |k: &'static str, v: String| {
            div()
                .flex()
                .justify_between()
                .gap_4()
                .py_3()
                .border_b_1()
                .border_color(rgb(LINE))
                .child(div().text_sm().text_color(rgb(MUTED)).child(k))
                .child(div().text_sm().text_color(rgb(INK)).text_right().child(v))
        };
        div()
            .flex_1()
            .px_5()
            .pt_4()
            .child(
                div()
                    .px_4()
                    .rounded(px(20.))
                    .bg(rgb(CARD))
                    .child(row("Device", self.name.to_string()))
                    .child(row("Status", status))
                    .child(row("IP address", ip))
                    .child(row("Device ID", did))
                    .child(row("Protocol", "miIO / MIoT (local)".into()))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_4()
                            .py_3()
                            .child(div().text_sm().text_color(rgb(MUTED)).child("Config"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(INK))
                                    .child(bulb::config_path().display().to_string()),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_tabbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let item = |id: &'static str, icon: &'static str, label: &'static str, tab: Tab, this: &Self, cx: &mut Context<Self>| {
            let active = this.tab == tab;
            let color = if active { rgb(INK) } else { rgb(MUTED) };
            div()
                .id(id)
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .child(svg().path(icon).size(px(22.)).text_color(color))
                .child(
                    div()
                        .text_xs()
                        .text_color(color)
                        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.tab = tab;
                    cx.notify();
                }))
        };
        div()
            .flex()
            .pt_3()
            .pb_5()
            .bg(rgb(CARD))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(item("tab-home", "home", "Home", Tab::Devices, self, cx))
            .child(item("tab-me", "user", "Me", Tab::Me, self, cx))
            .into_any_element()
    }

    fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.online() && self.light.power;
        let glow = self.glow();
        let top = if on { glow.opacity(0.45) } else { rgb(0xdfe1e5).into() };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .bg(linear_gradient(
                180.,
                linear_color_stop(top, 0.),
                linear_color_stop(rgb(BG), 0.55),
            ))
            // header
            .child(
                div()
                    .pt(px(40.))
                    .px_4()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("back")
                            .size(px(36.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba(0xffffffcc))
                            .cursor_pointer()
                            .child(svg().path("back").size(px(18.)).text_color(rgb(INK)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.screen = Screen::Home;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK))
                                    .child(self.name.clone()),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(self.status_line())),
                    )
                    .child(div().size(px(36.))),
            )
            .when_some(self.error.clone(), |d, e| d.child(div().px_5().pt_2().child(notice(e))))
            .when_some(self.config_problem(), |d, e| d.child(div().px_5().pt_2().child(notice(e))))
            // brightness pill
            .child(
                div()
                    .flex()
                    .justify_center()
                    .flex_1()
                    .min_h(px(120.))
                    .pt_5()
                    .pb_4()
                    .child(self.render_brightness(on, glow, cx)),
            )
            // mode switch
            .child(div().px_5().child(self.render_mode_switch(cx)))
            // controls panel
            .child(
                div()
                    .px_5()
                    .pt_3()
                    .child(match self.mode {
                        Mode::White => self.render_white_panel(cx),
                        Mode::Color => self.render_color_panel(cx),
                    }),
            )
            // power
            .child(
                div().flex().justify_center().pt_4().pb_6().child(
                    div()
                        .id("big-power")
                        .size(px(64.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .shadow_md()
                        .bg(if on { rgb(ACCENT) } else { rgb(CARD) })
                        .when(!self.online(), |d| d.opacity(0.4))
                        .child(svg().path("power").size(px(26.)).text_color(if on {
                            rgb(0xffffff)
                        } else {
                            rgb(INK)
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.online() {
                                this.set_power(!this.light.power, cx);
                            }
                        })),
                ),
            )
            .into_any_element()
    }

    fn render_brightness(&mut self, on: bool, glow: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let frac = self.light.brightness as f32 / 100.;
        let cell = self.sliders.brightness.clone();
        let label: SharedString = if on {
            format!("{}%", self.light.brightness).into()
        } else {
            "Off".into()
        };
        div()
            .id("brightness")
            .relative()
            .w(px(132.))
            .h_full()
            .max_h(px(290.))
            .rounded(px(40.))
            .overflow_hidden()
            .bg(rgba(0x0000000f))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.online() {
                        this.start_drag(Drag::Brightness, ev, cx)
                    }
                }),
            )
            .child(
                canvas(move |b, _, _| cell.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(relative(frac))
                    .bg(if on { glow } else { rgb(0xc9ccd2).into() }),
            )
            .child(
                div()
                    .absolute()
                    .top_5()
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_size(px(30.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if on && frac > 0.85 { rgb(0x3d2a00) } else { rgb(INK) })
                    .child(label),
            )
            .child(
                div()
                    .absolute()
                    .bottom_5()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(svg().path("sun").size(px(22.)).text_color(rgba(0x00000080))),
            )
            .into_any_element()
    }

    fn render_mode_switch(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let seg = |id: &'static str, icon: &'static str, label: &'static str, mode: Mode, this: &Self, cx: &mut Context<Self>| {
            let active = this.mode == mode;
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .py_2()
                .rounded_full()
                .cursor_pointer()
                .when(active, |d| d.bg(rgb(CARD)).shadow_sm())
                .child(svg().path(icon).size(px(16.)).text_color(rgb(INK)))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(INK))
                        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.mode != mode && this.online() {
                        match mode {
                            Mode::White => this.set_ct(this.light.ct),
                            Mode::Color => this.set_color(this.hue, this.sat),
                        }
                        // Force-send even if the value matched what we had.
                        this.last_local_change = Instant::now();
                    }
                    this.mode = mode;
                    cx.notify();
                }))
        };
        div()
            .flex()
            .p_1()
            .rounded_full()
            .bg(rgba(0x0000000d))
            .child(seg("mode-white", "sun", "White", Mode::White, self, cx))
            .child(seg("mode-color", "palette", "Colour", Mode::Color, self, cx))
            .into_any_element()
    }

    fn render_white_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let frac = (self.light.ct - CT_MIN) as f32 / (CT_MAX - CT_MIN) as f32;
        let ct_track = div().size_full().rounded_full().bg(linear_gradient(
            90.,
            linear_color_stop(kelvin_to_rgb(CT_MIN), 0.),
            linear_color_stop(kelvin_to_rgb(CT_MAX), 1.),
        ));
        let scenes = SCENES.iter().enumerate().map(|(i, s)| {
            let active = self.light.power && self.light.ct == s.ct && self.light.brightness == s.brightness;
            let (b, k) = (s.brightness, s.ct);
            div()
                .id(("scene", i))
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .py_2()
                .rounded(px(14.))
                .cursor_pointer()
                .bg(if active { rgb(0xfff4dc) } else { rgb(BG) })
                .child(div().size(px(14.)).rounded_full().bg(kelvin_to_rgb(k)).border_1().border_color(rgba(0x00000014)))
                .child(div().text_xs().text_color(rgb(INK)).child(s.name))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.online() {
                        this.set_ct(k);
                        this.set_brightness(b);
                        cx.notify();
                    }
                }))
        }).collect::<Vec<_>>();
        panel()
            .child(panel_label("Colour temperature", format!("{}K", self.light.ct)))
            .child(self.slider(Drag::Ct, "ct", frac, ct_track, kelvin_to_rgb(self.light.ct).into(), cx))
            .child(panel_label("Scenes", String::new()))
            .child(div().flex().gap_2().children(scenes))
            .into_any_element()
    }

    fn render_color_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Rainbow from six two-stop gradient segments (GPUI gradients have 2 stops).
        let hue_track = div().size_full().flex().children((0..6).map(|i| {
            let a = hsla(i as f32 / 6., 1., 0.5, 1.);
            let b = hsla((i + 1) as f32 / 6., 1., 0.5, 1.);
            div()
                .flex_1()
                .h_full()
                .when(i == 0, |d| d.rounded_l_full())
                .when(i == 5, |d| d.rounded_r_full())
                .bg(linear_gradient(90., linear_color_stop(a, 0.), linear_color_stop(b, 1.)))
        }));
        let pure = hsla(self.hue / 360., 1., 0.5, 1.);
        let sat_track = div().size_full().rounded_full().bg(linear_gradient(
            90.,
            linear_color_stop(rgb(0xffffff), 0.),
            linear_color_stop(pure, 1.),
        ));
        let current: Hsla = rgb(self.light.rgb).into();
        let swatches = SWATCHES.iter().enumerate().map(|(i, &c)| {
            let active = self.light.rgb == c;
            div()
                .id(("swatch", i))
                .size(px(34.))
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(c))
                .border_2()
                .border_color(if active { rgb(INK) } else { rgb(CARD) })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.online() {
                        let (h, s) = rgb_to_hs(c);
                        this.set_color(h, s);
                        cx.notify();
                    }
                }))
        }).collect::<Vec<_>>();
        panel()
            .child(panel_label("Hue", format!("{:.0}°", self.hue)))
            .child(self.slider(Drag::Hue, "hue", self.hue / 360., hue_track, pure, cx))
            .child(panel_label("Saturation", format!("{:.0}%", self.sat * 100.)))
            .child(self.slider(Drag::Sat, "sat", self.sat, sat_track, current, cx))
            .child(div().flex().justify_between().pt_1().children(swatches))
            .into_any_element()
    }

    fn slider(
        &mut self,
        drag: Drag,
        id: &'static str,
        frac: f32,
        track: impl IntoElement,
        thumb: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cell = match drag {
            Drag::Ct => self.sliders.ct.clone(),
            Drag::Hue => self.sliders.hue.clone(),
            Drag::Sat => self.sliders.sat.clone(),
            Drag::Brightness => self.sliders.brightness.clone(),
        };
        div()
            .id(id)
            .relative()
            .h(px(32.))
            .mx(px(4.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if this.online() {
                        this.start_drag(drag, ev, cx)
                    }
                }),
            )
            .child(track)
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .left(relative(frac.clamp(0., 1.)))
                    .ml(px(-18.))
                    .size(px(36.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .shadow_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(24.)).rounded_full().bg(thumb)),
            )
            .into_any_element()
    }
}

impl Render for LumenHome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.screen {
            Screen::Home => self.render_home(cx),
            Screen::Detail => self.render_detail(cx),
        };
        div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .font_family(".SystemUIFont")
            .text_color(rgb(INK))
            // Window-wide drag tracking so sliders keep following the pointer
            // when it leaves the track.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if let Some(d) = this.drag {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.drag = None;
                    } else {
                        this.apply_drag(d, ev.position);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(body)
    }
}

// ---------- small building blocks ----------

fn panel() -> gpui::Div {
    div().flex().flex_col().gap_3().p_4().rounded(px(22.)).bg(rgb(CARD))
}

fn panel_label(title: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(rgb(INK)).child(title))
        .child(div().text_sm().text_color(rgb(MUTED)).child(value))
}

fn notice(msg: SharedString) -> impl IntoElement {
    div()
        .px_3()
        .py_2()
        .rounded(px(12.))
        .bg(rgba(0xe5484d1a))
        .text_xs()
        .text_color(rgb(DANGER))
        .child(msg)
}

fn darken(c: Hsla) -> Hsla {
    hsla(c.h, c.s, (c.l * 0.55).min(0.45), 1.)
}

// ---------- color math ----------

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let c = v * s;
    let hp = (h / 60.) % 6.;
    let x = c * (1. - ((hp % 2.) - 1.).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = v - c;
    let to = |f: f32| ((f + m) * 255.).round().clamp(0., 255.) as u32;
    (to(r) << 16) | (to(g) << 8) | to(b)
}

fn rgb_to_hs(rgb: u32) -> (f32, f32) {
    let r = ((rgb >> 16) & 0xff) as f32 / 255.;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.;
    let b = (rgb & 0xff) as f32 / 255.;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0. {
        0.
    } else if max == r {
        60. * (((g - b) / d).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / d + 2.)
    } else {
        60. * ((r - g) / d + 4.)
    };
    let s = if max == 0. { 0. } else { d / max };
    (h, s.max(0.05))
}

/// Approximate color of a black-body light source, for on-screen previews.
fn kelvin_to_rgb(k: u16) -> gpui::Rgba {
    let t = k as f32 / 100.;
    let r = if t <= 66. { 255. } else { 329.7 * (t - 60.).powf(-0.1332) };
    let g = if t <= 66. {
        99.47 * t.ln() - 161.12
    } else {
        288.12 * (t - 60.).powf(-0.0755)
    };
    let b = if t >= 66. {
        255.
    } else if t <= 19. {
        0.
    } else {
        138.52 * (t - 10.).ln() - 305.04
    };
    let c = |v: f32| v.clamp(0., 255.).round() as u32;
    rgb((c(r) << 16) | (c(g) << 8) | c(b))
}
