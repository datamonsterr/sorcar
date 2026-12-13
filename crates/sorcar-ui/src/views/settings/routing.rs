//! SO owns provider secrets. The key is read only at submit time.
use super::*;

pub(super) struct Routing {
    levels: Vec<Entity<TextInput>>,
    model: Entity<TextInput>,
    account: Entity<TextInput>,
    key: Entity<TextInput>,
    saved: String,
}
fn input(
    id: &str,
    initial: &str,
    hint: &str,
    secret: bool,
    cx: &mut Context<Settings>,
) -> Entity<TextInput> {
    let input = cx.new(|cx| {
        let mut i = TextInput::new(id.to_owned(), cx);
        if secret {
            i = i.masked();
        }
        i.reset(initial, hint, cx);
        i
    });
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
    input
}
impl Routing {
    pub(super) fn new(cx: &mut Context<Settings>) -> Self {
        Self {
            levels: Vec::new(),
            model: input(
                "routing-model",
                "",
                "Model (blank uses provider default)",
                false,
                cx,
            ),
            account: input("routing-cloudflare", "", "Cloudflare account ID", false, cx),
            key: input("routing-key", "", "API key", true, cx),
            saved: String::new(),
        }
    }
    pub(super) fn load(&mut self, values: &Value, cx: &mut Context<Settings>) {
        self.levels = values
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(idx, v)| {
                input(
                    &format!("routing-level-{idx}"),
                    &v.to_string(),
                    "Level JSON",
                    false,
                    cx,
                )
            })
            .collect();
    }
    pub(super) fn cleared(&mut self, cx: &mut Context<Settings>) {
        self.key.update(cx, |i, cx| i.set_text("", cx));
    }
    pub(super) fn saved(&mut self, v: &Value) {
        self.saved = format!(
            "Current provider   {}   {}   •   Key configured   {}",
            field(v, "provider"),
            field(v, "model"),
            field(v, "key_configured")
        );
    }
}

impl Settings {
    fn save_provider(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let r = &self.routing;
        let mut patch = json!({"provider":provider});
        let model = r.model.read(cx).text().trim();
        if !model.is_empty() {
            patch["model"] = json!(model);
        }
        if provider == "cloudflare" {
            patch["account_id"] = json!(r.account.read(cx).text().trim());
        }
        let key = r.key.read(cx).text().trim();
        if !key.is_empty() {
            patch["api_key"] = json!(key);
        }
        self.routing.cleared(cx);
        self.request("settings.providerSave", patch, cx);
    }
    pub(super) fn routing(&self, text: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.controls(
                "routing",
                vec![(
                    "Preview route",
                    "account.routePreview",
                    json!({"prompt":text}),
                )],
                p,
                cx,
            ))
            .child(format!("Machine selection   {}",self.strategy))
            .child("SO considers reachability, enabled state, freshness, priority and free capacity. Named accounts stay on their holder. Decider currently falls back to fill first.")
            .child(self.controls("strategy",strategy_actions(),p,cx))
            .child("Levels   •   Edit name, min, max and models in each JSON row");
        let mut levels = Vec::new();
        for editor in &self.routing.levels {
            d = d.child(editor.clone());
            if let Ok(v) = serde_json::from_str::<Value>(editor.read(cx).text())
                && v.is_object()
            {
                levels.push(v);
            }
        }
        if !levels.is_empty() && levels.len() == self.routing.levels.len() {
            d = d.child(self.controls(
                "levels",
                vec![(
                    "Save levels",
                    "settings.saveLevels",
                    json!({"levels":levels,"routing_instruction":self.data["routing_instruction"]}),
                )],
                p,
                cx,
            ));
        } else if !self.routing.levels.is_empty() {
            d = d.child("Enter a JSON object for each level to save.");
        }
        d = d
            .child(self.routing.saved.clone())
            .child(self.routing.model.clone())
            .child(self.routing.account.clone())
            .child(self.routing.key.clone());
        let mut actions = div().flex().flex_wrap().gap_2();
        for (id, label) in [
            ("openrouter", "Save OpenRouter Decisions"),
            ("cloudflare", "Save Cloudflare Clef / Clairic"),
            ("typesafe", "Save TypeSafe Jev"),
        ] {
            actions = actions.child(
                Button::render(id, label.to_owned(), ButtonStyle::Accent, p)
                    .on_click(cx.listener(move |s, _, _, cx| s.save_provider(id, cx))),
            );
        }
        d.child(actions)
    }
}

fn strategy_actions() -> Vec<super::Command<'static>> {
    [
        ("Save fill first", "fill_first"),
        ("Save round robin", "round_robin"),
        ("Save agent", "agent"),
        ("Save decider", "decider"),
    ]
    .into_iter()
    .map(|(label, value)| {
        (
            label,
            "settings.machineSet",
            json!({"field":"strategy","value":value}),
        )
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mesh_002_strategy_buttons_save_exact_so_values() {
        let actions = strategy_actions();
        let values: Vec<_> = actions
            .iter()
            .map(|(_, method, v)| {
                assert_eq!(*method, "settings.machineSet");
                assert_eq!(v["field"], "strategy");
                v["value"].as_str().unwrap()
            })
            .collect();
        assert_eq!(values, ["fill_first", "round_robin", "agent", "decider"]);
    }
}
