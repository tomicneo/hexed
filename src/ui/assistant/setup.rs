//! Who answers, and what the assistant may do. Everything here counts at once and is kept with the settings.
use super::{Config, bubble::sign, keep};
use crate::{
    ai::{
        self, Kind, Service, Stop, claude,
        permit::{Area, Preset, Rule, Rules},
        secret::Secret,
        tools,
    },
    core::jobs::{self, Job},
    ui::{
        anim,
        app::App,
        dialogs::{setting, stepper},
        doc::Doc,
        stage,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Align2, Color32, Context, Event, Frame, Id, Label, Modal, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::{collections::HashSet, path::PathBuf};

type Models = Result<Vec<String>, String>;

pub struct Setup {
    /// The rules, and not the services.
    pub rules: bool,
    fresh: bool,
    closing: bool,
    /// Typed and not sealed yet. Never shown.
    key: String,
    /// What is said about the key.
    trouble: &'static str,
    models: Option<Models>,
    asking: Option<(Stop, Job<Models>)>,
    /// Where Claude Code is, and for which path that was looked up.
    claude: Option<(String, Option<PathBuf>)>,
    open: HashSet<Area>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some((s, _)) = &self.asking {
            s.now();
        }
    }
}

impl Setup {
    pub fn new(_: &Config) -> Self {
        Self { rules: false, fresh: true, closing: false, key: String::new(), trouble: "", models: None, asking: None, claude: None, open: HashSet::new() }
    }
    /// What belongs to the service that was picked before.
    fn turn(&mut self) {
        if let Some((s, _)) = self.asking.take() {
            s.now();
        }
        (self.models, self.trouble) = (None, "");
        self.key.clear();
    }
    /// Seal the key that was typed.
    fn seal(&mut self, s: &mut Service) {
        if self.key.trim().is_empty() {
            return;
        }
        match Secret::new(&self.key) {
            Some(k) => (s.key, self.trouble) = (k, ""),
            None => self.trouble = "A key cannot be kept safely here. Put it into an environment variable and type $ and its name",
        }
        self.key.clear();
    }
}

fn id(name: &str) -> Id {
    Id::unique(("assistant-setup", name))
}

pub fn show(app: &mut App, ctx: &Context) {
    let modal = Id::unique("assistant-setup");
    let Some(mut s) = app.assistant.setup.take() else {
        anim::toggle(ctx, modal, false, 0.0);
        return;
    };
    if std::mem::take(&mut s.fresh) {
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. })));
        ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
    }
    let t = anim::open(ctx, modal, !s.closing, if s.closing { 0.09 } else { 0.13 });
    if s.closing && t <= 0.0 {
        return;
    }
    let area = Modal::default_area(modal).anchor(Align2::CENTER_CENTER, vec2(0.0, 8.0 * (1.0 - t))).fade_in(false).interactable(!s.closing);
    let frame = Frame::NONE.inner_margin(22.0).fill(fade(RAISED(), t)).stroke(Stroke::new(1.0, fade(LINE_STRONG(), t))).corner_radius(14.0).shadow(egui::Shadow {
        offset: [0, 14],
        blur: 44,
        spread: 0,
        color: fade(SHADOW(), t),
    });
    let screen = ctx.content_rect();
    let before = app.assistant.config.clone();
    stage::scrim(ctx, t);
    let r = Modal::new(modal).area(area).frame(frame).backdrop_color(Color32::TRANSPARENT).show(ctx, |ui| {
        ui.multiply_opacity(t);
        ui.set_width(580.0f32.min(screen.width() - 80.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.visuals_mut().panel_fill = RAISED();
        ui.label(RichText::new("Assistant").font(title(16.0)).color(TEXT()));
        ui.add_space(12.0);
        segmented(ui, "assistant-part", &[(false, "Who answers"), (true, "What it may do")], &mut s.rules);
        ui.add_space(12.0);
        let height = (screen.height() - 220.0).clamp(160.0, 520.0);
        ScrollArea::vertical().id_salt(("assistant-setup", s.rules)).max_height(height).min_scrolled_height(height).auto_shrink(false).show(ui, |ui| {
            // Room for the scroll bar and the focus outlines.
            ui.set_width(ui.available_width() - 12.0);
            if s.rules { rules(ui, &mut s, app) } else { services(ui, &mut s, &mut app.assistant.config) }
        });
    });
    sheet(ctx, &r, t);
    if r.should_close() && !s.closing {
        s.closing = true;
        let c = &mut app.assistant.config;
        if let Some(service) = c.services.get_mut(c.pick) {
            s.seal(service);
        }
        ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
        ctx.request_repaint();
    }
    if app.assistant.config != before {
        keep(app);
    }
    app.assistant.setup = Some(s);
}

fn said(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).font(theme::ui(12.0)).color(color)).wrap());
}

