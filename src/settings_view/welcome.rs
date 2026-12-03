//! A first label, from the default printer through a roll to the template gallery.
use super::*;
use crate::ui::Action;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Printer,
    Roll,
    Connection,
}

pub(crate) fn welcome(s: &Studio, p: Pal, step: Step) -> (String, Vec<El>, Vec<El>) {
    let model = default_model(s);
    let mut list = col().key("setup-options").w_full().gap(8.);
    let mut matches = 0;
    let query = s.f.model_query.text.trim().to_lowercase();
    let title = match step {
        Step::Printer => {
            let mut models = printers::printable(s.experimental());
            models.sort_by_key(|m| (m.name != model.name, m.name));
            for m in models.iter().filter(|m| {
                printers::display_name(m.name)
                    .to_lowercase()
                    .contains(&query)
            }) {
                matches += 1;
                let selected = *m;
                let name = m.name;
                list = list.child(
                    button(
                        p,
                        &format!("setup-printer-{name}"),
                        &printers::display_name(name),
                        if name == model.name {
                            Kind::Primary
                        } else {
                            Kind::Quiet
                        },
                        true,
                        move |s, _| {
                            s.change_settings(|st| st.choose_model(selected));
                            s.f.model_query = TextEdit::new("");
                            s.prompt = Some(Prompt::Welcome(Step::Roll));
                        },
                    )
                    .justify_start()
                    .w_full(),
                );
            }
            t!("setup.printer")
        }
        Step::Roll => {
            if let Some(inventory) = &s.stock_ui.inventory {
                let mut products: Vec<_> = inventory
                    .products
                    .iter()
                    .filter(|v| {
                        v.fits(&model)
                            && labels::fits(&model, v.across_mm)
                            && labels::feeds(&model, v.along_mm)
                            && format!("{} {}", v.name, fmt_size(v.across_mm, v.along_mm))
                                .to_lowercase()
                                .contains(&query)
                            && v.media.allowed(s.experimental())
                    })
                    .collect();
                products.sort_by_key(|v| (inventory.total(&v.id) == 0, &v.name));
                for product in products {
                    matches += 1;
                    let id = product.id.clone();
                    let (w, h) = labels::design_size(&model, product.across_mm, product.along_mm);
                    let label = format!("{} · {}", product.name, fmt_size(w, h));
                    list = list.child(
                        button(
                            p,
                            &format!("setup-product-{id}"),
                            &label,
                            Kind::Quiet,
                            true,
                            move |s, _| {
                                select_roll(s, w, h, Some(id.clone()));
                            },
                        )
                        .justify_start()
                        .w_full(),
                    );
                }
            } else if let Some(error) = &s.stock_ui.error {
                list = list.child(text(error.clone()).font(ty::BODY).color(p.warn).wrap());
            }
            for (i, size) in labels::presets(
                &model,
                model
                    .media()
                    .first()
                    .copied()
                    .unwrap_or(peelwell::Media::Gap),
            )
            .iter()
            .filter(|size| {
                labels::fits(&model, size.across_mm) && labels::feeds(&model, size.along_mm)
            })
            .enumerate()
            {
                let (w, h) = labels::design_size(&model, size.across_mm, size.along_mm);
                if !fmt_size(w, h).to_lowercase().contains(&query) {
                    continue;
                }
                matches += 1;
                list = list.child(
                    button(
                        p,
                        &format!("setup-size-{i}"),
                        &fmt_size(w, h),
                        Kind::Quiet,
                        true,
                        move |s, _| select_roll(s, w, h, None),
                    )
                    .justify_start()
                    .w_full(),
                );
            }
            t!("setup.roll")
        }
        Step::Connection => {
            list = list
                .child(crate::printer_view::status(s, p, "setup-printer-status"))
                .child(crate::printer_view::found(s, p));
            t!("setup.connection")
        }
    };
    if matches == 0 && step != Step::Connection {
        list = list.child(
            text(t!("assets.empty.no_match_title"))
                .key("no-matches")
                .font(ty::BODY)
                .color(p.ink2),
        );
    }
    let mut actions = vec![
        button(
            p,
            "setup-skip",
            t!("setup.skip"),
            Kind::Quiet,
            true,
            |s, _| {
                s.prompt = None;
            },
        ),
        spacer(),
    ];
    if step != Step::Printer {
        actions.push(button(
            p,
            "setup-back",
            t!("common.back"),
            Kind::Secondary,
            true,
            move |s, _| {
                s.prompt = Some(Prompt::Welcome(if step == Step::Roll {
                    Step::Printer
                } else {
                    Step::Roll
                }));
            },
        ));
    }
    if step == Step::Connection {
        actions.push(button(
            p,
            "setup-template",
            t!("setup.template"),
            Kind::Primary,
            true,
            |s, tx| {
                s.prompt = None;
                s.close_settings();
                s.request(Action::New, tx);
            },
        ));
    }
    let mut body = Vec::new();
    if step != Step::Connection {
        body.push(crate::ui_widgets::search_box(
            p,
            "setup-query",
            &s.f.model_query,
            t!("common.search"),
            t!("common.search"),
            |s| &mut s.f.model_query,
        ));
    }
    body.push(
        col()
            .key("setup-scroll")
            .h(if step == Step::Connection && s.printers.is_empty() {
                180.
            } else {
                300.
            })
            .w_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    (title.into(), body, actions)
}

fn select_roll(s: &mut Studio, w: f32, h: f32, product: Option<String>) {
    s.change_settings(|st| {
        st.label.width_mm = w;
        st.label.height_mm = h;
        st.usual_product = product;
    });
    s.f.model_query = TextEdit::new("");
    s.prompt = Some(Prompt::Welcome(Step::Connection));
}
