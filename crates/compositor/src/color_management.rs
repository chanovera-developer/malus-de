//! wp_color_manager_v1, versión 1. Solo se anuncian las dos codificaciones que
//! entiende la composición de ventanas: sRGB y BT.2020 con PQ.
use std::{collections::HashSet, sync::Mutex};
use smithay::{
    backend::renderer::element::Id,
    output::Output,
    wayland::compositor::{with_states, Cacheable},
};
use wayland_protocols::wp::color_management::v1::server::{
    wp_color_manager_v1::{self as manager, WpColorManagerV1 as Manager, Primaries, TransferFunction as Tf, RenderIntent},
    wp_color_management_output_v1::{self as output, WpColorManagementOutputV1 as Monitor},
    wp_color_management_surface_v1::{self as surface, WpColorManagementSurfaceV1 as Surface},
    wp_color_management_surface_feedback_v1::{self as feedback, WpColorManagementSurfaceFeedbackV1 as Feedback},
    wp_image_description_creator_params_v1::{self as params, WpImageDescriptionCreatorParamsV1 as Creator},
    wp_image_description_v1::{self as image, WpImageDescriptionV1 as Image},
    wp_image_description_info_v1::{self as info, WpImageDescriptionInfoV1 as Info},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum, Weak, protocol::wl_surface::WlSurface};
use crate::state::MalusState;

#[derive(Default)]
pub struct Colors {
    pub pq: HashSet<Id>,
    pub outputs: HashSet<Output>,
    registered: bool,
    pending_info_done: Vec<Info>,
    monitors: Vec<(Weak<Monitor>, Output)>,
    feedback: Vec<(Weak<Feedback>, Weak<WlSurface>, bool)>,
    surfaces: HashSet<Id>,
}

#[derive(Default, Clone, Copy)]
struct Encoding(bool);
impl Cacheable for Encoding {
    fn commit(&mut self, _: &DisplayHandle) -> Self { *self }
    fn merge_into(self, into: &mut Self, _: &DisplayHandle) { *into = self; }
}

impl Colors {
    /// El evento done de wp_image_description_info_v1 destruye el objeto.
    /// wayland-backend registra sus datos al volver de request, así que debe
    /// seguir vivo hasta que termine dispatch_clients.
    pub fn finish_descriptions(&mut self) {
        for info in self.pending_info_done.drain(..) {
            if info.is_alive() {
                info.done();
            }
        }
    }

    pub fn commit(&mut self, wl: &WlSurface) {
        if self.surfaces.is_empty() && self.pq.is_empty() { return; }
        let id = Id::from_wayland_resource(wl);
        if !self.surfaces.contains(&id) && !self.pq.contains(&id) { return; }
        if with_states(wl, |s| s.cached_state.get::<Encoding>().current().0) {
            self.pq.insert(id);
        } else {
            self.pq.remove(&id);
        }
    }

    pub fn remove(&mut self, wl: &WlSurface) {
        let id = Id::from_wayland_resource(wl);
        self.pq.remove(&id);
        self.surfaces.remove(&id);
    }
}

fn preferred(state: &MalusState, wl: &WlSurface) -> bool {
    if state.colors.outputs.is_empty() { return false; }
    state.window_for_surface(wl).and_then(|win| state.origin_output_for_window(&win))
        .or_else(|| state.primary_output())
        .is_some_and(|o| state.colors.outputs.contains(&o))
}

pub fn update(state: &mut MalusState, capable: bool, outputs: HashSet<Output>) {
    if !state.colors.registered {
        if !capable { return; }
        state.display_handle.create_global::<MalusState, Manager, _>(1, ());
        state.colors.registered = true;
    }
    let old = std::mem::replace(&mut state.colors.outputs, outputs);
    let colors = &mut state.colors;
    colors.monitors.retain(|(weak, output)| {
        let Ok(monitor) = weak.upgrade() else { return false };
        if old.contains(output) != colors.outputs.contains(output) {
            monitor.image_description_changed();
        }
        true
    });
    let mut feedback = std::mem::take(&mut colors.feedback);
    feedback.retain_mut(|(weak, surface, previous)| {
        let (Ok(resource), Ok(wl)) = (weak.upgrade(), surface.upgrade()) else { return false };
        let now = preferred(state, &wl);
        if *previous != now {
            resource.preferred_changed(identity(now));
            *previous = now;
        }
        true
    });
    state.colors.feedback = feedback;
}

