use super::*;
use crate::usage::{Access, Message, Period, Report, Total};

fn count(n: u64) -> String {
    let raw = n.to_string();
    let mut text = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i).is_multiple_of(3) {
            text.push(if crate::i18n::language() == "fr" {
                ' '
            } else {
                ','
            });
        }
        text.push(c);
    }
    text
}

fn tokens(total: &Total, n: u64) -> String {
    if total.calls != 0 && total.reported == 0 && total.tokens() == 0 {
        "—".into()
    } else {
        count(n)
    }
}

fn amount(total: &Total) -> String {
    if total.priced == 0 {
        return "—".into();
    }
    let raw = match total.usd {
        v if v > 0. && v < 0.000001 => "< 0.000001".to_owned(),
        v if v > 0. && v < 0.01 => format!("{v:.6}"),
        v if v < 10. => format!("{v:.4}"),
        v => format!("{v:.2}"),
    };
    if crate::i18n::language() == "fr" {
        raw.replace('.', ",")
    } else {
        raw
    }
}

fn note(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout(text.to_owned(), body(12.5), color, ui.available_width());
    let r = block(ui, galley.size().y + 8.);
    ui.painter().galley(r.min + vec2(0., 4.), galley, color);
}

fn periods(ui: &mut Ui, period: &mut Period) {
    let strip = block(ui, 34.);
    card(ui, strip, 8, SOFT, BORDER);
    let w = (strip.width() - 6.) / 3.;
    for (i, (scope, name)) in [
        (Period::Launch, tr("Since launch")),
        (Period::Today, tr("Today")),
        (Period::Month, tr("Last 30 days")),
    ]
    .into_iter()
    .enumerate()
    {
        let r = rect(strip.left() + 3. + i as f32 * w, strip.top() + 3., w, 28.);
        let response = hit(ui, r, name, name);
        if response.clicked() {
            *period = scope;
        }
        let selected = *period == scope;
        if selected || response.hovered() {
            ui.painter()
                .rect_filled(r, 6, if selected { SELECTED } else { BORDER });
        }
        center(
            ui,
            r.center(),
            name,
            strong(12.5),
            if selected { ACCENT } else { TEXT },
        );
    }
    ui.add_space(13.);
}

fn summary(ui: &mut Ui, report: &Report) {
    let mut total = Total::default();
    let mut previews = Total::default();
    for model in &report.0 {
        total.add(&model.total);
        previews.add(&model.previews);
    }
    let has_plan = report.0.iter().any(|m| m.access == Access::ChatGpt);
    let r = block(ui, 156.);
    card(ui, r, 10, SOFT, BORDER);
    let inner = r.shrink(20.);
    let col = (inner.width() + 12.) / 3.;
    let cost = if has_plan {
        tr("API equivalent · USD")
    } else {
        tr("Estimated cost · USD")
    };
    for (i, (name, number)) in [
        (cost, amount(&total)),
        (tr("Tokens"), tokens(&total, total.tokens())),
        (tr("Model requests"), count(total.calls)),
    ]
    .into_iter()
    .enumerate()
    {
        let p = inner.min + vec2(col * i as f32, 4.);
        label(ui, p, name, body(12.5), SECONDARY);
        let font = if number.len() > 12 { 17. } else { 24. };
        label(
            ui,
            p + vec2(0., 27.),
            &number,
            strong(font),
            if i == 0 { ACCENT } else { TEXT },
        );
    }
    let y = r.top() + 81.;
    let mut x = inner.left();
    ui.painter()
        .rect_filled(rect(x, y, inner.width(), 6.), 3, BORDER);
    for (i, (name, n, color)) in [
        (tr("Uncached input"), total.input, ACCENT),
        (tr("Cached input"), total.cached, SUCCESS),
        (tr("Output"), total.output, WARNING),
    ]
    .into_iter()
    .enumerate()
    {
        let w = inner.width() * (n as f32 / total.tokens().max(1) as f32);
        if w > 0. {
            ui.painter().rect_filled(rect(x, y, w, 6.), 1, color);
            x += w;
        }
        let p = pos2(inner.left() + col * i as f32, y + 25.);
        ui.painter().circle_filled(p + vec2(4., 0.), 3.5, color);
        label(ui, p + vec2(15., 0.), name, body(12.5), SECONDARY);
        label(
            ui,
            p + vec2(15., 22.),
            &tokens(&total, n),
            strong(14.),
            TEXT,
        );
    }
    ui.add_space(8.);
    if total.calls == 0 {
        note(
            ui,
            tr("Usage appears after the first model request in this period."),
            SECONDARY,
        );
        return;
    }
    if total.priced < total.calls {
        let msg = format!(
            "{} {}/{}   ·   {} {}   ·   {} {}",
            tr("Priced"),
            total.priced,
            total.calls,
            tr("Missing usage"),
            total.calls.saturating_sub(total.reported),
            tr("Missing rate"),
            total.reported.saturating_sub(total.priced)
        );
        note(ui, &msg, WARNING);
        note(
            ui,
            tr("Amounts exclude unpriced requests. Interrupted calls may still be billed."),
            SECONDARY,
        );
    }
    if has_plan {
        note(
            ui,
            tr("ChatGPT usage is shown at API rates. Your plan is billed separately."),
            SECONDARY,
        );
    }
    if previews.calls > 0 {
        section(ui, tr("Voice previews"));
        let text = format!(
            "{} {}   ·   {} {}   ·   {} {}/{}",
            count(previews.calls),
            tr("requests"),
            tokens(&previews, previews.tokens()),
            tr("tokens"),
            tr("Priced"),
            previews.priced,
            previews.calls
        );
        let [r] = rows(ui, [(tr("Included in the total"), &text)]);
        value(ui, r, &amount(&previews), ACCENT);
    }

    section(ui, tr("By model and access"));
    for row in &report.0 {
        let access = match row.access {
            Access::Api => tr("API key"),
            Access::ChatGpt => "ChatGPT",
        };
        let text = format!(
            "{access}   ·   {} {}   ·   {} {}   ·   {} {}/{}",
            count(row.total.calls),
            tr("requests"),
            tokens(&row.total, row.total.tokens()),
            tr("tokens"),
            tr("Priced"),
            row.total.priced,
            row.total.calls
        );
        let model = if row.model.is_empty() {
            tr("Unknown model")
        } else {
            &row.model
        };
        let name = if model.len() > 48 {
            format!("{}…", model.chars().take(47).collect::<String>())
        } else {
            model.to_owned()
        };
        let [r] = rows(ui, [(&name, &text)]);
        value(ui, r, &amount(&row.total), TEXT);
        if model != name {
            ui.interact(r, ui.next_auto_id(), Sense::hover())
                .on_hover_text(model);
        }
    }
}

