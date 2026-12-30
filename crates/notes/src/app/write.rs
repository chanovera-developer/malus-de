//! Herramientas de escritura (Fase 5, ADR 0029):
//! Usa `malus-de-assistant` con el servicio elegido en Ajustes > Canopy.
//! Nunca envía una nota bloqueada y siempre enseña el resultado antes de aplicarlo.

use super::{widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, Orientation, Popover, ScrolledWindow, TextView};
use malus_de_common::assistant::{self, Ask, Reply};
use malus_de_common::config::CanopyConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::rc::Rc;

const PRESETS: [(&str, &str); 9] = [
    ("notes.write_proofread", "Proofread and fix grammar, spelling and punctuation while preserving meaning and tone."),
    ("notes.write_rewrite", "Rewrite cleanly for clarity and flow while preserving the original meaning."),
    ("notes.write_friendly", "Rewrite in a warm, friendly tone."),
    ("notes.write_professional", "Rewrite in a clear, professional tone."),
    ("notes.write_concise", "Make this concise without losing the key points."),
    ("notes.write_summary", "Write a short, clear summary."),
    ("notes.write_keypoints", "Extract the key points as short bullet lines starting with '- '."),
    ("notes.write_list", "Turn this into a clean bulleted list starting with '- '."),
    ("notes.write_table", "Organize the information into a clean Markdown table."),
];

fn writing_system_prompt() -> String {
    let lang = match malus_de_common::i18n::current_language() {
        malus_de_common::i18n::Language::Es => "Spanish",
        malus_de_common::i18n::Language::En => "English",
    };
    format!(
        "You are a writing assistant inside the Notes app of Malus DE. Reply in the same language as the user's text \
         (default {lang}). Output ONLY the transformed or composed text with no preamble, no quotes around it, and no \
         explanations."
    )
}