fn identity(pq: bool) -> u32 { if pq { 2 } else { 1 } }

#[derive(Clone, Copy)]
struct Description {
    pq: Option<bool>,
    readable: bool,
}

fn describe(init: &mut DataInit<'_, MalusState>, id: New<Image>, pq: Option<bool>, readable: bool) {
    let obj = init.init(id, Description { pq, readable });
    if let Some(pq) = pq {
        obj.ready(identity(pq));
    } else {
        obj.failed(if readable { image::Cause::NoOutput } else { image::Cause::Unsupported },
            "No hay una descripción de color compatible".into());
    }
}

impl GlobalDispatch<Manager, ()> for MalusState {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, id: New<Manager>, _: &(), init: &mut DataInit<'_, Self>) {
        let m = init.init(id, ());
        m.supported_intent(RenderIntent::Perceptual);
        m.supported_feature(manager::Feature::Parametric);
        m.supported_tf_named(Tf::Srgb);
        m.supported_tf_named(Tf::St2084Pq);
        m.supported_primaries_named(Primaries::Srgb);
        m.supported_primaries_named(Primaries::Bt2020);
        m.done();
    }
}

impl Dispatch<Manager, ()> for MalusState {
    fn request(state: &mut Self, _: &Client, m: &Manager, request: manager::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        use manager::Request::*;
        match request {
            GetOutput { id, output } => {
                let out = Output::from_resource(&output);
                let monitor = init.init(id, out.clone());
                if let Some(out) = out {
                    state.colors.monitors.push((monitor.downgrade(), out));
                }
            }
            GetSurface { id, surface } => {
                if !state.colors.surfaces.insert(Id::from_wayland_resource(&surface)) {
                    m.post_error(manager::Error::SurfaceExists, "La superficie ya gestiona el color");
                    return;
                }
                init.init(id, surface.downgrade());
            }
            GetSurfaceFeedback { id, surface } => {
                let wl = surface.downgrade();
                let object = init.init(id, wl.clone());
                let pq = preferred(state, &surface);
                state.colors.feedback.push((object.downgrade(), wl, pq));
            }
            CreateParametricCreator { obj } => { init.init(obj, Mutex::new(Params::default())); }
            Destroy => {}
            _ => m.post_error(manager::Error::UnsupportedFeature, "Solo se admiten descripciones paramétricas"),
        }
    }
}

impl Dispatch<Monitor, Option<Output>> for MalusState {
    fn request(state: &mut Self, _: &Client, _: &Monitor, request: output::Request, out: &Option<Output>, _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        if let output::Request::GetImageDescription { image_description } = request {
            let pq = out.as_ref().filter(|o| state.space.outputs().any(|out| out == *o))
                .map(|o| state.colors.outputs.contains(o));
            describe(init, image_description, pq, true);
        }
    }
}

impl Dispatch<Feedback, Weak<WlSurface>> for MalusState {
    fn request(state: &mut Self, _: &Client, obj: &Feedback, request: feedback::Request, data: &Weak<WlSurface>, _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        match request {
            feedback::Request::GetPreferred { image_description } |
            feedback::Request::GetPreferredParametric { image_description } => {
                let Ok(wl) = data.upgrade() else {
                    return obj.post_error(feedback::Error::Inert, "Superficie eliminada");
                };
                describe(init, image_description, Some(preferred(state, &wl)), true);
            }
            _ => {}
        }
    }
}

impl Dispatch<Surface, Weak<WlSurface>> for MalusState {
    fn request(state: &mut Self, _: &Client, obj: &Surface, request: surface::Request, data: &Weak<WlSurface>, _: &DisplayHandle, _: &mut DataInit<'_, Self>) {
        let Ok(wl) = data.upgrade() else {
            if !matches!(request, surface::Request::Destroy) {
                obj.post_error(surface::Error::Inert, "Superficie eliminada");
            }
            return;
        };
        let pq = match request {
            surface::Request::Destroy => {
                state.colors.surfaces.remove(&Id::from_wayland_resource(&wl));
                false
            }
            surface::Request::UnsetImageDescription => false,
            surface::Request::SetImageDescription { image_description, render_intent } => {
                if render_intent != WEnum::Value(RenderIntent::Perceptual) {
                    return obj.post_error(surface::Error::RenderIntent, "Intención no admitida");
                }
                let Some(pq) = image_description.data::<Description>().and_then(|d| d.pq) else {
                    return obj.post_error(surface::Error::ImageDescription, "Descripción no disponible");
                };
                pq
            }
            _ => return,
        };
        with_states(&wl, |s| s.cached_state.get::<Encoding>().pending().0 = pq);
    }
}

