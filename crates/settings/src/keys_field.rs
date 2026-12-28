//! Campo con una combinación de teclas. Con doble clic (o Intro) espera la siguiente que se pulse, que le
//! entrega el compositor: así puede ser una que ya haga otra cosa.

use crate::sharing_pane::in_background;
use gtk4::prelude::*;
use gtk4::{gdk, Align, EventControllerFocus, EventControllerKey, EventSequenceState, GestureClick, Label, Overlay};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::shortcuts::Combo;
use malus_de_ui::{paint, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

mod focus_box {
    use gtk4::subclass::prelude::*;

    /// Las cajas y las etiquetas de GTK no reciben el foco del tabulador aunque se pida; un widget sin
    /// más, sí.
    #[derive(Default)]
    pub struct FocusBox;

    #[glib::object_subclass]
    impl ObjectSubclass for FocusBox {
        const NAME: &'static str = "MalusFocusBox";
        type Type = super::FocusBox;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for FocusBox {
        fn dispose(&self) {
            while let Some(child) = gtk4::prelude::WidgetExt::first_child(&*self.obj()) {
                gtk4::prelude::WidgetExt::unparent(&child);
            }
        }
    }

    impl WidgetImpl for FocusBox {}
}

glib::wrapper! {
    pub struct FocusBox(ObjectSubclass<focus_box::FocusBox>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

pub(crate) struct KeysField {
    pub root: Overlay,
    holder: FocusBox,
    label: Label,
    /// Lo que se enseña cuando no se está grabando, y si es una combinación.
    shown: RefCell<(String, bool)>,
    recording: Rc<Cell<bool>>,
    /// Descarta la respuesta de una grabación ya cancelada.
    turn: Cell<u32>,
    on_combo: Box<dyn Fn(Combo)>,
}

impl KeysField {
    /// `boxed`: con fondo de campo aunque no se esté grabando, y basta un clic.
    pub fn new(boxed: bool, on_combo: impl Fn(Combo) + 'static) -> Rc<Self> {
        let label = Label::builder().xalign(1.0).build();
        let holder: FocusBox = glib::Object::builder().property("focusable", true).property("valign", Align::Center).build();
        holder.add_css_class("shortcut-keys");
        if boxed {
            // Se comporta como un campo de texto más.
            holder.add_css_class(malus_de_ui::TAB_STOP_CLASS);
        }
        label.set_parent(&holder);
        let recording = Rc::new(Cell::new(false));
        let on = recording.clone();
        let (root, _) = surface::backdrop(&holder, 7.0, move |area| {
            if on.get() {
                paint::theme_accent(area).with_alpha(0.22)
            } else {
                paint::foreground(area).with_alpha(if boxed { 0.07 } else { 0.0 })
            }
        });
        root.set_valign(Align::Center);
        let field = Rc::new(Self { root, holder, label, shown: RefCell::default(), recording, turn: Cell::new(0), on_combo: Box::new(on_combo) });

        let click = GestureClick::new();
        let weak = Rc::downgrade(&field);
        click.connect_pressed(move |click, presses, _, _| {
            // Si no, el doble clic sería el de la barra de título y cambiaría el tamaño de la ventana.
            click.set_state(EventSequenceState::Claimed);
            if let Some(field) = weak.upgrade().filter(|_| boxed || presses == 2) {
                field.record();
            }
        });
        field.holder.add_controller(click);
        let key = EventControllerKey::new();
        let weak = Rc::downgrade(&field);
        key.connect_key_pressed(move |_, key, _, _| {
            let Some(field) = weak.upgrade() else { return glib::Propagation::Proceed };
            if !matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space) || field.recording.get() {
                return glib::Propagation::Proceed;
            }
            field.record();
            glib::Propagation::Stop
        });
        field.holder.add_controller(key);
        let focus = EventControllerFocus::new();
        let weak = Rc::downgrade(&field);
        focus.connect_leave(move |_| {
            if let Some(field) = weak.upgrade() {
                field.cancel();
            }
        });
        field.holder.add_controller(focus);
        let weak = Rc::downgrade(&field);
        field.holder.connect_unmap(move |_| {
            if let Some(field) = weak.upgrade() {
                field.cancel();
            }
        });
        field
    }

    /// `text` es una combinación, o lo que se dice cuando no la hay.
    pub fn show(&self, text: &str, is_combo: bool, tooltip: Option<&str>) {
        self.shown.replace((text.to_string(), is_combo));
        self.holder.set_tooltip_text(tooltip);
        if !self.recording.get() {
            self.restore();
        }
    }

    fn restore(&self) {
        let (text, is_combo) = &*self.shown.borrow();
        self.say(text, !is_combo);
    }

    fn say(&self, text: &str, dim: bool) {
        self.label.set_label(text);
        self.label.set_css_classes(if dim { &["shortcut-none"] } else { &[] });
        self.root.queue_draw();
        if let Some(background) = self.root.child() {
            background.queue_draw();
        }
    }

    pub fn record(self: &Rc<Self>) {
        if self.recording.replace(true) {
            return;
        }
        self.holder.grab_focus();
        self.say(t("settings_keyboard.sc_type_it"), false);
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let weak = Rc::downgrade(self);
        in_background(
            || IpcClient::capture_shortcut().ok().flatten(),
            move |keys| {
                let Some(field) = weak.upgrade().filter(|f| f.recording.get() && f.turn.get() == turn) else { return };
                field.recording.set(false);
                match keys.and_then(|keys| keys.parse::<Combo>().ok()) {
                    Some(combo) if combo.is_usable() => {
                        field.restore();
                        (field.on_combo)(combo);
                    }
                    Some(_) => field.refuse(),
                    None => field.restore(),
                }
            },
        );
    }

    /// Explica un momento por qué no vale lo pulsado.
    fn refuse(self: &Rc<Self>) {
        self.say(t("settings_keyboard.sc_needs_modifier"), true);
        let (weak, turn) = (Rc::downgrade(self), self.turn.get());
        glib::timeout_add_local_once(Duration::from_millis(2200), move || {
            if let Some(field) = weak.upgrade().filter(|f| !f.recording.get() && f.turn.get() == turn) {
                field.restore();
            }
        });
    }

    fn cancel(&self) {
        if self.recording.replace(false) {
            self.restore();
            std::thread::spawn(|| {
                let _ = IpcClient::send_command(IpcMessage::CancelShortcutCapture);
            });
        }
    }
}
