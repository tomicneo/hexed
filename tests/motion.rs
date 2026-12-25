//! "Reduce motion" is one switch for the whole process, so it has this file to itself.
use eframe::egui::{Context, Id, RawInput};
use hexed::ui::anim;
use std::time::Duration;

#[test]
fn without_motion_nothing_flashes_or_slides() {
    let frames = |reduced: bool| {
        anim::set_amount(if reduced { 0.0 } else { 1.0 });
        let ctx = Context::default();
        let mut on = false;
        let mut seen = vec![];
        for n in 0..8 {
            let mut at = 0.0;
            let input = RawInput { time: Some(n as f64 / 60.0), ..Default::default() };
            let out = ctx.run_ui(input, |ui| at = anim::decay(ui.ctx(), 0.0, 0.7) + anim::toggle(ui.ctx(), Id::unique("on"), on, 0.2));
            on = true;
            seen.push((at, out.viewport_output.values().map(|v| v.repaint_delay).min()));
            out.drop_without_applying_deltas();
        }
        seen
    };
    let last = |reduced| frames(reduced).pop().unwrap();
    let (at, wait) = last(false);
    assert!(at > 0.0 && at != 1.0 && wait == Some(Duration::ZERO), "{at} {wait:?}");
    assert_eq!(last(true), (1.0, Some(Duration::MAX)));
}
