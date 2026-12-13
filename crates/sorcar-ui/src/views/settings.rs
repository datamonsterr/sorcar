//! Settings use the same embedded runtime as desktop chat.
use crate::model::bridge::SharedBridge;
use gpui::{AsyncApp, Context, Entity, WeakEntity, Window, div, prelude::*, rgb};
use serde_json::{Value, json};
use sorcar_ui_kit::{Button, ButtonStyle, TextInput, theme::Palette};

mod invite;
mod login;
pub(crate) use login::ManualLogin;
impl gpui::EventEmitter<ManualLogin> for Settings {}
mod routing;
const ACCOUNTS: &str = "account.list";
const ROUTING: &str = "settings.levels";
const MACHINES: &str = "settings.machines";

pub(crate) struct Settings {
    bridge: SharedBridge,
    page: &'static str,
    data: Value,
    busy: bool,
    strategy: String,
    message: String,
    input: Entity<TextInput>,
    login: Option<String>,
    invite: Option<qrcodegen::QrCode>,
    routing: routing::Routing,
}
fn field(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::Null => "—".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => "—".into(),
    }
}

impl Settings {
    pub(crate) fn new(bridge: SharedBridge, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("settings-input", cx));
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        let mut s = Self {
            bridge,
            page: ACCOUNTS,
            data: Value::Null,
            busy: false,
            strategy: String::new(),
            message: String::new(),
            input,
            login: None,
            invite: None,
            routing: routing::Routing::new(cx),
        };
        s.request(ACCOUNTS, json!({}), cx);
        s
    }
    fn request(&mut self, method: &'static str, params: Value, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if matches!(method, ACCOUNTS | MACHINES | ROUTING) {
            self.routing.cleared(cx);
            self.page = method;
            self.data = Value::Null;
            self.input.update(cx, |i, cx| {
                i.reset(
                    "",
                    match method {
                        MACHINES => "Invite link, LAN code or number for cap or priority",
                        ROUTING => "Task description for preview",
                        _ => "Account name to confirm removal or add a new account",
                    },
                    cx,
                )
            });
        }
        self.invite = None;
        self.busy = true;
        self.message = String::new();
        cx.notify();
        let params = if method == ACCOUNTS {
            json!({"suggestions":true})
        } else {
            params
        };
        let bridge = self.bridge.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge.call(method, params) })
                .await;
            this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Err(e) if method=="account.moveHere"=>{
                        s.message=if e.message.contains("account_busy"){"SO refused the move because the account is busy."}else{"SO could not verify a safe handoff. Check the current holder and retry."}.into();
                    }
                    Err(e) if method=="settings.join"=>{
                        let reason=["expired","unreachable","invalid","already_used","cancelled"].into_iter().find(|r|e.message.contains(r)).unwrap_or("refused");
                        s.message=format!("SO join {reason}. Request a fresh invite from the other machine.");
                    }
                    Err(_) => {
                        s.message =
                            "SO could not complete this request. Check the settings and retry."
                                .into()
                    }
                    Ok(v) => s.response(method, v, cx),
                }
                cx.notify();
            })
            .ok(); // ignore: settings tab closed
        })
        .detach();
    }
    fn response(&mut self, method: &str, v: Value, cx: &mut Context<Self>) {
        match method {
            ACCOUNTS | MACHINES => self.data = v,
            ROUTING => {
                self.routing.load(&v["levels"], cx);
                self.data = v;
                self.request("settings.provider", json!({}), cx);
            }
            "settings.provider" => {
                self.routing.saved(&v);
                self.strategy.clear();
                self.request("settings.machineSet", json!({"field":"strategy"}), cx);
            }
            "settings.machineSet" if self.page == ROUTING => self.strategy = field(&v, "strategy"),
            "settings.providerSave" => self.routing.saved(&v),
            "settings.invite" => {
                self.invite = invite::encode(&field(&v, "link"));
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let lifetime = v["expires"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_sub(now);
                let message = field(&v, "code");
                cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(lifetime.min(600)))
                        .await;
                    this.update(cx, |s, cx| {
                        if s.invite.is_some() && s.message.contains(&message) {
                            s.invite = None;
                            s.message =
                                "Invite expired. Choose Add machine for a new invite.".to_owned();
                            cx.notify();
                        }
                    })
                    .ok(); // ignore: panel closed
                })
                .detach();
                self.message = format!(
                    "LAN code  {}    •    Expires {}\n{}",
                    field(&v, "code"),
                    field(&v, "expires"),
                    field(&v, "link")
                )
            }
            "account.login" | "account.loginPoll" if v["done"] != true => {
                self.login = v["loginId"].as_str().map(str::to_owned);
                if let Some(command) = login::interactive(&v) {
                    cx.emit(command);
                }
                let code = v["output_tail"]
                    .as_str()
                    .and_then(login::device_code)
                    .unwrap_or("");
                self.message = format!(
                    "Sign in  {}    {}    {code}",
                    field(&v, "mode"),
                    field(&v, "url")
                );
            }
            "account.routePreview" => {
                self.message = format!(
                    "Level {}   {} / {}   {}\n{}\nAlternatives {}",
                    field(&v, "level"),
                    field(&v, "harness"),
                    field(&v, "model"),
                    field(&v, "account"),
                    field(&v, "rationale"),
                    v["alternatives"]
                )
            }
            _ => {
                if method.starts_with("account.login") {
                    self.login = None;
                }
                self.request(self.page, json!({}), cx);
            }
        }
    }
    fn account_actions(&self, row: &Value, text: &str) -> Vec<Command<'static>> {
        let name = field(row, "name");
        let args = json!({"account":name});
        let mut actions = vec![
            if row["disabled"] == true {
                ("Enable", "account.enable", args.clone())
            } else {
                ("Disable", "account.disable", args.clone())
            },
            ("Flag 2h", "account.flag", json!({"account":name,"hours":2})),
            (
                "Clear flag",
                "account.flag",
                json!({"account":name,"clear":true}),
            ),
        ];
        if row["holder"].is_string() {
            actions.push(("Move here", "account.moveHere", args.clone()));
        }
        if row["needs_sign_in"] == true && self.login.is_none() {
            actions.push(("Sign in", "account.login", args));
        }
        if name == text {
            actions.push((
                "Remove",
                "account.remove",
                json!({"account":name,"confirm":text}),
            ));
        }
        actions
    }
    fn controls(
        &self,
        id: &str,
        actions: Vec<Command>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (label, method, args) in actions {
            let button = Button::render(
                format!("settings-{id}-{label}"),
                label.to_string(),
                if self.busy {
                    ButtonStyle::Disabled
                } else {
                    ButtonStyle::Accent
                },
                p,
            );
            buttons = buttons.child(
                button
                    .on_click(cx.listener(move |s, _, _, cx| s.request(method, args.clone(), cx))),
            );
        }
        buttons
    }
    fn accounts(&self, text: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut d = div().flex().flex_col().gap_3();
        let rows = self.data["rows"].as_array().map_or(&[][..], Vec::as_slice);
        for row in rows {
            let name = field(row, "name");
            d = d
                .child(format!(
                    "{}   {}   {}   {}   Holder {}   Load {}   Headroom {}   5h {}%   Week {}%   {}",
                    name,
                    field(row, "harness"),
                    if row["disabled"] == true {
                        "Disabled"
                    } else {
                        "Enabled"
                    },
                    field(row, "signed_in"),
                    field(row,"holder"),
                    field(row, "load"),
                    field(row, "status"),
                    field(row, "five_hour_remaining"),
                    field(row, "weekly_remaining"),
                    field(row, "cooldown")
                ))
                .child(self.controls(&name, self.account_actions(row, text), p, cx));
        }
        let mut commands = vec![];
        for harness in ["codex", "claude", "agy", "opencode"] {
            let name = if text.is_empty() {
                let Some(suggestion) = self.data["suggestions"][harness].as_str() else {
                    continue;
                };
                suggestion.to_owned()
            } else {
                text.to_owned()
            };
            commands.push((
                format!("Add {harness} as {name}"),
                json!({"harness":harness,"account":name}),
            ));
        }
        for (label, args) in commands {
            d = d.child(self.controls("add", vec![(&label, "account.add", args)], p, cx));
        }
        if let Some(login) = &self.login {
            d = d.child(self.controls(
                "login",
                vec![
                    (
                        "Check sign-in",
                        "account.loginPoll",
                        json!({"loginId":login}),
                    ),
                    (
                        "Cancel sign-in",
                        "account.loginCancel",
                        json!({"loginId":login}),
                    ),
                ],
                p,
                cx,
            ));
        }
        d
    }
    fn machines(&self, text: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut commands = vec![("Add machine", "settings.invite", json!({}))];
        if !text.is_empty() {
            commands.push((
                "Join",
                "settings.join",
                if text.starts_with("so://") {
                    json!({"link":text})
                } else {
                    json!({"code":text})
                },
            ));
        }
        let mut d = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.controls("mesh", commands, p, cx));
        if let Some(code) = self.invite.clone() {
            d = d.child(invite::symbol(code));
        }
        d = d.child("To pair devices, choose Add machine here. On the other device enter the LAN code or private invite link and choose Join. Refresh Machines on both devices to check the connection below. Keep invite links private.")
            .child(Button::render(
                "mesh-guide",
                "Mesh setup guide".to_owned(),
                ButtonStyle::Accent,
                p,
            )
            .on_click(|_, _, cx| {
                cx.open_url("https://github.com/datamonsterr/so/blob/main/docs/guide/mesh.md")
            }),
        );
        for m in self.data.as_array().into_iter().flatten() {
            let name = field(m, "name");
            let enabled = m["enabled"] == true;
            let mut actions = vec![(
                if enabled { "Disable" } else { "Enable" },
                "settings.machineSet",
                json!({"machine":name,"field":"enabled","value":!enabled}),
            )];
            if let Ok(n) = text.parse::<i32>() {
                actions.push((
                    "Set priority",
                    "settings.machineSet",
                    json!({"machine":name,"field":"priority","value":n}),
                ));
                if n > 0 {
                    actions.push((
                        "Set cap",
                        "settings.machineSet",
                        json!({"machine":name,"field":"cap","value":n}),
                    ));
                }
            }
            d = d
                .child(format!(
                    "{}   {}   Active {}/{}   Queued {}   Priority {}   Accounts {}   {}   Age {}s",
                    name,
                    field(m, "status"),
                    field(m, "runs"),
                    field(m, "cap"),
                    field(m, "queued"),
                    field(m, "priority"),
                    field(m, "held_accounts"),
                    m["held_names"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    field(m, "status_age_s")
                ))
                .child(self.controls(&name, actions, p, cx));
        }
        d
    }
}
type Command<'a> = (&'a str, &'static str, Value);
impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(window, cx);
        let text = self.input.read(cx).text().to_string();
        let content = match self.page {
            MACHINES => self.machines(&text, &p, cx),
            ROUTING => self.routing(&text, &p, cx),
            _ => self.accounts(&text, &p, cx),
        };
        div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .p_4()
            .child(self.controls(
                "navigation",
                vec![
                    ("Accounts", ACCOUNTS, json!({})),
                    ("Routing", ROUTING, json!({})),
                    ("Machines", MACHINES, json!({})),
                ],
                &p,
                cx,
            ))
            .child(div().py_3().child(self.input.clone()))
            .child(div().py_2().child(if self.busy {
                "Loading…".into()
            } else {
                self.message.clone()
            }))
            .child(content)
    }
}
