//! `zwp_text_input_v3`: el campo de texto en el que se está escribiendo, contado por la propia app.
//!
//! El compositor es aquí el método de entrada: con lo que hay delante del cursor hace las
//! sustituciones de texto y demás ayudas de Ajustes (`typing_aids`), e inserta los emojis.

use crate::state::MalusState;
use smithay::reexports::wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use smithay::reexports::wayland_server::backend::{ClientId, GlobalId};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

pub fn create_global(display: &DisplayHandle) -> GlobalId {
    display.create_global::<MalusState, ZwpTextInputManagerV3, _>(1, ())
}

/// Lo que se sabe del campo activo.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Texto alrededor del cursor. `None`: la app no lo cuenta, así que no se puede corregir.
    pub text: Option<String>,
    /// En bytes, como en el protocolo.
    pub cursor: usize,
    pub anchor: usize,
    pub hint: ContentHint,
    pub purpose: ContentPurpose,
    pub caret: Option<(i32, i32)>,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            text: None,
            cursor: 0,
            anchor: 0,
            hint: ContentHint::empty(),
            purpose: ContentPurpose::Normal,
            caret: None,
        }
    }
}

impl Field {
    /// Lo escrito antes del cursor, si no hay nada seleccionado.
    pub fn before_cursor(&self) -> Option<&str> {
        let text = self.text.as_deref()?;
        (self.cursor == self.anchor).then(|| text.get(..self.cursor)).flatten()
    }

    fn apply(&mut self, delete_before: usize, insert: &str) {
        let Some(text) = self.text.as_mut() else { return };
        let Some(start) = self.cursor.checked_sub(delete_before) else { return };
        if text.is_char_boundary(start) && text.is_char_boundary(self.cursor) {
            text.replace_range(start..self.cursor, insert);
            self.cursor = start + insert.len();
            self.anchor = self.cursor;
        }
    }
}

#[derive(Debug, Default)]
struct Pending {
    enabled: Option<bool>,
    surrounding: Option<(String, usize, usize)>,
    content: Option<(ContentHint, ContentPurpose)>,
    caret: Option<(i32, i32)>,
}

#[derive(Debug)]
struct Input {
    resource: ZwpTextInputV3,
    /// Cuántos `commit` ha mandado la app; `done` lo devuelve.
    serial: u32,
    pending: Pending,
    /// `Some` mientras tenga un campo activo.
    field: Option<Field>,
}

impl Input {
    fn commit(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        let pending = std::mem::take(&mut self.pending);
        match pending.enabled {
            // Empezar en un campo olvida lo del anterior.
            Some(true) => self.field = Some(Field::default()),
            Some(false) => self.field = None,
            None => {}
        }
        let Some(field) = self.field.as_mut() else { return };
        if let Some((text, cursor, anchor)) = pending.surrounding {
            let valid = cursor <= text.len() && anchor <= text.len();
            field.text = valid.then_some(text);
            field.cursor = cursor;
            field.anchor = anchor;
        }
        if let Some(caret) = pending.caret {
            field.caret = Some(caret);
        }
        if let Some((hint, purpose)) = pending.content {
            field.hint = hint;
            field.purpose = purpose;
        }
    }
}

#[derive(Debug, Default)]
pub struct TextInputs {
    inputs: Vec<Input>,
    focus: Option<WlSurface>,
}

impl TextInputs {
    /// El foco del teclado ha cambiado.
    pub fn set_focus(&mut self, focus: Option<&WlSurface>) {
        if self.focus.as_ref() == focus {
            return;
        }
        if let Some(old) = self.focus.take() {
            for input in self.inputs.iter_mut() {
                if same_client(&input.resource, &old) && old.is_alive() {
                    input.resource.leave(&old);
                }
                input.field = None;
                input.pending = Pending::default();
            }
        }
        self.focus = focus.cloned();
        if let Some(new) = &self.focus {
            for input in &self.inputs {
                if same_client(&input.resource, new) {
                    input.resource.enter(new);
                }
            }
        }
    }