// ---------------------------------------------------------------- Services

fn services(ui: &mut Ui, s: &mut Setup, c: &mut Config) {
    let mut gone = None;
    for (i, one) in c.services.iter().enumerate() {
        let (r, resp) = row(ui, 34.0, i == c.pick);
        let sign = if one.kind == Kind::Claude { ph::TERMINAL_WINDOW } else { ph::CLOUD };
        ui.painter().text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, sign, icon(15.0), if i == c.pick { LINK() } else { FAINT() });
        let x = text_at(ui, r.left_center() + vec2(34.0, 0.0), if one.name.is_empty() { "No name" } else { &one.name }, medium(13.0), TEXT(), r.width() * 0.4);
        let state = one.lacks().unwrap_or(if one.model.is_empty() { "" } else { &one.model });
        text_at(ui, pos2(x + 12.0, r.center().y), state, theme::ui(12.0), if one.lacks().is_some() { WARN() } else { FAINT() }, r.right() - x - 60.0);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == c.pick, &one.name));
        let mut u = ui.new_child(UiBuilder::new().max_rect(egui::Rect::from_center_size(r.right_center() - vec2(19.0, 0.0), vec2(26.0, 26.0))));
        if icon_button(&mut u, ph::TRASH, &format!("Remove {}", one.name), 26.0).clicked() {
            gone = Some(i);
        } else if resp.clicked() && i != c.pick {
            s.turn();
            c.pick = i;
        }
    }
    if let Some(i) = gone {
        s.turn();
        c.services.remove(i);
        c.pick = if c.pick > i { c.pick - 1 } else { c.pick }.min(c.services.len().saturating_sub(1));
    }
    if c.services.is_empty() {
        said(ui, "Pick who answers. Your messages, and what the assistant reads from files and programs, go there and nowhere else.", DIM());
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.label(RichText::new("Add").font(theme::ui(12.0)).color(FAINT()));
        for p in Service::presets() {
            if chip(ui, &p.name, false, &p.url).clicked() {
                s.turn();
                c.services.push(p);
                c.pick = c.services.len() - 1;
            }
        }
    });
    let pick = c.pick;
    let Some(one) = c.services.get_mut(pick) else { return };
    ui.add_space(12.0);
    hline(ui);
    ui.add_space(8.0);
    line(ui, "Name", id("name"), &mut one.name, "", false);
    setting(ui, "Speaks", |ui| segmented(ui, "assistant-kind", &Kind::ALL.map(|k| (k, k.label())), &mut one.kind));
    if one.kind == Kind::Claude { claude_code(ui, s, one) } else { address(ui, s, one) }
    setting(ui, "Model", |ui| {
        let w = ui.available_width() - 92.0;
        ui.allocate_ui(vec2(w, 32.0), |ui| field(ui, id("model"), &mut one.model, if one.kind == Kind::Claude { "the one Claude Code uses" } else { "its name at the service" }, "", true, false));
        ui.add_enabled_ui(s.asking.is_none(), |ui| {
            if button(ui, "Look up", Tone::Quiet).on_hover_text("Ask the service which it has. This also shows whether address and key are right").clicked() {
                s.seal(one);
                let (stop, of) = (Stop::default(), one.clone());
                let halt = stop.clone();
                s.models = None;
                s.asking = Some((stop, Job::spawn(Doc::wake(ui.ctx()), move |_| ai::models(&of, &halt))));
            }
        });
    });
    if let Some((_, job)) = &s.asking {
        match job.poll() {
            jobs::Poll::Pending => said(ui, "Asking the service…", DIM()),
            jobs::Poll::Ready(m) => (s.models, s.asking) = (Some(m), None),
            jobs::Poll::Failed => (s.models, s.asking) = (Some(Err("This did not work".into())), None),
        }
    }
    let mut chosen = false;
    match &s.models {
        Some(Err(e)) => said(ui, e, ERROR()),
        Some(Ok(all)) => {
            let typed = one.model.to_lowercase();
            // What is typed picks from them, unless it is one already.
            let hits: Vec<&String> = all.iter().filter(|m| all.contains(&one.model) || m.to_lowercase().contains(&typed)).collect();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                for m in hits.iter().take(40) {
                    if chip(ui, m, one.model == **m, "").clicked() {
                        one.model = m.to_string();
                        chosen = true;
                    }
                }
            });
            match hits.len() {
                0 => said(ui, "None of its models has this in its name", DIM()),
                n if n > 40 => said(ui, &format!("and {} more. Type a part of the name", n - 40), FAINT()),
                _ => {}
            }
            ui.add_space(6.0);
        }
        None => {}
    }
    if chosen {
        s.models = None;
    }
    line(ui, "Effort", id("effort"), &mut one.effort, if one.kind == Kind::Claude { "low, medium, high, xhigh or max" } else { "low, medium or high, if it can think" }, true);
    if one.kind != Kind::Claude {
        setting(ui, "Room", |ui| {
            let mut v = one.room as f32;
            let by = if v >= 200.0 { 50.0 } else if v >= 32.0 { 8.0 } else { 4.0 };
            stepper(ui, &mut v, (4.0, 2000.0, by), ("Less room", "More room"), |v| format!("{v:.0}k"));
            one.room = v as u32;
            ui.label(RichText::new("tokens of a conversation. The oldest are left out").font(theme::ui(12.0)).color(FAINT()));
        });
        let bad = !one.extra.trim().is_empty() && !serde_json::from_str::<serde_json::Value>(&one.extra).is_ok_and(|v| v.is_object());
        setting(ui, "Added to requests", |ui| field(ui, id("extra"), &mut one.extra, "JSON, such as {\"temperature\": 0}", "", true, bad));
    }
}

