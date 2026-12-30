//! Herramientas de escritura (Fase 5, ADR 0029), diseño de macOS 26 Tahoe (`notas.mov` 06:22–06:27):
//! Campo rosado «Describe el cambio», dos tarjetas grandes (Revisar / Reescribir) y filas agrupadas.
//! Usa `malus-de-assistant` con el servicio elegido en Ajustes > Canopy; nunca envía notas bloqueadas.

use super::{widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, Label, Orientation, ScrolledWindow, TextView};
use malus_de_common::assistant::{self, Ask, Reply};
use malus_de_common::config::CanopyConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::rc::Rc;

const TONES: [(&str, &str, &str); 3] = [
    ("notes.write_friendly", "write", "Rewrite in a warm, friendly tone."),
    ("notes.write_professional", "folder", "Rewrite in a clear, professional tone."),
    ("notes.write_concise", "list", "Make this concise without losing the key points."),
];

const TRANSFORMS: [(&str, &str, &str); 4] = [
    ("notes.write_summary", "format", "Write a short, clear summary."),
    ("notes.write_keypoints", "checklist", "Extract the key points as short bullet lines starting with '- '."),
    ("notes.write_list", "list", "Turn this into a clean bulleted list starting with '- '."),
    ("notes.write_table", "table", "Organize the information into a clean Markdown table."),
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

fn tile(icon: &str, label: &str) -> Button {
    let inner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    inner.append(&widgets::image(icon, 16));
    inner.append(&Label::builder().label(label).css_classes(["nt-write-tile-label"]).build());
    Button::builder()
        .child(&inner)
        .has_frame(false)
        .hexpand(true)
        .css_classes(["nt-write-tile"])
        .build()
}

fn menu_row(icon: &str, label: &str) -> Button {
    let inner = GtkBox::builder().spacing(9).valign(Align::Center).build();
    inner.append(&widgets::image(icon, 14));
    let l = Label::builder().label(label).xalign(0.0).hexpand(true).build();
    inner.append(&l);
    let b = Button::builder().child(&inner).has_frame(false).build();
    malus_de_ui::button::style_menu_row(&b, 8, 5);
    b
}

pub fn show(ui: &Rc<Ui>, anchor: &Button) {
    if ui.is_private() {
        ui.shell.toast.show(t("notes.write_locked"));
        return;
    }
    let cfg = CanopyConfig::load();
    let ui = ui.clone();
    widgets::open_bubble(anchor, false, move |pop, body| {
    if !cfg.ask_assistant {
        // Tarjeta compacta de configuración, igual que macOS `06:27`.
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .width_request(260)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(12)
            .build();
        let msg = widgets::para(t("notes.write_no_provider"), "nt-dialog-text", 30);
        msg.set_justify(gtk4::Justification::Center);
        msg.set_halign(Align::Center);
        root.append(&msg);
        let (pill, btn) = malus_de_ui::button::pill(t("notes.write_open_settings"), Pill::Accent);
        pill.set_halign(Align::Center);
        let p = pop.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            let _ = Command::new("malus-de-settings").args(["--panel", "canopy"]).spawn();
        });
        root.append(&pill);
        body.append(&root);
        return;
    }

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .width_request(272)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();

    // Campo superior «Describe el cambio» con fondo rosado-lila suave (`06:22`).
    let prompt_box = GtkBox::builder().spacing(6).valign(Align::Center).css_classes(["nt-write-prompt"]).build();
    let spark = widgets::image("write", 15);
    spark.add_css_class("nt-write-spark");
    let prompt = Entry::builder()
        .placeholder_text(t("notes.write_prompt"))
        .hexpand(true)
        .css_classes(["nt-entry"])
        .build();
    prompt_box.append(&spark);
    prompt_box.append(&prompt);
    root.append(&prompt_box);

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

    let buttons_box = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();

    let run_instruction = {
        let (ui_w, preview_box, buttons_box, status, preview, cfg) = (
            Rc::downgrade(&ui),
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
                question: question.chars().take(assistant::MAX_WRITING).collect(),
                system: Some(writing_system_prompt()),
            };
            let (tx, rx) = async_channel::unbounded::<Result<String, String>>();
            std::thread::spawn(move || {
                run_assistant(ask, tx);
            });

            let (st, pv) = (status.downgrade(), preview.downgrade());
            gtk4::glib::spawn_future_local(async move {
                let mut acc = String::new();
                while let Ok(msg) = rx.recv().await {
                    let (Some(st), Some(pv)) = (st.upgrade(), pv.upgrade()) else { break };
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
                if let Some(st) = st.upgrade() {
                    st.set_label("");
                }
            });
        })
    };

    // Dos tarjetas grandes: Revisar y Reescribir (`06:22`).
    let tiles = GtkBox::builder().spacing(8).homogeneous(true).build();
    let proof_btn = tile("search", t("notes.write_proofread"));
    let rewrite_btn = tile("write", t("notes.write_rewrite"));
    {
        let r = run_instruction.clone();
        proof_btn.connect_clicked(move |_| {
            r("Proofread and fix grammar, spelling and punctuation while preserving meaning and tone.".into(), false);
        });
    }
    {
        let r = run_instruction.clone();
        rewrite_btn.connect_clicked(move |_| {
            r("Rewrite cleanly for clarity and flow while preserving the original meaning.".into(), false);
        });
    }
    tiles.append(&proof_btn);
    tiles.append(&rewrite_btn);
    buttons_box.append(&tiles);

    buttons_box.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(2).margin_bottom(2).build());

    // Tonos: Amistoso, Profesional, Conciso.
    for (key, icon, instr) in TONES {
        let b = menu_row(icon, t(key));
        let r = run_instruction.clone();
        b.connect_clicked(move |_| r(instr.to_string(), false));
        buttons_box.append(&b);
    }

    buttons_box.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(2).margin_bottom(2).build());

    // Transformaciones: Resumen, Puntos clave, Lista, Tabla.
    for (key, icon, instr) in TRANSFORMS {
        let b = menu_row(icon, t(key));
        let r = run_instruction.clone();
        b.connect_clicked(move |_| r(instr.to_string(), false));
        buttons_box.append(&b);
    }

    buttons_box.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(2).margin_bottom(2).build());

    // Redactar…
    let compose_btn = menu_row("new", t("notes.write_compose"));
    let (r_comp, pr_comp) = (run_instruction.clone(), prompt.clone());
    compose_btn.connect_clicked(move |_| {
        let text = pr_comp.text().trim().to_string();
        if text.is_empty() {
            pr_comp.grab_focus();
        } else {
            r_comp(text, true);
        }
    });
    buttons_box.append(&compose_btn);

    let r_enter = run_instruction.clone();
    prompt.connect_activate(move |e| {
        let text = e.text().trim().to_string();
        if !text.is_empty() {
            r_enter(text, false);
        }
    });

    // Acciones del resultado
    let (u, pv, p) = (Rc::downgrade(&ui), preview.clone(), pop.clone());
    rep_btn.connect_clicked(move |_| {
        let text = buffer_text(&pv);
        if !text.is_empty() {
            if let Some(ui) = u.upgrade() {
                apply_result(&ui, &text, true);
            }
        }
        p.popdown();
    });
    let (u, pv, p) = (Rc::downgrade(&ui), preview.clone(), pop.clone());
    ins_btn.connect_clicked(move |_| {
        let text = buffer_text(&pv);
        if !text.is_empty() {
            if let Some(ui) = u.upgrade() {
                apply_result(&ui, &text, false);
            }
        }
        p.popdown();
    });
    let p = pop.clone();
    disc_btn.connect_clicked(move |_| p.popdown());

    root.append(&buttons_box);
    root.append(&preview_box);
    body.append(&root);
    });
}