impl App {
    pub(super) fn usage_page(&mut self, ui: &mut Ui) {
        let (report, saving, error) = self
            .ledger
            .as_ref()
            .map(|l| l.snapshot(self.settings.period))
            .unwrap_or_default();
        heading(
            ui,
            tr("Usage and cost"),
            if saving {
                tr("Local totals by period, including voice previews.")
            } else {
                tr("Since launch. Totals stay in memory until you enable history.")
            },
        );
        if saving {
            let before = self.settings.period;
            periods(ui, &mut self.settings.period);
            if before != self.settings.period {
                ui.ctx().request_repaint();
            }
        }
        summary(ui, &report);
        let Some(ledger) = &self.ledger else {
            if !self.demo() {
                note(ui, tr("Usage tracking unavailable."), ERROR);
            }
            return;
        };
        section(ui, tr("Local history"));
        if error {
            note(
                ui,
                tr("Cannot read or save usage history. Session totals remain available."),
                ERROR,
            );
        }
        if self.settings.erase_history {
            let [r] = rows(
                ui,
                [(
                    tr("Turn off and erase history?"),
                    tr("Current session totals stay in memory."),
                )],
            );
            let p = r.right_center() - vec2(213., 17.);
            if button(ui, rect(p.x, p.y, 91., 34.), tr("Cancel"), Kind::Normal) {
                self.settings.erase_history = false;
            }
            if button(
                ui,
                rect(p.x + 99., p.y, 96., 34.),
                tr("Erase"),
                Kind::Danger,
            ) {
                let _ = ledger.sender.send(Message::Erase);
                self.settings.erase_history = false;
                self.settings.period = Period::Launch;
            }
        } else {
            let [r] = rows(
                ui,
                [(
                    tr("Keep daily totals for 30 days"),
                    tr("Only counts, models, access types and estimated costs are saved."),
                )],
            );
            let active = saving || error;
            let name = if active {
                tr("Turn off and erase")
            } else {
                tr("Enable history")
            };
            if button(
                ui,
                Rect::from_center_size(r.right_center() - vec2(104., 0.), vec2(174., 34.)),
                name,
                Kind::Normal,
            ) {
                if active {
                    self.settings.erase_history = true;
                } else {
                    let _ = ledger.sender.send(Message::Enable);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::Model;

    #[test]
    fn amounts_preserve_small_charges_and_unknown_prices() {
        let mut total = Total::default();
        assert_eq!(amount(&total), "—");
        total.priced = 1;
        total.usd = 0.0000294;
        assert_eq!(amount(&total).replace(',', "."), "0.000029");
        total.usd = 0.0000004;
        assert!(amount(&total).starts_with('<'));
    }

    #[test]
    fn usage_breakdown_fits_the_settings_column_in_both_languages() {
        let ctx = Context::default();
        setup(&ctx);
        let entry = Total {
            calls: 24,
            reported: 22,
            priced: 22,
            input: 41_375,
            cached: 20_480,
            output: 1_280,
            usd: 0.048799,
        };
        let report = Report(vec![Model {
            model: "gpt-6.1-terra".into(),
            access: Access::ChatGpt,
            total: entry,
            previews: Total {
                calls: 12,
                reported: 10,
                priced: 10,
                input: 14000,
                cached: 8000,
                output: 500,
                usd: 0.0169,
            },
        }]);
        let width = size(Page::Usage).x - 2. * PAD - RAIL_WIDTH - 2. * GUTTER - 14.;
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 850.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    let mut period = Period::Launch;
                    periods(ui, &mut period);
                    summary(ui, &report);
                });
            },
        );
        let mut labels = Vec::new();
        for s in output.shapes {
            if let Shape::Text(t) = s.shape {
                let rect = Rect::from_min_size(t.pos, t.galley.size());
                assert!(rect.right() <= width + 1., "{}", t.galley.text());
                let text = t.galley.text().to_owned();
                for (other, prev) in &labels {
                    assert!(
                        !rect.shrink(1.).intersects(*prev),
                        "{text} overlaps {other}"
                    );
                }
                labels.push((text, rect));
            }
        }
        for expected in [
            tr("API equivalent · USD"),
            tr("Voice previews"),
            "gpt-6.1-terra",
            &count(63135),
        ] {
            assert!(labels.iter().any(|(s, _)| s == expected), "{expected}");
        }
    }
}