fn line(ui: &mut Ui, label: &str, id: Id, text: &mut String, hint: &str, monospace: bool) {
    setting(ui, label, |ui| field(ui, id, text, hint, "", monospace, false));
}

fn address(ui: &mut Ui, s: &mut Setup, one: &mut Service) {
    let bad = !one.url.trim().is_empty() && one.address("models").is_err();
    setting(ui, "Address", |ui| field(ui, id("url"), &mut one.url, "https://…/v1", "", true, bad));
    if one.is_bare() {
        said(ui, "Without https, anyone on the way can read the key and the conversation", WARN());
        ui.add_space(4.0);
    }
    setting(ui, "Key", |ui| {
        let r = secret(ui, s, one);
        if r.lost_focus() {
            s.seal(one);
        }
    });
    let text = match one.key.variable() {
        _ if !s.trouble.is_empty() => s.trouble.into(),
        Some(v) => format!("Taken from the environment variable {v}"),
        None if one.key.is_empty() => "Kept so that only you on this computer can read it. $NAME takes it from an environment variable".into(),
        None => "A key is kept, sealed by Windows for your account".into(),
    };
    ui.horizontal(|ui| {
        ui.add_space(136.0);
        ui.add(Label::new(RichText::new(text).font(theme::ui(11.5)).color(if s.trouble.is_empty() { FAINT() } else { ERROR() })).wrap());
        if !one.key.is_empty() && chip(ui, "Forget it", false, "").clicked() {
            one.key = Secret::default();
        }
    });
    ui.add_space(4.0);
}

/// Like `field`, but nobody can read along. The name of a variable is no secret.
fn secret(ui: &mut Ui, s: &mut Setup, one: &Service) -> egui::Response {
    let id = id("key");
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let focus = anim::toggle(ui.ctx(), id.with("focus"), ui.memory(|m| m.has_focus(id)), 0.15);
    world().plate(ui.painter(), crate::ui::themes::Plate::Field { focus, error: !s.trouble.is_empty(), ground: ui.visuals().panel_fill }, rect, 0.0, false);
    let mut u = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let hint = if one.key.is_empty() { "none" } else { "type to replace it" };
    let hidden = !s.key.starts_with('$');
    let edit = TextEdit::singleline(&mut s.key).id(id).font(mono(12.5)).text_color(TEXT()).password(hidden).align(egui::Align2::LEFT_CENTER).frame(Frame::NONE).margin(egui::Margin::ZERO).desired_width(rect.width() - 20.0);
    u.add(edit.hint_text(RichText::new(hint).font(mono(12.5)).color(FAINT())))
}

fn claude_code(ui: &mut Ui, s: &mut Setup, one: &mut Service) {
    line(ui, "Program", id("url"), &mut one.url, "found by itself", true);
    if s.claude.as_ref().is_none_or(|c| c.0 != one.url) {
        s.claude = Some((one.url.clone(), claude::find(&one.url)));
    }
    let (text, color) = match s.claude.as_ref().and_then(|c| c.1.as_ref()) {
        Some(p) => (format!("Uses {}, with the account it is signed in to. hexed never sees that account, and Claude Code gets only the tools of hexed", p.display()), DIM()),
        None => ("Claude Code was not found. Install it and sign in there once, or type where it is".into(), WARN()),
    };
    said(ui, &text, color);
    ui.add_space(6.0);
}

// ---------------------------------------------------------------- Rules