fn buffer_text(tv: &TextView) -> String {
    let b = tv.buffer();
    b.text(&b.start_iter(), &b.end_iter(), false).trim().to_string()
}

fn apply_result(ui: &Ui, text: &str, replace: bool) {
    let view = ui.active_view();
    let buf = view.note();
    view.checkpoint();
    if replace {
        if let Some((mut a, mut b)) = buf.selection_bounds() {
            buf.delete(&mut a, &mut b);
            buf.insert(&mut a, text);
        } else {
            let (mut s, mut e) = (buf.start_iter(), buf.end_iter());
            buf.delete(&mut s, &mut e);
            buf.insert(&mut s, text);
        }
    } else {
        let mut at = buf.selection_bounds().map(|(_, b)| b).unwrap_or_else(|| buf.end_iter());
        buf.insert(&mut at, "\n");
        buf.insert(&mut at, text);
    }
    view.changed();
}

fn run_assistant(ask: Ask, tx: async_channel::Sender<Result<String, String>>) {
    let service = ask.service;
    let bin = std::env::var("MALUS_DE_BIN_DIR")
        .map(|d| std::path::PathBuf::from(d).join(assistant::BINARY))
        .ok()
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(assistant::BINARY));
    let mut child = match Command::new(bin)
        .arg("ask")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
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