#[derive(Default)]
struct Params {
    tf: Option<Tf>,
    primaries: Option<Primaries>,
    cll: Option<u32>,
    fall: Option<u32>,
}

impl Dispatch<Creator, Mutex<Params>> for MalusState {
    fn request(_: &mut Self, _: &Client, obj: &Creator, request: params::Request, data: &Mutex<Params>, _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        use params::{Request::*, Error};
        let mut p = data.lock().unwrap();
        let duplicate = match request {
            SetTfNamed { tf: WEnum::Value(tf @ (Tf::Srgb | Tf::St2084Pq)) } => p.tf.replace(tf).is_some(),
            SetPrimariesNamed { primaries: WEnum::Value(v @ (Primaries::Srgb | Primaries::Bt2020)) } => p.primaries.replace(v).is_some(),
            SetTfNamed { .. } => return obj.post_error(Error::InvalidTf, "Curva no admitida"),
            SetPrimariesNamed { .. } => return obj.post_error(Error::InvalidPrimariesNamed, "Primarias no admitidas"),
            SetMaxCll { max_cll } => p.cll.replace(max_cll).is_some(),
            SetMaxFall { max_fall } => p.fall.replace(max_fall).is_some(),
            Create { image_description } => {
                let pq = match (p.tf, p.primaries) {
                    (Some(Tf::St2084Pq), Some(Primaries::Bt2020)) => Some(true),
                    (Some(Tf::Srgb), Some(Primaries::Srgb)) => Some(false),
                    (Some(_), Some(_)) => None,
                    _ => return obj.post_error(Error::IncompleteSet, "Falta la curva o las primarias"),
                };
                return describe(init, image_description, pq, false);
            }
            _ => return obj.post_error(Error::UnsupportedFeature, "Parámetro no admitido"),
        };
        if duplicate { obj.post_error(Error::AlreadySet, "Parámetro repetido"); }
    }
}

impl Dispatch<Image, Description> for MalusState {
    fn request(state: &mut Self, _: &Client, obj: &Image, request: image::Request, data: &Description, _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        if let image::Request::GetInformation { information } = request {
            let Some(pq) = data.pq else { return obj.post_error(image::Error::NotReady, "Descripción fallida") };
            if !data.readable { return obj.post_error(image::Error::NoInformation, "Descripción del cliente"); }
            let i = init.init(information, ());
            let (r, g, b, min, max, white) = if pq {
                ((708000,292000), (170000,797000), (131000,46000), 50, 10000, 203)
            } else {
                ((640000,330000), (300000,600000), (150000,60000), 2000, 80, 80)
            };
            i.primaries(r.0, r.1, g.0, g.1, b.0, b.1, 312700, 329000);
            i.primaries_named(if pq { Primaries::Bt2020 } else { Primaries::Srgb });
            i.tf_named(if pq { Tf::St2084Pq } else { Tf::Srgb });
            i.luminances(min, max, white);
            i.target_primaries(r.0, r.1, g.0, g.1, b.0, b.1, 312700, 329000);
            i.target_luminance(min, max);
            state.colors.pending_info_done.push(i);
        }
    }
}

impl Dispatch<Info, ()> for MalusState {
    fn request(_: &mut Self, _: &Client, _: &Info, _: info::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}

#[cfg(test)]
mod tests {
    use super::{Colors, MalusState};
    use std::{sync::Arc, time::{Duration, Instant}};
    use wayland_client::{
        delegate_noop, globals::{registry_queue_init, GlobalListContents},
        protocol::{wl_compositor, wl_registry, wl_surface}, Connection, Dispatch, QueueHandle,
    };
    use wayland_protocols::wp::color_management::v1::client::{
        wp_color_manager_v1::{WpColorManagerV1, Primaries, TransferFunction, RenderIntent},
        wp_color_management_surface_v1::WpColorManagementSurfaceV1,
        wp_color_management_surface_feedback_v1::WpColorManagementSurfaceFeedbackV1,
        wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
        wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
        wp_image_description_v1::{self, WpImageDescriptionV1},
    };