fn rules(ui: &mut Ui, s: &mut Setup, app: &mut App) {
    let c = &mut app.assistant.config;
    let now = c.rules.preset();
    let mut pick = now;
    if segmented(ui, "assistant-preset", &Preset::ALL.map(|p| (Some(p), p.label())).into_iter().chain(now.is_none().then_some((None, "Own"))).collect::<Vec<_>>(), &mut pick)
        && let Some(p) = pick
    {
        c.rules = Rules::from(p);
    }
    ui.add_space(8.0);
    said(ui, c.rules.preset().map_or("Rules of your own", Preset::about), DIM());
    ui.add_space(10.0);
    for a in Area::ALL {
        let (r, resp) = row(ui, 42.0, false);
        let open = s.open.contains(&a);
        ui.painter().text(r.left_center() + vec2(14.0, 0.0), Align2::CENTER_CENTER, sign(a), icon(16.0), LINK());
        text_at(ui, r.left_center() + vec2(32.0, -8.0), a.label(), medium(13.0), TEXT(), 280.0);
        text_at(ui, r.left_center() + vec2(32.0, 9.0), a.about(), theme::ui(11.5), FAINT(), r.width() - 250.0);
        ui.painter().text(r.right_center() - vec2(12.0, 0.0), Align2::CENTER_CENTER, if open { ph::CARET_DOWN } else { ph::CARET_RIGHT }, icon(11.0), if resp.hovered() { TEXT() } else { FAINT() });
        let own = tools::ALL.iter().filter(|t| t.area == a && c.rules.own(t).is_some()).count();
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, a.label()));
        let mut rule = c.rules.area(a);
        if three(ui, r, ("area", a as usize), a.label(), &mut rule) {
            c.rules.set_area(a, rule);
        } else if resp.clicked() && !s.open.remove(&a) {
            s.open.insert(a);
        }
        if own > 0 && !open {
            text_right(ui, pos2(r.right() - 206.0, r.center().y), &format!("{own} differ"), theme::ui(11.0), WARN());
        }
        if open {
            for (i, t) in tools::ALL.iter().enumerate().filter(|t| t.1.area == a) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                let mut rule = c.rules.of(t);
                let color = if c.rules.own(t).is_some() { TEXT() } else { DIM() };
                text_at(ui, r.left_center() + vec2(32.0, 0.0), &super::upper(t.label), theme::ui(12.5), color, r.width() - 250.0);
                if three(ui, r, ("tool", i), t.label, &mut rule) {
                    c.rules.set(t, rule);
                }
            }
            ui.add_space(6.0);
        }
    }
    ui.add_space(8.0);
    hline(ui);
    ui.add_space(6.0);
    setting(ui, "Calls per message", |ui| {
        let mut v = c.limit as f32;
        let by = if v >= 100.0 { 50.0 } else { 5.0 };
        stepper(ui, &mut v, (5.0, 1000.0, by), ("Fewer calls", "More calls"), |v| format!("{v:.0}"));
        c.limit = v as u32;
        ui.label(RichText::new("Then it has to stop and tell you how far it got").font(theme::ui(12.0)).color(FAINT()));
    });
    if !app.assistant.grants.is_empty() {
        setting(ui, "This chat", |ui| {
            if button(ui, "Take back what was allowed", Tone::Quiet).clicked() {
                app.assistant.grants = Default::default();
            }
        });
    }
}

/// Allow, ask or never, at the right end of a row.
fn three(ui: &mut Ui, row: egui::Rect, id: (&str, usize), name: &str, rule: &mut Rule) -> bool {
    let r = egui::Rect::from_min_max(pos2(row.right() - 198.0, row.center().y - 12.0), pos2(row.right() - 26.0, row.center().y + 12.0));
    let w = r.width() / 3.0;
    let before = *rule;
    ui.painter().rect_stroke(r, 7.0, Stroke::new(1.0, LINE_STRONG()), egui::StrokeKind::Inside);
    for (i, x) in Rule::ALL.into_iter().enumerate() {
        let part = egui::Rect::from_min_size(r.min + vec2(w * i as f32, 0.0), vec2(w, r.height()));
        let resp = ui.interact(part, Id::unique(("assistant-rule", id, i)), Sense::click());
        let on = anim::toggle(ui.ctx(), resp.id.with("on"), before == x, 0.15);
        let color = [LINK(), HERE(), ERROR()][i];
        ui.painter().rect_filled(part.shrink(2.0), 5.0, fade(color, 0.2 * on + if resp.hovered() { 0.06 } else { 0.0 }));
        ui.painter().text(part.center(), Align2::CENTER_CENTER, x.label(), medium(11.0), mix(if resp.hovered() { DIM() } else { FAINT() }, TEXT(), on));
        focus_ring(ui, part.shrink(2.0), 5.0, &resp);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, before == x, format!("{}: {name}", x.label())));
        if resp.clicked() {
            *rule = x;
        }
    }
    *rule != before
}