    fn active(&mut self) -> Option<&mut Input> {
        let focus = self.focus.as_ref()?;
        self.inputs
            .iter_mut()
            .find(|input| input.field.is_some() && same_client(&input.resource, focus))
    }

    pub fn caret(&mut self) -> Option<(WlSurface, (i32, i32))> {
        Some((self.focus.clone()?, self.field()?.caret?))
    }

    pub fn field(&mut self) -> Option<&Field> {
        self.active().and_then(|input| input.field.as_ref())
    }

    /// Borra `delete_before` bytes antes del cursor y escribe `insert`. Devuelve si había dónde.
    pub fn edit(&mut self, delete_before: usize, insert: &str) -> bool {
        let Some(input) = self.active() else { return false };
        if delete_before > 0 {
            input.resource.delete_surrounding_text(delete_before as u32, 0);
        }
        input.resource.commit_string(Some(insert.to_string()));
        input.resource.done(input.serial);
        // La app lo contará enseguida; mientras, que otra tecla ya lo tenga en cuenta.
        if let Some(field) = input.field.as_mut() {
            field.apply(delete_before, insert);
        }
        true
    }

    fn input_mut(&mut self, resource: &ZwpTextInputV3) -> Option<&mut Input> {
        self.inputs.iter_mut().find(|input| input.resource == *resource)
    }
}

fn same_client(resource: &ZwpTextInputV3, surface: &WlSurface) -> bool {
    resource.id().same_client_as(&surface.id())
}

impl GlobalDispatch<ZwpTextInputManagerV3, ()> for MalusState {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpTextInputManagerV3>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for MalusState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
            let resource = data_init.init(id, ());
            if let Some(focus) = state.text_inputs.focus.as_ref().filter(|f| same_client(&resource, f)) {
                resource.enter(focus);
            }
            state.text_inputs.inputs.push(Input {
                resource,
                serial: 0,
                pending: Pending::default(),
                field: None,
            });
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for MalusState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let Some(input) = state.text_inputs.input_mut(resource) else { return };
        match request {
            zwp_text_input_v3::Request::Enable => {
                input.pending = Pending { enabled: Some(true), ..Pending::default() };
            }
            zwp_text_input_v3::Request::Disable => input.pending.enabled = Some(false),
            zwp_text_input_v3::Request::SetSurroundingText { text, cursor, anchor } => {
                input.pending.surrounding = Some((text, cursor.max(0) as usize, anchor.max(0) as usize));
            }
            zwp_text_input_v3::Request::SetCursorRectangle { x, y, .. } => {
                input.pending.caret = Some((x, y));
            }
            zwp_text_input_v3::Request::SetContentType { hint, purpose } => {
                let hint = match hint {
                    WEnum::Value(hint) => hint,
                    WEnum::Unknown(bits) => ContentHint::from_bits_truncate(bits),
                };
                let purpose = purpose.into_result().unwrap_or(ContentPurpose::Normal);
                input.pending.content = Some((hint, purpose));
            }
            zwp_text_input_v3::Request::Commit => input.commit(),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &ZwpTextInputV3, _data: &()) {
        state.text_inputs.inputs.retain(|input| input.resource != *resource);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_hides_what_is_before_the_cursor() {
        let mut field = Field { text: Some("hola".into()), cursor: 4, anchor: 4, ..Field::default() };
        assert_eq!(field.before_cursor(), Some("hola"));
        field.anchor = 0;
        assert_eq!(field.before_cursor(), None);
        field = Field { text: Some("ñu".into()), cursor: 1, anchor: 1, ..Field::default() };
        assert_eq!(field.before_cursor(), None, "a media letra");
    }

    #[test]
    fn the_local_copy_follows_the_edits() {
        let mut field = Field { text: Some("voy omw ya".into()), cursor: 7, anchor: 7, ..Field::default() };
        field.apply(3, "¡en camino!");
        assert_eq!(field.text.as_deref(), Some("voy ¡en camino! ya"));
        assert_eq!(field.before_cursor(), Some("voy ¡en camino!"));
        field.apply(99, "x");
        assert_eq!(field.text.as_deref(), Some("voy ¡en camino! ya"));
    }
}