    #[derive(Default)]
    struct Log {
        descriptions: Vec<u32>,
        completed: usize,
    }
    delegate_noop!(Log: wl_compositor::WlCompositor);
    delegate_noop!(Log: ignore wl_surface::WlSurface);
    delegate_noop!(Log: ignore WpColorManagerV1);
    delegate_noop!(Log: WpColorManagementSurfaceV1);
    delegate_noop!(Log: WpImageDescriptionCreatorParamsV1);
    delegate_noop!(Log: ignore WpColorManagementSurfaceFeedbackV1);

    impl Dispatch<WpImageDescriptionInfoV1, ()> for Log {
        fn event(log: &mut Self, _: &WpImageDescriptionInfoV1, event: wp_image_description_info_v1::Event,
            _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if matches!(event, wp_image_description_info_v1::Event::Done) {
                log.completed += 1;
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Log {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<WpImageDescriptionV1, ()> for Log {
        fn event(log: &mut Self, _: &WpImageDescriptionV1, event: wp_image_description_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match event {
                wp_image_description_v1::Event::Ready { identity } => log.descriptions.push(identity),
                wp_image_description_v1::Event::Failed { .. } => log.descriptions.push(0),
                _ => {}
            }
        }
    }

    #[test]
    fn hdr_surface_changes_only_on_commit() {
        run_client(false);
    }

    #[test]
    fn preferred_color_information_completes_without_destroying_new_objects_during_dispatch() {
        run_client(true);
    }

    fn run_client(query_information: bool) {
        let mut display = wayland_server::Display::<MalusState>::new().unwrap();
        let mut state = MalusState::new(&display);
        super::update(&mut state, true, Default::default());
        let (server, client) = std::os::unix::net::UnixStream::pair().unwrap();
        display.handle().insert_client(server, Arc::new(crate::state::ClientState::default())).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let conn = Connection::from_socket(client).unwrap();
            let (globals, mut queue) = registry_queue_init::<Log>(&conn).unwrap();
            let qh = queue.handle();
            let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=5, ()).unwrap();
            let manager: WpColorManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
            let wl = compositor.create_surface(&qh, ());
            let mut log = Log::default();
            if query_information {
                // Los clientes Chromium consultan la descripción preferida al abrir una ventana.
                let feedback = manager.get_surface_feedback(&wl, &qh, ());
                let preferred = feedback.get_preferred(&qh, ());
                queue.roundtrip(&mut log).unwrap();
                assert_eq!(log.descriptions.last(), Some(&1));
                for _ in 0..2 {
                    preferred.get_information(&qh, ());
                }
                while log.completed < 2 {
                    queue.blocking_dispatch(&mut log).unwrap();
                }
                assert_eq!(log.completed, 2);
                preferred.destroy();
                feedback.destroy();
                return;
            }
            let color = manager.get_surface(&wl, &qh, ());
            let make = |primaries| {
                let params = manager.create_parametric_creator(&qh, ());
                params.set_tf_named(TransferFunction::St2084Pq);
                params.set_primaries_named(primaries);
                params.create(&qh, ())
            };
            let bad = make(Primaries::Srgb);
            let good = make(Primaries::Bt2020);
            queue.roundtrip(&mut log).unwrap();
            assert_eq!(log.descriptions, [0, 2]);
            bad.destroy();

            color.set_image_description(&good, RenderIntent::Perceptual);
            good.destroy();
            let mut sync = |expected| {
                queue.roundtrip(&mut log).unwrap();
                let (ack, wait) = std::sync::mpsc::channel();
                tx.send((expected, ack)).unwrap();
                wait.recv_timeout(Duration::from_secs(4)).unwrap();
            };
            sync(0);
            wl.commit();
            sync(1);
            color.destroy();
            sync(1);
            wl.commit();
            sync(0);
        });
        let start = Instant::now();
        while !thread.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(12));
            display.dispatch_clients(&mut state).unwrap();
            state.colors.finish_descriptions();
            display.flush_clients().unwrap();
            if let Ok((expected, ack)) = rx.try_recv() {
                let Colors { pq, .. } = &state.colors;
                assert_eq!(pq.len(), expected);
                ack.send(()).unwrap();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        thread.join().unwrap();
    }
}