pub fn show(ui: &Rc<Ui>, anchor: &Button) {
    if ui.is_private() {
        ui.shell.toast.show(t("notes.write_locked"));
        return;
    }
    let pop = Popover::builder().has_arrow(false).css_classes(["mui-menu"]).build();
    pop.set_parent(anchor);

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .width_request(320)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(10)
        .margin_end(10)
        .build();
    root.append(&widgets::label(t("notes.write_title"), "nt-dialog-title"));

    let cfg = CanopyConfig::load();
    if !cfg.ask_assistant {
        root.append(&widgets::para(t("notes.write_no_provider"), "nt-dim", 36));
        let (pill, btn) = malus_de_ui::button::pill(t("notes.write_open_settings"), Pill::Accent);
        let p = pop.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            let _ = Command::new("malus-de-settings").args(["--panel", "canopy"]).spawn();
        });
        root.append(&pill);
        pop.set_child(Some(&root));
        pop.connect_closed(|p| p.unparent());
        pop.popup();
        return;
    }

    let prompt = Entry::builder().placeholder_text(t("notes.write_prompt")).css_classes(["nt-entry"]).build();
    root.append(&malus_de_ui::glass::input_shell(&prompt, 32, None));

    let preview_box = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).visible(false).build();
    let status = widgets::label("", "nt-dim");
    let preview = TextView::builder().editable(false).wrap_mode(gtk4::WrapMode::WordChar).build();
    let scroll = ScrolledWindow::builder().min_content_height(110).max_content_height(220).child(&preview).build();
    let (rep_pill, rep_btn) = malus_de_ui::button::pill(t("notes.write_replace"), Pill::Accent);
    let (ins_pill, ins_btn) = malus_de_ui::button::pill(t("notes.write_insert"), Pill::Soft);
    let (disc_pill, disc_btn) = malus_de_ui::button::pill(t("notes.write_discard"), Pill::Soft);
    let act_row = GtkBox::builder().spacing(6).halign(Align::End).build();
    act_row.append(&disc_pill);
    act_row.append(&ins_pill);
    act_row.append(&rep_pill);
    preview_box.append(&status);
    preview_box.append(&scroll);
    preview_box.append(&act_row);

    let buttons_box = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).build();

    let run_instruction = {
        let (ui_w, preview_box, buttons_box, status, preview, cfg) = (
            Rc::downgrade(ui),
            preview_box.clone(),
            buttons_box.clone(),
            status.clone(),
            preview.clone(),
            cfg.clone(),
        );
        Rc::new(move |instruction: String, compose: bool| {
            let Some(ui) = ui_w.upgrade() else { return };
            let view = ui.active_view();
            let buf = view.note();
            let source = if let Some((a, b)) = buf.selection_bounds() {
                buf.text(&a, &b, false).to_string()
            } else {
                notes_core::doc::plain_text(&view.blocks())
            };
            let question = if compose {
                instruction
            } else {
                format!("{instruction}\n\n---\n{source}")
            };
            buttons_box.set_visible(false);
            preview_box.set_visible(true);
            status.set_label(t("notes.write_working"));
            preview.buffer().set_text("");

            let ask = Ask {
                service: cfg.assistant,
                model: cfg.model_for(cfg.assistant).to_string(),
                before: Vec::new(),
                question,
                system: Some(writing_system_prompt()),
            };
            let (tx, rx) = async_channel::unbounded::<Result<String, String>>();
            std::thread::spawn(move || {
                run_assistant(ask, tx);
            });
            let (st, pv) = (status.clone(), preview.clone());
            gtk4::glib::spawn_future_local(async move {
                let mut acc = String::new();
                while let Ok(msg) = rx.recv().await {
                    match msg {
                        Ok(chunk) => {
                            acc.push_str(&chunk);
                            pv.buffer().set_text(&acc);
                        }
                        Err(e) => {
                            st.set_label(&tf("notes.write_failed", &[("error", &e)]));
                            return;
                        }
                    }
                }
                st.set_label("");
            });
        })
    };

    for (key, instr) in PRESETS {
        let b = Button::builder().label(t(key)).has_frame(false).css_classes(["mui-menu-row"]).build();
        let run = run_instruction.clone();
        b.connect_clicked(move |_| run(instr.to_string(), false));
        buttons_box.append(&b);
    }

    let run = run_instruction.clone();
    prompt.connect_activate(move |e| {
        let txt = e.text().trim().to_string();
        if !txt.is_empty() {
            run(txt, false);
        }
    });

    let (ui_w, pv, pop_c) = (Rc::downgrade(ui), preview.clone(), pop.clone());
    rep_btn.connect_clicked(move |_| {
        let b = pv.buffer();
        let out = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
        if let Some(ui) = ui_w.upgrade().filter(|_| !out.trim().is_empty()) {
            let view = ui.active_view();
            view.checkpoint();
            let buf = view.note();
            if let Some((mut a, mut b)) = buf.selection_bounds() {
                buf.delete(&mut a, &mut b);
                buf.insert(&mut a, &out);
            } else {
                view.insert_blocks(notes_core::markdown::read(&out));
            }
        }
        pop_c.popdown();
    });

    let (ui_w, pv, pop_c) = (Rc::downgrade(ui), preview.clone(), pop.clone());
    ins_btn.connect_clicked(move |_| {
        let b = pv.buffer();
        let out = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
        if let Some(ui) = ui_w.upgrade().filter(|_| !out.trim().is_empty()) {
            let view = ui.active_view();
            view.checkpoint();
            let buf = view.note();
            let mut it = buf.selection_bounds().map_or_else(|| buf.end_iter(), |(_, e)| e);
            buf.insert(&mut it, &format!("\n\n{out}"));
        }
        pop_c.popdown();
    });

    let (pb, bb) = (preview_box.clone(), buttons_box.clone());
    disc_btn.connect_clicked(move |_| {
        pb.set_visible(false);
        bb.set_visible(true);
    });

    root.append(&buttons_box);
    root.append(&preview_box);
    pop.set_child(Some(&root));
    pop.connect_closed(|p| p.unparent());
    pop.popup();
}

fn run_assistant(ask: Ask, tx: async_channel::Sender<Result<String, String>>) {
    let service = ask.service;
    let bin = std::env::var("MALUS_DE_BIN_DIR")
        .map(|d| std::path::PathBuf::from(d).join(assistant::BINARY))
        .ok()
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(assistant::BINARY));
    let mut child = match Command::new(bin).arg("ask").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send_blocking(Err(e.to_string()));
            return;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = serde_json::to_writer(&mut stdin, &ask);
        let _ = stdin.flush();
    }
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            match serde_json::from_str::<Reply>(&line) {
                Ok(Reply::Text(t)) => {
                    let _ = tx.send_blocking(Ok(t));
                }
                Ok(Reply::Done { .. }) => break,
                Ok(Reply::Failed(f)) => {
                    let _ = tx.send_blocking(Err(f.message(service)));
                    break;
                }
                Err(_) => {}
            }
        }
    }
    let _ = child.wait();
}
